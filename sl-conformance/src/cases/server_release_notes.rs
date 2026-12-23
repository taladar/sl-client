//! A census of the `ServerReleaseNotes` capability: which page the region
//! names as its simulator's release notes, and how.
//!
//! 1. **The capability**: does the seed grant it?
//! 2. **A raw GET with redirects off**, as the reference viewer asks
//!    (`LLFloaterAbout::fetchServerReleaseNotesCoro`): the answer's status,
//!    media type and body, and its `Location:` header's scheme and host.
//! 3. **Our client's** [`Command::RequestServerReleaseNotes`]: what its
//!    [`Event::ServerReleaseNotes`] said, and whether its page is the
//!    `Location:` the raw GET read.
//!
//! What each live grid answered is stated as a [`Measured`] and written up in
//! `book/src/gridspec/capabilities.md` § The simulator's release notes; every
//! run is held to it. The page itself is recorded but not held: Second Life
//! names one per simulator release.
//!
//! `1av`, live and fake grids.

use std::time::{Duration, Instant};

use reqwest::header::{CONTENT_TYPE, LOCATION};
use sl_client_tokio::{Command, Event, ServerReleaseNotes};

use crate::cases::object_rez_derez::Answer;
use crate::cases::task_inventory::hold_to_measured;
use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::measured::Measured;
use crate::metrics::Metrics;
use crate::registry::{GridTest, TestFuture};
use crate::support::REGION_TIMEOUT;

/// The capability.
const SERVER_RELEASE_NOTES: &str = "ServerReleaseNotes";

/// How long to poll for the capability after region arrival: the seed fetch
/// races the arrival, so the map may fill in shortly afterwards.
const CAP_WAIT: Duration = Duration::from_secs(20);

/// How long one answer (the capability's, or our client's event) may take.
const REPLY: Duration = Duration::from_secs(20);

/// What a raw answer reads on a grid that grants no capability.
const NO_CAPABILITY: &str = "no capability";

/// Where the measurements below are written down.
const SOURCE: &str = "book/src/gridspec/capabilities.md § The simulator's release notes \
                      (server-release-notes, 2026-12-23)";

/// An answer both grids give.
const fn both(answer: Answer) -> Measured<Answer> {
    Measured {
        second_life: answer,
        opensim: answer,
        source: SOURCE,
    }
}

/// An answer the grids differ in.
const fn each(second_life: Answer, opensim: Answer) -> Measured<Answer> {
    Measured {
        second_life,
        opensim,
        source: SOURCE,
    }
}

/// What each live grid answered.
const MEASURED: &[(&str, Measured<Answer>)] = &[
    ("client_answer", both(Answer::Text("page"))),
    ("client_page_is_location", both(Answer::Flag(true))),
    ("granted", both(Answer::Flag(true))),
    // Second Life names a page per simulator release
    // (`…/simulator/2026-11-24.45447161591.html` on aditi), OpenSim the one
    // its configuration names.
    ("location", both(Answer::Any)),
    // Second Life's page is named by the release, the last word of the
    // simulator's version; OpenSim's by its configuration alone.
    (
        "location_names_release",
        each(Answer::Flag(true), Answer::Flag(false)),
    ),
    (
        "location_host",
        each(
            Answer::Text("releasenotes.secondlife.com"),
            Answer::Text("opensimulator.org"),
        ),
    ),
    (
        "location_scheme",
        each(Answer::Text("https"), Answer::Text("http")),
    ),
    ("raw_body", both(Answer::Text("empty"))),
    (
        "raw_content_type",
        each(
            Answer::Text("none"),
            Answer::Text("text/html;charset=UTF-8"),
        ),
    ),
    ("raw_status", each(Answer::Count(301), Answer::Count(302))),
    ("simulator_version", both(Answer::Any)),
];

/// The census of the `ServerReleaseNotes` capability.
#[derive(Debug)]
pub struct ReleaseNotesCensus;

impl GridTest for ReleaseNotesCensus {
    fn name(&self) -> &'static str {
        "server-release-notes"
    }

    fn description(&self) -> &'static str {
        "GET ServerReleaseNotes with redirects off, as the About floater does, and read the \
         page its Location names, raw and through the client"
    }

    fn grids(&self) -> &'static [Grid] {
        &[Grid::Opensim, Grid::Aditi, Grid::FakeSl, Grid::FakeOpensim]
    }

    fn start_location(&self, _grid: Grid) -> &'static str {
        "last"
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(async move {
            let mut metrics = Metrics::new();
            let outcome = census(ctx.primary(), &mut metrics).await;
            let grid = ctx.grid();
            ctx.metrics().merge(metrics.clone());
            outcome.and_then(|()| hold_to_measured(grid, &metrics, MEASURED, SOURCE))
        })
    }
}

/// The scheme and host of `location`, or what it is instead.
fn scheme_and_host(location: &str) -> (String, String) {
    match url::Url::parse(location) {
        Ok(url) => (
            url.scheme().to_owned(),
            url.host_str().unwrap_or("none").to_owned(),
        ),
        Err(error) => (format!("not a URL: {error}"), "none".to_owned()),
    }
}

/// The body of a raw answer as a metric states it: "empty", or its first
/// words.
fn body_words(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(12).collect();
    if words.is_empty() {
        "empty".to_owned()
    } else {
        format!("text: {}", words.join(" "))
    }
}

/// GETs the capability raw with redirects off and records the answer,
/// returning its `Location:`.
async fn ask_raw(cap: Option<&str>, metrics: &mut Metrics) -> Result<Option<String>, TestFailure> {
    let names = [
        "raw_status",
        "raw_content_type",
        "raw_body",
        "location",
        "location_scheme",
        "location_host",
    ];
    let Some(cap) = cap else {
        for name in names {
            metrics.set(name, NO_CAPABILITY);
        }
        return Ok(None);
    };
    let http = reqwest::Client::builder()
        .timeout(REPLY)
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|error| TestFailure::State(format!("building an HTTP client failed: {error}")))?;
    let response = match http.get(cap).send().await {
        Ok(response) => response,
        Err(error) => {
            let failure = format!("no answer: {error}");
            for name in names {
                metrics.set(name, failure.as_str());
            }
            return Ok(None);
        }
    };
    metrics.set("raw_status", i64::from(response.status().as_u16()));
    let header = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned)
    };
    metrics.set(
        "raw_content_type",
        header(CONTENT_TYPE).unwrap_or_else(|| "none".to_owned()),
    );
    let location = header(LOCATION);
    let text = response.text().await.unwrap_or_default();
    metrics.set("raw_body", body_words(&text));
    match &location {
        Some(location) => {
            let (scheme, host) = scheme_and_host(location);
            metrics.set("location", location.as_str());
            metrics.set("location_scheme", scheme);
            metrics.set("location_host", host);
        }
        None => {
            for name in ["location", "location_scheme", "location_host"] {
                metrics.set(name, "none");
            }
        }
    }
    Ok(location)
}

/// Sends our client's [`Command::RequestServerReleaseNotes`] and returns the
/// first [`Event::ServerReleaseNotes`] that follows, or `None` when none
/// came.
async fn client_ask(session: &mut Session) -> Result<Option<ServerReleaseNotes>, TestFailure> {
    session.send(Command::RequestServerReleaseNotes).await?;
    let answered = session
        .wait_for(REPLY, |event| match event {
            Event::ServerReleaseNotes(notes) => Some(notes.clone()),
            _ => None,
        })
        .await;
    match answered {
        Ok(notes) => Ok(Some(notes)),
        Err(TestFailure::Timeout(_)) => Ok(None),
        Err(failure) => Err(failure),
    }
}

/// The census itself.
async fn census(session: &mut Session, metrics: &mut Metrics) -> Result<(), TestFailure> {
    // The arrival's `AgentMovementComplete` states the simulator's version,
    // which a Second Life page is named by; waiting for it is waiting for the
    // arrival.
    let version = session
        .wait_for(REGION_TIMEOUT, |event| match event {
            Event::SimulatorVersion(version) => Some(version.clone()),
            _ => None,
        })
        .await?;
    metrics.set("simulator_version", version.as_str());
    let release = version.split_whitespace().last().unwrap_or_default();

    // 1. The capability.
    let started = Instant::now();
    while session.cap(SERVER_RELEASE_NOTES).is_none() && started.elapsed() < CAP_WAIT {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let cap = session.cap(SERVER_RELEASE_NOTES);
    metrics.set("granted", cap.is_some());

    // 2. The raw GET.
    let location = ask_raw(cap.as_deref(), metrics).await?;
    metrics.set(
        "location_names_release",
        !release.is_empty()
            && location
                .as_deref()
                .is_some_and(|location| location.contains(release)),
    );

    // 3. Our client.
    let answer = if cap.is_some() {
        client_ask(session).await?
    } else {
        None
    };
    let said = match &answer {
        Some(ServerReleaseNotes::Page(_)) => "page".to_owned(),
        Some(ServerReleaseNotes::NoPage { status }) => format!("no page ({status})"),
        Some(ServerReleaseNotes::Unanswered { reason }) => format!("unanswered: {reason}"),
        None => "nothing".to_owned(),
    };
    metrics.set("client_answer", said);
    metrics.set(
        "client_page_is_location",
        answer.as_ref().and_then(ServerReleaseNotes::page).is_some()
            && answer.as_ref().and_then(ServerReleaseNotes::page) == location.as_deref(),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{body_words, scheme_and_host};

    #[test]
    fn a_location_is_read_as_its_scheme_and_host() {
        assert_eq!(
            scheme_and_host("http://opensimulator.org/wiki/0.9.2.1_Release"),
            ("http".to_owned(), "opensimulator.org".to_owned())
        );
        let (scheme, host) = scheme_and_host("/relative/page");
        assert!(scheme.starts_with("not a URL"), "{scheme}");
        assert_eq!(host, "none");
    }

    #[test]
    fn a_body_is_read_as_its_first_words() {
        assert_eq!(body_words(""), "empty");
        assert_eq!(body_words(" moved  here\n"), "text: moved here");
    }
}
