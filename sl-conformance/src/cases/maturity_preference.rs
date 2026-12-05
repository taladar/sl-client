//! A census of the maturity preference over its two capabilities: the
//! reference viewer's `UpdateAgentInformation` and the general
//! `AgentPreferences`, which both take `{ access_prefs: { max } }`.
//!
//! 1. **The capabilities**: does the seed grant each?
//! 2. **A baseline**, written raw over `AgentPreferences` (Moderate): its
//!    answer's status, shape and stored preference, and the hover height the
//!    later reads rewrite unchanged.
//! 3. **Write over `UpdateAgentInformation`**, raw, as the reference POSTs it
//!    (General): the answer's status, media type, shape and preference.
//! 4. **Read it back over `AgentPreferences`**, raw, by rewriting the hover
//!    height it already holds: does the other capability see the change?
//! 5. **An empty `UpdateAgentInformation` POST**, which the reference never
//!    sends: is it a read?
//! 6. **Write over `AgentPreferences`** (Adult), then the empty
//!    `UpdateAgentInformation` POST again: does it see that change?
//! 7. **Our client's** [`Command::SetMaturityPreference`], Moderate and then
//!    General: the capability it chose and the preference it read back, then
//!    a raw `AgentPreferences` read of what the grid stored.
//!
//! The preference the agent had before is put back at the end.
//!
//! What each live grid answered is stated as a [`Measured`] and written up in
//! `book/src/gridspec/capabilities.md` § The maturity preference; every run is
//! held to it.
//!
//! `1av`, live and fake grids.

use std::time::{Duration, Instant};

use reqwest::header::CONTENT_TYPE;
use sl_client_tokio::{Command, Event, Llsd, Maturity};

use crate::cases::object_rez_derez::Answer;
use crate::cases::task_inventory::{hold_to_measured, shape_of};
use crate::cases::teleport_access_refused::stored_preference;
use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::measured::Measured;
use crate::metrics::Metrics;
use crate::registry::{GridTest, TestFuture};
use crate::support::REGION_TIMEOUT;

/// The reference viewer's maturity capability.
const UPDATE_AGENT_INFORMATION: &str = "UpdateAgentInformation";

/// The general preferences capability.
const AGENT_PREFERENCES: &str = "AgentPreferences";

/// How long to poll for the capabilities after region arrival: the seed fetch
/// races the arrival, so the map may fill in shortly afterwards.
const CAP_WAIT: Duration = Duration::from_secs(20);

/// How long one answer (a capability's, or our client's event) may take.
const REPLY: Duration = Duration::from_secs(20);

/// What a raw answer reads on a grid that grants no capability.
const NO_CAPABILITY: &str = "no capability";

/// Where the measurements below are written down.
const SOURCE: &str = "book/src/gridspec/capabilities.md § The maturity preference \
                      (maturity-preference, 2026-12-05)";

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

/// The shape of the stored set both capabilities answer with, on both grids.
const STORED_SET: &str = "{access_prefs:{max:string},default_object_perm_masks:{Everyone:integer,\
                          Group:integer,NextOwner:integer},god_level:integer,hover_height:real,\
                          language:string,language_is_public:boolean}";

/// The media type Second Life states for the stored set.
const LLSD: &str = "application/llsd+xml";

/// The media type OpenSim states for every answer: its HTTP server's default.
const OPENSIM_DEFAULT: &str = "text/html;charset=UTF-8";

/// Second Life's refusal of a POST that sets nothing.
const REFUSED: &str = "text: Bad Request: InvalidArguments";

/// What each live grid answered.
const MEASURED: &[(&str, Measured<Answer>)] = &[
    ("agent_preferences_granted", both(Answer::Flag(true))),
    (
        "baseline_content_type",
        each(Answer::Text(LLSD), Answer::Text(OPENSIM_DEFAULT)),
    ),
    ("baseline_has_hover_height", both(Answer::Flag(true))),
    ("baseline_max", both(Answer::Text("M"))),
    ("baseline_shape", both(Answer::Text(STORED_SET))),
    ("baseline_status", both(Answer::Count(200))),
    ("client_mature_max", both(Answer::Text("M"))),
    ("client_pg_max", both(Answer::Text("PG"))),
    ("client_road", both(Answer::Text("UpdateAgentInformation"))),
    (
        "preferences_after_client_content_type",
        each(Answer::Text(LLSD), Answer::Text(OPENSIM_DEFAULT)),
    ),
    ("preferences_after_client_max", both(Answer::Text("PG"))),
    (
        "preferences_after_client_shape",
        both(Answer::Text(STORED_SET)),
    ),
    ("preferences_after_client_status", both(Answer::Count(200))),
    (
        "preferences_after_update_content_type",
        each(Answer::Text(LLSD), Answer::Text(OPENSIM_DEFAULT)),
    ),
    ("preferences_after_update_max", both(Answer::Text("PG"))),
    (
        "preferences_after_update_shape",
        both(Answer::Text(STORED_SET)),
    ),
    ("preferences_after_update_status", both(Answer::Count(200))),
    (
        "preferences_write_a_content_type",
        each(Answer::Text(LLSD), Answer::Text(OPENSIM_DEFAULT)),
    ),
    ("preferences_write_a_max", both(Answer::Text("A"))),
    ("preferences_write_a_shape", both(Answer::Text(STORED_SET))),
    ("preferences_write_a_status", both(Answer::Count(200))),
    ("restored", both(Answer::Flag(true))),
    ("update_agent_information_granted", both(Answer::Flag(true))),
    (
        "update_empty_after_preferences_content_type",
        each(Answer::Text("text/plain"), Answer::Text(OPENSIM_DEFAULT)),
    ),
    (
        "update_empty_after_preferences_max",
        each(Answer::Text("no LLSD"), Answer::Text("A")),
    ),
    (
        "update_empty_after_preferences_shape",
        each(Answer::Text(REFUSED), Answer::Text(STORED_SET)),
    ),
    (
        "update_empty_after_preferences_status",
        each(Answer::Count(400), Answer::Count(200)),
    ),
    (
        "update_empty_content_type",
        each(Answer::Text("text/plain"), Answer::Text(OPENSIM_DEFAULT)),
    ),
    (
        "update_empty_max",
        each(Answer::Text("no LLSD"), Answer::Text("PG")),
    ),
    (
        "update_empty_shape",
        each(Answer::Text(REFUSED), Answer::Text(STORED_SET)),
    ),
    (
        "update_empty_status",
        each(Answer::Count(400), Answer::Count(200)),
    ),
    (
        "update_write_pg_content_type",
        each(Answer::Text(LLSD), Answer::Text(OPENSIM_DEFAULT)),
    ),
    ("update_write_pg_max", both(Answer::Text("PG"))),
    ("update_write_pg_shape", both(Answer::Text(STORED_SET))),
    ("update_write_pg_status", both(Answer::Count(200))),
];

/// The census of the maturity preference.
#[derive(Debug)]
pub struct MaturityPreference;

impl GridTest for MaturityPreference {
    fn name(&self) -> &'static str {
        "maturity-preference"
    }

    fn description(&self) -> &'static str {
        "Set the maturity preference over UpdateAgentInformation and AgentPreferences, \
         and read each change back over the other"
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

/// One raw capability answer.
#[derive(Debug, Default)]
struct Raw {
    /// The body, parsed, when it is LLSD.
    body: Option<Llsd>,
}

impl Raw {
    /// The `access_prefs.max` the answer states, or what it says instead.
    fn max(&self) -> String {
        let Some(body) = &self.body else {
            return "no LLSD".to_owned();
        };
        match body.get("access_prefs").and_then(|prefs| prefs.get("max")) {
            Some(Llsd::String(max)) => max.clone(),
            Some(other) => format!("not a string: {}", shape_of(other)),
            None => "none".to_owned(),
        }
    }

    /// The `hover_height` the answer states.
    fn hover_height(&self) -> Option<f64> {
        match self.body.as_ref()?.get("hover_height")? {
            Llsd::Real(height) => Some(*height),
            Llsd::Integer(height) => Some(f64::from(*height)),
            _other => None,
        }
    }
}

/// The body `{ access_prefs: { max } }`, as the reference writes it.
fn max_body(max: &str) -> String {
    format!(
        "<?xml version=\"1.0\" ?><llsd><map><key>access_prefs</key><map><key>max</key>\
         <string>{max}</string></map></map></llsd>"
    )
}

/// The body `{ hover_height }`.
fn hover_body(height: f64) -> String {
    format!(
        "<?xml version=\"1.0\" ?><llsd><map><key>hover_height</key><real>{height}</real>\
         </map></llsd>"
    )
}

/// An empty map.
const EMPTY_BODY: &str = "<?xml version=\"1.0\" ?><llsd><map /></llsd>";

/// POSTs `body` to the capability at `cap` and records the answer under
/// `word`: `_status`, `_content_type`, `_shape` and `_max`.
async fn ask_raw(
    http: &reqwest::Client,
    cap: Option<&str>,
    word: &str,
    body: &str,
    metrics: &mut Metrics,
) -> Raw {
    let suffixes = ["status", "content_type", "shape", "max"];
    let Some(cap) = cap else {
        for suffix in suffixes {
            metrics.set(&format!("{word}_{suffix}"), NO_CAPABILITY);
        }
        return Raw::default();
    };
    let sent = http
        .post(cap)
        .header(CONTENT_TYPE, "application/llsd+xml")
        .body(body.to_owned())
        .send()
        .await;
    match sent {
        Ok(response) => {
            metrics.set(
                &format!("{word}_status"),
                i64::from(response.status().as_u16()),
            );
            metrics.set(
                &format!("{word}_content_type"),
                response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .map_or_else(|| "none".to_owned(), ToOwned::to_owned),
            );
            let text = response.text().await.unwrap_or_default();
            let raw = Raw {
                body: text
                    .contains("<llsd")
                    .then(|| sl_wire::parse_llsd_xml(&text).ok())
                    .flatten(),
            };
            let shape = raw.body.as_ref().map_or_else(
                || {
                    let words: Vec<&str> = text.split_whitespace().take(12).collect();
                    if words.is_empty() {
                        "empty".to_owned()
                    } else {
                        format!("text: {}", words.join(" "))
                    }
                },
                shape_of,
            );
            metrics.set(&format!("{word}_shape"), shape);
            metrics.set(&format!("{word}_max"), raw.max());
            raw
        }
        Err(error) => {
            let failure = format!("no answer: {error}");
            for suffix in suffixes {
                metrics.set(&format!("{word}_{suffix}"), failure.as_str());
            }
            Raw::default()
        }
    }
}

/// Sends our client's [`Command::SetMaturityPreference`] and returns the
/// preference of the first [`Event::AgentPreferences`] that follows, or
/// "nothing" when none came.
async fn client_set(session: &mut Session, maturity: Maturity) -> Result<String, TestFailure> {
    session
        .send(Command::SetMaturityPreference(maturity))
        .await?;
    let answered = session
        .wait_for(REPLY, |event| match event {
            Event::AgentPreferences(preferences) => Some(
                preferences
                    .max_access_pref
                    .clone()
                    .unwrap_or_else(|| "none".to_owned()),
            ),
            _ => None,
        })
        .await;
    match answered {
        Ok(max) => Ok(max),
        Err(TestFailure::Timeout(_)) => Ok("nothing".to_owned()),
        Err(failure) => Err(failure),
    }
}

/// The census itself.
async fn census(session: &mut Session, metrics: &mut Metrics) -> Result<(), TestFailure> {
    session.wait_for_region(REGION_TIMEOUT).await?;

    // 1. The capabilities.
    let started = Instant::now();
    while (session.cap(UPDATE_AGENT_INFORMATION).is_none()
        || session.cap(AGENT_PREFERENCES).is_none())
        && started.elapsed() < CAP_WAIT
    {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let update_cap = session.cap(UPDATE_AGENT_INFORMATION);
    let preferences_cap = session.cap(AGENT_PREFERENCES);
    metrics.set("update_agent_information_granted", update_cap.is_some());
    metrics.set("agent_preferences_granted", preferences_cap.is_some());

    // What the agent had stored before, to put back afterwards.
    let before = stored_preference(session).await?;
    metrics.set(
        "preference_before",
        before.clone().unwrap_or_else(|| "none".to_owned()),
    );

    let http = reqwest::Client::builder()
        .timeout(REPLY)
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|error| TestFailure::State(format!("building an HTTP client failed: {error}")))?;
    let update_cap = update_cap.as_deref();
    let preferences_cap = preferences_cap.as_deref();

    // 2. A baseline over `AgentPreferences`.
    let baseline = ask_raw(&http, preferences_cap, "baseline", &max_body("M"), metrics).await;
    let hover = baseline.hover_height();
    metrics.set("baseline_has_hover_height", hover.is_some());

    // 3. Write over `UpdateAgentInformation`.
    ask_raw(
        &http,
        update_cap,
        "update_write_pg",
        &max_body("PG"),
        metrics,
    )
    .await;

    // 4. Read it back over `AgentPreferences`, rewriting the hover height.
    let reread = |word: &'static str| (word, hover.map(hover_body));
    let (word, body) = reread("preferences_after_update");
    ask_raw(
        &http,
        body.as_ref().and(preferences_cap),
        word,
        body.as_deref().unwrap_or(EMPTY_BODY),
        metrics,
    )
    .await;

    // 5. An empty `UpdateAgentInformation` POST.
    ask_raw(&http, update_cap, "update_empty", EMPTY_BODY, metrics).await;

    // 6. Write over `AgentPreferences`, then the empty POST again.
    ask_raw(
        &http,
        preferences_cap,
        "preferences_write_a",
        &max_body("A"),
        metrics,
    )
    .await;
    ask_raw(
        &http,
        update_cap,
        "update_empty_after_preferences",
        EMPTY_BODY,
        metrics,
    )
    .await;

    // 7. Our client.
    let road = sl_client_tokio::maturity_preference_post(Maturity::Mature, |cap| session.cap(cap))
        .map_or("none", |post| post.cap);
    metrics.set("client_road", road);
    let mature = client_set(session, Maturity::Mature).await?;
    metrics.set("client_mature_max", mature);
    let general = client_set(session, Maturity::Pg).await?;
    metrics.set("client_pg_max", general);
    let (word, body) = reread("preferences_after_client");
    ask_raw(
        &http,
        body.as_ref().and(preferences_cap),
        word,
        body.as_deref().unwrap_or(EMPTY_BODY),
        metrics,
    )
    .await;

    // Put the preference back — or at Moderate, the stored default, where the
    // grid stated none.
    let restore_to = Maturity::from_login_access(Some(before.as_deref().unwrap_or("M")));
    let restored = client_set(session, restore_to).await?;
    metrics.set(
        "restored",
        restore_to.to_login_access() == Some(restored.as_str()),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{EMPTY_BODY, Raw, hover_body, max_body};

    /// The `max` and hover height the census reads out of `body`.
    fn read(body: &str) -> Result<(String, Option<f64>), String> {
        let raw = Raw {
            body: Some(sl_wire::parse_llsd_xml(body).map_err(|error| error.to_string())?),
        };
        Ok((raw.max(), raw.hover_height()))
    }

    #[test]
    fn the_bodies_are_llsd_the_census_reads_back() -> Result<(), String> {
        assert_eq!(read(&max_body("PG"))?, ("PG".to_owned(), None));
        let (max, hover) = read(&hover_body(0.25))?;
        assert_eq!(max, "none");
        assert_eq!(hover.map(f64::to_bits), Some(0.25_f64.to_bits()));
        assert_eq!(read(EMPTY_BODY)?, ("none".to_owned(), None));
        Ok(())
    }

    #[test]
    fn an_answer_without_llsd_says_so() {
        assert_eq!(Raw::default().max(), "no LLSD");
    }
}
