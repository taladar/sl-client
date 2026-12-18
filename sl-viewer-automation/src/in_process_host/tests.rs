//! Teeth for the host: viewers built on their threads answer over their links
//! under the caller's ids, keep running while nobody waits, can be reached
//! between frames, close their links when they exit, never take turns, and
//! never hold a caller past a deadline.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};

use bevy::prelude::*;
use pretty_assertions::assert_eq;
use sl_automation_proto::{Request, RequestBody, RequestId, ResponseBody, ViewerMessage};
use sl_viewer_testkit::interact::InteractionTest;
use sl_viewer_testkit::settle;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use super::{Deadlines, HostError, InProcessHost, MIN_COMPUTE_THREADS, ViewerLink};
use crate::executor::{AutomationIdentity, AutomationPlugin};
use crate::in_process::{InProcessError, ViewerHandle};

/// A settled interaction app with the executor, calling itself `viewer`.
fn app(viewer: &str) -> App {
    let mut app = InteractionTest::new().build();
    app.insert_resource(AutomationIdentity {
        viewer: viewer.to_owned(),
        version: "9.9.9".to_owned(),
        grid: None,
        agent_name: None,
    })
    .add_plugins(AutomationPlugin);
    settle(&mut app);
    app
}

/// How long a test waits for a message on a link, or a viewer's exit.
const PATIENCE: core::time::Duration = core::time::Duration::from_secs(60);

/// What `wait` gives, or an error once [`PATIENCE`] is up.
async fn within<T>(what: &str, wait: impl Future<Output = T>) -> Result<T, String> {
    tokio::time::timeout(PATIENCE, wait)
        .await
        .map_err(|_elapsed| format!("{what}: nothing within {} s", PATIENCE.as_secs()))
}

/// The viewer name the next hello answered on `link` under `id` names.
async fn hello(link: &mut ViewerLink, id: u64) -> Result<String, String> {
    link.requests
        .send(Request {
            id: RequestId(id),
            body: RequestBody::Hello,
        })
        .map_err(|error| error.to_string())?;
    match within("the hello's answer", link.messages.recv()).await? {
        Some(ViewerMessage::Response(response)) => {
            assert_eq!(response.id, RequestId(id), "answered under the caller's id");
            match response.result {
                Ok(ResponseBody::Hello { viewer, .. }) => Ok(viewer.viewer),
                other => Err(format!("not a hello: {other:?}")),
            }
        }
        other => Err(format!("not a response: {other:?}")),
    }
}

#[tokio::test]
async fn viewers_built_on_the_host_answer_over_their_links() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let (_one, mut one) = host
        .host("one", || Ok(app("one")))
        .await
        .map_err(|error| error.to_string())?;
    let (_two, mut two) = host
        .host("two", || Ok(app("two")))
        .await
        .map_err(|error| error.to_string())?;
    assert_eq!(hello(&mut one, 1).await?, "one");
    assert_eq!(hello(&mut two, 1).await?, "two");
    host.stop().map_err(|error| error.to_string())?;
    assert!(
        within("the link's end", one.messages.recv())
            .await?
            .is_none(),
        "a stopped host closes every link"
    );
    Ok(())
}

#[tokio::test]
async fn a_viewer_runs_while_nobody_waits_and_is_reached_between_frames() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let (viewer, _link) = host
        .host("one", || Ok(app("one")))
        .await
        .map_err(|error| error.to_string())?;
    let first = host
        .with_app(viewer, |app| app.world().resource::<Time>().elapsed())
        .await
        .map_err(|error| error.to_string())?;
    tokio::time::sleep(core::time::Duration::from_millis(100)).await;
    let later = host
        .with_app(viewer, |app| app.world().resource::<Time>().elapsed())
        .await
        .map_err(|error| error.to_string())?;
    assert!(
        later > first,
        "stepped with no request in flight: {first:?} → {later:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_exited_viewer_closes_its_link_after_its_last_answer() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let (one, mut link) = host
        .host("one", || Ok(app("one")))
        .await
        .map_err(|error| error.to_string())?;
    let (_two, mut other) = host
        .host("two", || Ok(app("two")))
        .await
        .map_err(|error| error.to_string())?;
    host.with_app(one, |app| {
        app.world_mut().write_message(AppExit::Success);
    })
    .await
    .map_err(|error| error.to_string())?;
    within("the exit", host.exited(one))
        .await?
        .map_err(|error| error.to_string())?;
    assert!(
        within("the link's end", link.messages.recv())
            .await?
            .is_none(),
        "the link is closed"
    );
    assert_eq!(hello(&mut other, 1).await?, "two", "the other runs on");
    Ok(())
}

/// A resource that says when the App holding it is dropped.
#[derive(Resource)]
struct DropSignal(Mutex<Option<Sender<()>>>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        if let Some(dropped) = self
            .0
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _gone = dropped.send(());
        }
    }
}

#[tokio::test]
async fn a_released_viewer_drops_its_app_and_the_others_run_on() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let (dropped, was_dropped): (Sender<()>, Receiver<()>) = channel();
    let (one, _link) = host
        .host("one", move || {
            let mut app = app("one");
            app.insert_resource(DropSignal(Mutex::new(Some(dropped))));
            Ok(app)
        })
        .await
        .map_err(|error| error.to_string())?;
    let (_two, mut other) = host
        .host("two", || Ok(app("two")))
        .await
        .map_err(|error| error.to_string())?;
    host.with_app(one, |app| {
        app.world_mut().write_message(AppExit::Success);
    })
    .await
    .map_err(|error| error.to_string())?;
    within("the exit", host.exited(one))
        .await?
        .map_err(|error| error.to_string())?;
    assert!(
        was_dropped.try_recv().is_err(),
        "an exited App stays until it is released"
    );

    within("the release", host.release(one))
        .await?
        .map_err(|error| error.to_string())?;
    assert!(was_dropped.try_recv().is_ok(), "a released App is dropped");
    let reached = host.with_app(one, |_app| ()).await;
    assert!(
        matches!(reached, Err(HostError::Stopped)),
        "a released viewer is reached no more: {reached:?}"
    );
    assert_eq!(hello(&mut other, 1).await?, "two", "the other runs on");
    host.stop().map_err(|error| error.to_string())?;
    Ok(())
}

#[tokio::test]
async fn a_failed_build_and_an_app_without_the_executor_are_refused() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let failed = host.host("broken", || Err("no GPU".into())).await;
    assert!(
        matches!(&failed, Err(HostError::Build { label, .. }) if label == "broken"),
        "{failed:?}"
    );
    let bare = host
        .host("bare", || Ok(InteractionTest::new().build()))
        .await;
    assert!(
        matches!(
            &bare,
            Err(HostError::Transport(InProcessError::NoExecutor { label })) if label == "bare"
        ),
        "{bare:?}"
    );
    Ok(())
}

/// Holds every frame of the App it is in until the test lets go of the
/// other end — a viewer stuck in a slow frame.
#[derive(Resource)]
struct Stall {
    /// Told of every frame, before it is held.
    entered: UnboundedSender<()>,
    /// What holds the frame.
    held: Mutex<Receiver<()>>,
}

/// Say that a frame is here, then wait for the test to let go; once it has,
/// every frame goes straight on.
fn stall(stall: Res<'_, Stall>) {
    let _waiting = stall.entered.send(());
    let _released = stall
        .held
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .recv();
}

/// How many frames the App it is in has stepped.
#[derive(Resource, Default)]
struct Frames(u64);

/// Count a frame.
fn count(mut frames: ResMut<'_, Frames>) {
    frames.0 = frames.0.saturating_add(1);
}

/// How many frames `viewer` on `host` has counted.
async fn frames(host: &InProcessHost<App>, viewer: ViewerHandle) -> Result<u64, String> {
    host.with_app(viewer, |app| app.world().resource::<Frames>().0)
        .await
        .map_err(|error| error.to_string())
}

#[tokio::test]
async fn hosting_a_viewer_guarantees_the_compute_threads() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let (_viewer, _link) = host
        .host("one", || Ok(app("one")))
        .await
        .map_err(|error| error.to_string())?;
    let threads = bevy::tasks::ComputeTaskPool::get().thread_num();
    assert!(
        threads >= MIN_COMPUTE_THREADS,
        "{threads} compute threads on a machine reporting {} CPUs",
        bevy::tasks::available_parallelism()
    );
    Ok(())
}

#[tokio::test]
async fn a_viewer_stuck_in_a_frame_does_not_stall_another() -> Result<(), String> {
    let host = InProcessHost::<App>::new();
    let (release, held): (Sender<()>, Receiver<()>) = channel();
    let _stuck = stuck(&host, held).await?;
    let (running, _running_link) = host
        .host("running", || {
            let mut running = app("running");
            running.init_resource::<Frames>().add_systems(Update, count);
            Ok(running)
        })
        .await
        .map_err(|error| error.to_string())?;
    let first = frames(&host, running).await?;
    tokio::time::sleep(core::time::Duration::from_millis(200)).await;
    let later = frames(&host, running).await?;
    assert!(
        later.saturating_sub(first) >= 10,
        "the running viewer kept stepping while the other was stuck: {first} → {later}"
    );
    drop(release);
    host.stop().map_err(|error| error.to_string())?;
    Ok(())
}

/// The deadline a test is about: short, so the test does not sit out the real
/// one.
const SHORT: core::time::Duration = core::time::Duration::from_millis(250);

/// Every deadline a test is *not* about. Generous, because building an App or
/// ending a thread on a machine running the whole workspace's tests can take
/// longer than [`SHORT`] — a quarter of a second for everything is how a test
/// about a stuck frame failed on its *build* (`did not finish being built
/// within 0 s`) in the commit hook's run.
const PATIENT: core::time::Duration = core::time::Duration::from_secs(60);

/// How long the stop test waits for the threads: what a running viewer needs
/// to end on a loaded machine, and no longer, since the stuck one is waited
/// out in full.
const STOP_UNDER_LOAD: core::time::Duration = core::time::Duration::from_secs(5);

/// A host waiting [`PATIENT`] for everything but what `short` makes
/// [`SHORT`].
fn impatient(short: impl FnOnce(&mut Deadlines)) -> InProcessHost<App> {
    let mut deadlines = Deadlines {
        build: PATIENT,
        task: PATIENT,
        stop: PATIENT,
    };
    short(&mut deadlines);
    InProcessHost {
        viewers: Mutex::new(Vec::new()),
        deadlines,
    }
}

/// A viewer whose every frame waits on `held`, hosted on `host` and already
/// held in a frame. A hosted viewer alone need not be: the host answers before
/// its first frame, and obeys the commands waiting before it steps one.
async fn stuck(host: &InProcessHost<App>, held: Receiver<()>) -> Result<ViewerHandle, String> {
    let (entered, mut frames) = unbounded_channel();
    let (stuck, _link) = host
        .host("stuck", move || {
            let mut stuck = app("stuck");
            stuck
                .insert_resource(Stall {
                    entered,
                    held: Mutex::new(held),
                })
                .add_systems(Update, stall);
            Ok(stuck)
        })
        .await
        .map_err(|error| error.to_string())?;
    within("the stuck viewer's first frame", frames.recv())
        .await?
        .ok_or("the stuck viewer ended before its first frame")?;
    Ok(stuck)
}

#[tokio::test]
async fn a_build_that_never_finishes_times_out() -> Result<(), String> {
    let host = impatient(|deadlines| deadlines.build = SHORT);
    let (release, held): (Sender<()>, Receiver<()>) = channel();
    let built = host
        .host("slow", move || {
            let _released = held.recv();
            Ok(app("slow"))
        })
        .await;
    assert!(
        matches!(&built, Err(HostError::TimedOut { label, .. }) if label == "slow"),
        "{built:?}"
    );
    drop(release);
    Ok(())
}

#[tokio::test]
async fn a_task_on_a_viewer_stuck_in_a_frame_times_out() -> Result<(), String> {
    let host = impatient(|deadlines| deadlines.task = SHORT);
    let (release, held): (Sender<()>, Receiver<()>) = channel();
    let viewer = stuck(&host, held).await?;
    let ran = host.with_app(viewer, |_app| ()).await;
    assert!(
        matches!(&ran, Err(HostError::TimedOut { label, .. }) if label == "stuck"),
        "{ran:?}"
    );
    drop(release);
    host.stop().map_err(|error| error.to_string())?;
    Ok(())
}

#[tokio::test]
async fn stopping_gives_up_on_a_thread_stuck_in_a_frame() -> Result<(), String> {
    // Not [`SHORT`]: the running viewer has to end within it too, and the
    // assertion is that only the stuck one did not.
    let host = impatient(|deadlines| deadlines.stop = STOP_UNDER_LOAD);
    let (release, held): (Sender<()>, Receiver<()>) = channel();
    let _viewer = stuck(&host, held).await?;
    let (_running, _link) = host
        .host("running", || Ok(app("running")))
        .await
        .map_err(|error| error.to_string())?;
    let stopped = host.stop();
    assert!(
        matches!(&stopped, Err(HostError::NotStopped { labels, .. }) if labels == &["stuck"]),
        "only the stuck thread is left behind: {stopped:?}"
    );
    // Its commands are gone: let go, and it ends by itself.
    drop(release);
    Ok(())
}
