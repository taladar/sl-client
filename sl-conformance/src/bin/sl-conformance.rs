//! The conformance test runner.
//!
//! Runs exactly one test, against one grid, per invocation — there is no
//! "run all" command for a live grid, by design (logging in many times in quick
//! succession on aditi risks rate-limiting or a ban). The fake grid has no such
//! limit, so `run-offline` records every offline case on it in one go, which
//! is what fills the fake columns the reporter sets beside the live ones. The result, git-stamped with the
//! behaviour-aware describe and any metrics the test wrote, is appended to the
//! committed record for that `(test, grid)` pair.

use std::path::{Path, PathBuf};

use clap::Parser as _;
use sl_conformance::context::{self, TestContext, TestFailure};
use sl_conformance::fake::{FakeGridHarness, OFFLINE_CASES, run_case};
use sl_conformance::fixtures::Fixtures;
use sl_conformance::grid::Grid;
use sl_conformance::record::{Outcome, Record, Run};
use sl_conformance::registry::{GridTest, find, registry};
use sl_conformance::{gitinfo, isolate, record};
use sl_repl::{ADITI_ACCOUNT_POOL, Avatar, Credentials, LoginCooldown, RationGrant};
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// The viewer channel reported to the grid at login.
const CHANNEL: &str = "sl-conformance";

/// Run the runner, mapping any error to a process exit code.
#[tokio::main]
async fn main() {
    let options = Options::parse();
    if let Err(error) = dispatch(options).await {
        // The logging layer may not be initialised yet; report on stderr.
        report_error(&error);
        std::process::exit(1);
    }
}

/// Print a fatal error to stderr.
#[expect(
    clippy::print_stderr,
    reason = "a CLI binary reports fatal errors to the user on stderr"
)]
fn report_error(error: &Error) {
    eprintln!("error: {error}");
}

/// Print a line of normal output to stdout.
#[expect(
    clippy::print_stdout,
    reason = "a CLI binary writes its primary output to stdout"
)]
fn print_line(line: &str) {
    println!("{line}");
}

/// Dispatch the parsed command.
///
/// # Errors
///
/// Returns an [`enum@Error`] if the chosen subcommand fails.
async fn dispatch(options: Options) -> Result<(), Error> {
    match options.command {
        Subcommand::Run(args) => run(args).await,
        Subcommand::RunOffline(args) => run_offline(args.grid).await,
        Subcommand::CompareProbes(args) => compare_probes(&args),
        Subcommand::Differential(args) => differential(args).await,
        Subcommand::List(args) => {
            list(args.grid);
            Ok(())
        }
        Subcommand::GenerateManpage { output_dir } => generate_manpage(&output_dir),
        Subcommand::GenerateShellCompletion { output_file, shell } => {
            generate_completion(&output_file, shell)
        }
    }
}

/// Compare the committed LSL probe results grid against grid and print the
/// report.
///
/// # Errors
///
/// Returns [`Error::Test`] when the corpus or a result file cannot be read,
/// or a probe or grid is unknown.
fn compare_probes(args: &CompareProbesArgs) -> Result<(), Error> {
    let lines = sl_conformance::probe_corpus::compare_results(
        &sl_conformance::probe_corpus::corpus_root(),
        &args.probes,
        &args.grid,
    )
    .map_err(|error| Error::Test(error.to_string()))?;
    for line in lines {
        print_line(&line);
    }
    Ok(())
}

/// Run the probes `args` names — the differential suite without any — on a
/// live grid and on the fake flavour imitating it, then print what differs
/// between the two runs' transcripts beyond the tolerance model and the
/// accepted differences.
///
/// # Errors
///
/// Returns [`Error::NotApplicable`] for a grid that is not a live one, and
/// the errors of either run and of the comparison.
async fn differential(args: DifferentialArgs) -> Result<(), Error> {
    let twin = args.grid.fake_twin().ok_or_else(|| Error::NotApplicable {
        test: "differential".to_owned(),
        grid: args.grid,
    })?;
    let probes: Vec<String> = if args.probes.is_empty() {
        sl_conformance::probe_corpus::DIFFERENTIAL_SUITE
            .iter()
            .map(|probe| (*probe).to_owned())
            .collect()
    } else {
        args.probes.clone()
    };
    for grid in [args.grid, twin] {
        let live = grid == args.grid;
        run(RunArgs {
            grid,
            avatar: live.then(|| args.avatar.clone()).flatten(),
            secondary: live.then(|| args.secondary.clone()).flatten(),
            tertiary: None,
            credentials: live.then(|| args.credentials.clone()).flatten(),
            fixtures: live.then(|| args.fixtures.clone()).flatten(),
            force: false,
            timeout: args.timeout,
            probe: probes.clone(),
            test: "lsl-probes".to_owned(),
        })
        .await?;
    }
    let results = |grid: Grid| match grid {
        Grid::Opensim => "opensim-yengine",
        Grid::Aditi => "aditi",
        Grid::FakeSl => "fake-sl",
        Grid::FakeOpensim => "fake-opensim",
    };
    compare_probes(&CompareProbesArgs {
        grid: vec![results(args.grid).to_owned(), results(twin).to_owned()],
        probes,
    })
}

/// List the registered tests, optionally filtered to one grid.
#[expect(clippy::print_stdout, reason = "a CLI listing writes to stdout")]
fn list(grid: Option<Grid>) {
    for test in registry() {
        if let Some(grid) = grid
            && !test.grids().contains(&grid)
        {
            continue;
        }
        let grids: Vec<&str> = test.grids().iter().map(|grid| grid.dir_name()).collect();
        println!(
            "{name:20} [{grids}] accounts={accounts}  {description}",
            name = test.name(),
            grids = grids.join(","),
            accounts = test.accounts(),
            description = test.description(),
        );
    }
}

/// The stable per-account label used for the record's `avatar` field and the
/// cooldown filename: the avatar's `First Last` identity.
fn avatar_label(avatar: &Avatar) -> String {
    format!("{} {}", avatar.first(), avatar.last())
}

/// Whether two avatars are distinct accounts (by login identity).
fn distinct(left: &Avatar, right: &Avatar) -> bool {
    left.first() != right.first() || left.last() != right.last()
}

/// The credentials entry a case that keeps the estate owner on call logs in
/// ([`GridTest::estate_on_call`]).
const ESTATE_OWNER: &str = "estate-owner";

/// Resolve the secondary avatar for a two-account test: an explicit
/// `--secondary`, else the conventional `secondary` entry, else the first other
/// distinct avatar in the file.
fn resolve_secondary<'creds>(
    credentials: &'creds Credentials,
    primary: &Avatar,
    explicit: Option<&str>,
) -> Option<&'creds Avatar> {
    if let Some(name) = explicit {
        return credentials.select(Some(name)).ok();
    }
    if let Ok(candidate) = credentials.select(Some("secondary"))
        && distinct(candidate, primary)
    {
        return Some(candidate);
    }
    for name in credentials.avatar_names() {
        if let Ok(candidate) = credentials.select(Some(name))
            && distinct(candidate, primary)
        {
            return Some(candidate);
        }
    }
    None
}

/// Resolve the tertiary avatar for a three-account test: an explicit
/// `--tertiary`, else the conventional `tertiary` entry, else the first avatar
/// in the file distinct from *both* the primary and the secondary.
fn resolve_tertiary<'creds>(
    credentials: &'creds Credentials,
    primary: &Avatar,
    secondary: &Avatar,
    explicit: Option<&str>,
) -> Option<&'creds Avatar> {
    let other = |candidate: &Avatar| distinct(candidate, primary) && distinct(candidate, secondary);
    if let Some(name) = explicit {
        return credentials.select(Some(name)).ok();
    }
    if let Ok(candidate) = credentials.select(Some("tertiary"))
        && other(candidate)
    {
        return Some(candidate);
    }
    for name in credentials.avatar_names() {
        if let Ok(candidate) = credentials.select(Some(name))
            && other(candidate)
        {
            return Some(candidate);
        }
    }
    None
}

/// The default credentials path for a grid when `--credentials` is omitted, or
/// `None` for a grid whose accounts are not an operator's to write down.
///
/// Either fake grid is that `None`: [`FakeGridHarness`] registers its accounts
/// as it starts and synthesises the credentials that reach them, so there is no
/// file to default to.
fn default_credentials(grid: Grid) -> Option<PathBuf> {
    match grid {
        Grid::Opensim => Some(PathBuf::from("credentials.toml")),
        Grid::Aditi => Some(PathBuf::from("credentials.aditi.toml")),
        Grid::FakeSl | Grid::FakeOpensim => None,
    }
}

/// Run one test against one grid and record the result.
///
/// # Errors
///
/// Returns an [`enum@Error`] if credentials cannot be loaded, the test is
/// unknown or inapplicable, not enough avatars are configured, a cooldown is
/// active, or the record cannot be written.
async fn run(args: RunArgs) -> Result<(), Error> {
    let repo_root = gitinfo::repo_root(Path::new(".")).map_err(Error::Git)?;
    init_logging(&repo_root.join("sl-conformance.log"))?;

    let test = find(&args.test).ok_or_else(|| Error::UnknownTest(args.test.clone()))?;
    if !test.grids().contains(&args.grid) {
        return Err(Error::NotApplicable {
            test: test.name().to_owned(),
            grid: args.grid,
        });
    }
    if !args.probe.is_empty() && !test.selects_probes() {
        return Err(Error::Test(format!(
            "test `{}` runs no probes; `--probe` is for the lsl-probes cases",
            test.name()
        )));
    }

    // The fake grid comes up here, before anything else needs it: it registers
    // the accounts, so it is also where the credentials come from. It is held
    // for the whole run — dropping it shuts every session and socket down. It
    // is started as the flavour `--grid` named, which is what makes
    // `--grid fake-opensim` a different grid rather than the same one with a
    // different label on the record.
    let fake = match args.grid {
        Grid::FakeSl | Grid::FakeOpensim => Some(
            FakeGridHarness::start(args.grid, test.fake_roles())
                .await
                .map_err(|error| Error::Test(error.to_string()))?,
        ),
        Grid::Opensim | Grid::Aditi => None,
    };
    let credentials = match &fake {
        Some(harness) => harness.credentials().clone(),
        None => {
            let path = args
                .credentials
                .clone()
                .or_else(|| default_credentials(args.grid))
                .ok_or_else(|| {
                    Error::Auth(format!(
                        "grid {} has no default credentials file",
                        args.grid
                    ))
                })?;
            Credentials::load(&path).map_err(|error| Error::Auth(error.to_string()))?
        }
    };
    let primary = credentials
        .select(args.avatar.as_deref())
        .map_err(|error| Error::Auth(error.to_string()))?;

    // Optional environment-specific fixtures (e.g. a pre-made group the
    // membership cases reuse instead of creating one per run). Absent by default,
    // especially on OpenSim where creating per run is free.
    let fixtures = match &fake {
        Some(_harness) => FakeGridHarness::fixtures(),
        None => Fixtures::load(args.grid, args.fixtures.as_deref())?,
    };

    // Avatar-availability precondition: refuse only when more avatars are needed
    // than the file provides, before any login happens.
    let accounts = test.accounts_on(args.grid);
    let secondary = if accounts >= 2 {
        let resolved = resolve_secondary(&credentials, primary, args.secondary.as_deref());
        Some(resolved.ok_or_else(|| Error::NotEnoughAvatars {
            test: test.name().to_owned(),
            needed: accounts,
            found: 1,
        })?)
    } else {
        None
    };
    let tertiary = if accounts >= 3 {
        let secondary = secondary.ok_or_else(|| Error::NotEnoughAvatars {
            test: test.name().to_owned(),
            needed: accounts,
            found: 1,
        })?;
        let resolved = resolve_tertiary(&credentials, primary, secondary, args.tertiary.as_deref());
        Some(resolved.ok_or_else(|| Error::NotEnoughAvatars {
            test: test.name().to_owned(),
            needed: accounts,
            found: 2,
        })?)
    } else {
        None
    };

    let state_dir = repo_root.join(".sl-conformance");
    let records_dir = repo_root.join("records");
    let version = clap::crate_version!();

    // Per-avatar aditi cooldown (no guard on the local OpenSim grid), shared
    // with every other unattended harness. Under a rationd grant of aditi's
    // avatars (`ration run --lock account:aditi:N -- sl-conformance …`), its
    // first login of each avatar it holds was spaced by rationd and goes at
    // once; a relogin of the run still waits.
    let grant = RationGrant::from_env_for(ADITI_ACCOUNT_POOL, &credentials)
        .map_err(|error| Error::Test(error.to_string()))?;
    let cooldown = LoginCooldown::shared()
        .map_err(|error| Error::Test(error.to_string()))?
        .with_grant(grant);
    if args.grid.needs_cooldown() {
        context::enforce_cooldown(&cooldown, &avatar_label(primary), args.force)
            .map_err(|error| Error::Test(error.to_string()))?;
        if let Some(secondary) = secondary {
            context::enforce_cooldown(&cooldown, &avatar_label(secondary), args.force)
                .map_err(|error| Error::Test(error.to_string()))?;
        }
        if let Some(tertiary) = tertiary {
            context::enforce_cooldown(&cooldown, &avatar_label(tertiary), args.force)
                .map_err(|error| Error::Test(error.to_string()))?;
        }
    }

    tracing::info!(
        "running test `{}` on {} as {}",
        test.name(),
        args.grid,
        avatar_label(primary)
    );

    // A case that asks for the inventory disk cache gets a cleared per-case,
    // per-grid directory under the (gitignored) state dir, so it starts cold and
    // the cache it writes on disconnect is the one its relogin reads back. Cleared
    // each run so a prior invocation's cache cannot warm this one's cold phase.
    let primary_cache_dir = if test.inventory_cache() {
        let dir = state_dir
            .join("inventory-cache")
            .join(test.name())
            .join(args.grid.dir_name());
        let _removed = fs_err::remove_dir_all(&dir);
        fs_err::create_dir_all(&dir).map_err(|error| Error::Test(error.to_string()))?;
        Some(dir)
    } else {
        None
    };

    // The `start` location every avatar logs in at. Almost every case keeps the
    // default `"last"`; a case that must be co-located with a fixed in-world
    // resource (the Phase 8/9 object/scripting cases and their OAR object in the
    // OpenSim "Default Region") overrides it. The same location is used for every
    // avatar so a multi-avatar case that overrides lands them together.
    //
    // A case that rezzes objects logs in at the fixtures' build location
    // instead, when the operator named one: the last location on Second Life is
    // often land that refuses the rez.
    let start_location = match fixtures.build_location() {
        Some(build) if test.rezzes_objects() => build.to_owned(),
        _ => test.start_location(args.grid).to_owned(),
    };
    let start_location = start_location.as_str();

    let primary_spec = context::LoginSpec {
        grid: args.grid,
        avatar: primary,
        channel: CHANNEL,
        version,
        start_location,
        cooldown: &cooldown,
        force: args.force,
        cache_dir: primary_cache_dir,
        probe: if test.probes_arrival() {
            sl_client_tokio::CircuitProbe::Observe
        } else {
            sl_client_tokio::CircuitProbe::Off
        },
        options: None,
        capabilities: None,
        handshake_flags: sl_client_tokio::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
    };
    // The estate owner on call, for a case that keeps one: logged in only
    // when the case asks, like every other login of the run otherwise. An
    // estate owner that is one of the case's own avatars is not kept, since
    // that avatar is logged in already.
    let estate = credentials
        .select(Some(ESTATE_OWNER))
        .ok()
        .filter(|estate| {
            test.estate_on_call()
                && distinct(estate, primary)
                && secondary.is_none_or(|secondary| distinct(estate, secondary))
                && tertiary.is_none_or(|tertiary| distinct(estate, tertiary))
        })
        .map(|estate| context::StandbyLogin::new(estate, &primary_spec));
    let primary_session = context::login(primary_spec)
        .await
        .map_err(|error| Error::Test(error.to_string()))?;
    let secondary_session = match secondary {
        Some(secondary) => Some(
            context::login(context::LoginSpec {
                grid: args.grid,
                avatar: secondary,
                channel: CHANNEL,
                version,
                start_location,
                cooldown: &cooldown,
                force: args.force,
                cache_dir: None,
                probe: sl_client_tokio::CircuitProbe::Off,
                options: None,
                capabilities: None,
                handshake_flags: sl_client_tokio::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
            })
            .await
            .map_err(|error| Error::Test(error.to_string()))?,
        ),
        None => None,
    };
    let tertiary_session = match tertiary {
        Some(tertiary) => Some(
            context::login(context::LoginSpec {
                grid: args.grid,
                avatar: tertiary,
                channel: CHANNEL,
                version,
                start_location,
                cooldown: &cooldown,
                force: args.force,
                cache_dir: None,
                probe: sl_client_tokio::CircuitProbe::Off,
                options: None,
                capabilities: None,
                handshake_flags: sl_client_tokio::RegionHandshakeReplyFlags::CLIENT_DEFAULT,
            })
            .await
            .map_err(|error| Error::Test(error.to_string()))?,
        ),
        None => None,
    };

    let mut ctx = TestContext::new(
        args.grid,
        primary_session,
        secondary_session,
        tertiary_session,
        fixtures,
    )
    .with_probe_selection(args.probe.clone());
    if let Some(estate) = estate {
        ctx = ctx.with_estate(estate);
    }
    // On the fake grid the case may also drive the simulator; hand it the
    // grid-side handle onto the primary's session, now that it exists.
    if let Some(harness) = &fake {
        ctx = ctx.with_fake(
            harness
                .control_for(primary)
                .await
                .map_err(|error| Error::Test(error.to_string()))?,
        );
    }
    // Run the body isolated: a panic or a hang inside it fails this one case and
    // still reaches the logout + record path below, rather than aborting the
    // process with the avatars left logged in on the grid.
    let case_timeout = args
        .timeout
        .map_or_else(|| test.timeout(), std::time::Duration::from_secs);
    // Then clear away whatever the body rezzed and left standing — above all
    // when it was cancelled before its own derez.
    let outcome = isolate::run_and_clear(test.as_ref(), &mut ctx, case_timeout).await;
    let (metrics, completeness, completeness_note, primary_sess, secondary_sess, tertiary_sess) =
        ctx.into_parts();

    // Log out cleanly regardless of the test outcome.
    if let Err(error) = primary_sess.logout().await {
        tracing::warn!("primary logout error: {error}");
    }
    if let Some(session) = secondary_sess
        && let Err(error) = session.logout().await
    {
        tracing::warn!("secondary logout error: {error}");
    }
    if let Some(session) = tertiary_sess
        && let Err(error) = session.logout().await
    {
        tracing::warn!("tertiary logout error: {error}");
    }

    write_record(
        &repo_root,
        &records_dir,
        args.grid,
        test.as_ref(),
        RunResult {
            outcome,
            metrics,
            completeness,
            completeness_note,
        },
    )
}

/// Run every offline case on the fake flavour `only` names, or on both, and
/// record each run — the fake columns the reporter sets beside the live grid
/// each flavour imitates.
///
/// A failing case is recorded and reported and the sweep goes on; the error at
/// the end counts them.
///
/// # Errors
///
/// Returns [`Error::NotApplicable`] if `only` is a live grid, and
/// [`Error::Test`] if any case failed or could not start (each is also printed
/// as it happens), or the git / record errors of writing a record.
async fn run_offline(only: Option<Grid>) -> Result<(), Error> {
    let repo_root = gitinfo::repo_root(Path::new(".")).map_err(Error::Git)?;
    init_logging(&repo_root.join("sl-conformance.log"))?;
    let records_dir = repo_root.join("records");
    let flavours: Vec<Grid> = match only {
        Some(grid) if grid.is_fake() => vec![grid],
        Some(grid) => {
            return Err(Error::NotApplicable {
                test: "run-offline".to_owned(),
                grid,
            });
        }
        None => vec![Grid::FakeSl, Grid::FakeOpensim],
    };
    let mut failed: Vec<String> = Vec::new();
    for flavour in flavours {
        for name in OFFLINE_CASES {
            let test = find(name).ok_or_else(|| Error::UnknownTest((*name).to_owned()))?;
            if !test.grids().contains(&flavour) {
                continue;
            }
            tracing::info!("running test `{name}` on {flavour}");
            let fake_run = match run_case(test.as_ref(), flavour).await {
                Ok(fake_run) => fake_run,
                Err(failure) => {
                    print_line(&format!(
                        "FAIL: {name} on {flavour} did not start — {failure}"
                    ));
                    failed.push(format!("{name} on {flavour}"));
                    continue;
                }
            };
            let recorded = write_record(
                &repo_root,
                &records_dir,
                flavour,
                test.as_ref(),
                RunResult {
                    outcome: fake_run.outcome,
                    metrics: fake_run.metrics,
                    completeness: fake_run.completeness,
                    completeness_note: fake_run.note,
                },
            );
            match recorded {
                Ok(()) => {}
                // The case failed: already printed and recorded.
                Err(Error::Test(_reason)) => failed.push(format!("{name} on {flavour}")),
                Err(other) => return Err(other),
            }
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(Error::Test(format!(
            "{} offline run(s) failed: {}",
            failed.len(),
            failed.join(", ")
        )))
    }
}

/// What one finished case leaves behind: whether it passed, what it measured,
/// and how much of the behaviour it actually covered. Everything the record's
/// `run` entry is built from, as against the four arguments that say *where*
/// the record goes.
#[derive(Debug)]
struct RunResult {
    /// Whether the case passed, and why it did not.
    outcome: Result<(), TestFailure>,
    /// What the case measured while it ran.
    metrics: sl_conformance::metrics::Metrics,
    /// How much of the behaviour the case actually covers.
    completeness: record::Completeness,
    /// The note explaining a less-than-full completeness.
    completeness_note: Option<String>,
}

/// Build and append the record for a finished run.
fn write_record(
    repo_root: &Path,
    records_dir: &Path,
    grid: Grid,
    test: &dyn GridTest,
    result: RunResult,
) -> Result<(), Error> {
    let RunResult {
        outcome,
        metrics,
        completeness,
        completeness_note,
    } = result;
    let describe = gitinfo::behavior_describe(repo_root).map_err(Error::Git)?;
    let passed = outcome.is_ok();
    if let Err(error) = &outcome {
        tracing::error!("test failed: {error}");
    }
    let (values, meta) = metrics.into_parts();
    let run = Run {
        behavior_describe: describe.describe_string(),
        dirty: describe.dirty,
        outcome: if passed { Outcome::Pass } else { Outcome::Fail },
        completeness,
        completeness_note,
        recorded_at: context::now_rfc3339().map_err(|error| Error::Test(error.to_string()))?,
        sl_conformance_version: clap::crate_version!().to_owned(),
        metrics: values,
        metric_meta: meta,
    };
    Record::append(records_dir, grid, test.name(), run).map_err(Error::Record)?;
    // The record deliberately carries no failure text (it is committed, and a
    // message can quote grid content), so the reason is reported here and in the
    // log instead.
    print_line(&format!(
        "{}: {} on {} at {}{}",
        if passed { "PASS" } else { "FAIL" },
        test.name(),
        grid,
        describe.describe_string(),
        match &outcome {
            Ok(()) => String::new(),
            Err(failure) => format!(" — {failure}"),
        },
    ));
    match outcome {
        Ok(()) => Ok(()),
        Err(failure) => Err(Error::Test(format!(
            "test `{}` failed: {failure}",
            test.name()
        ))),
    }
}

/// Initialise the always-on file log (trace) plus an env-filtered stderr layer.
///
/// # Errors
///
/// Returns [`Error::Log`] if the subscriber cannot be installed.
fn init_logging(log_file: &Path) -> Result<(), Error> {
    // A `differential` run makes two runs in one process.
    if tracing::dispatcher::has_been_set() {
        return Ok(());
    }
    let directory = log_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let file_name = log_file.file_name().map_or_else(
        || std::ffi::OsString::from("sl-conformance.log"),
        std::ffi::OsString::from,
    );
    let appender = tracing_appender::rolling::never(directory, file_name);
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(appender)
        .with_filter(tracing_subscriber::EnvFilter::new("trace"));
    let stderr_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_unset| tracing_subscriber::EnvFilter::new("info"));
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .with_filter(stderr_filter);
    tracing_subscriber::registry()
        .with(file_layer)
        .with(stderr_layer)
        .try_init()
        .map_err(|error| Error::Log(error.to_string()))
}

/// Write the runner's man page into `output_dir`.
///
/// # Errors
///
/// Returns [`Error::Log`] if the page cannot be rendered or written.
fn generate_manpage(output_dir: &Path) -> Result<(), Error> {
    let command = <Options as clap::CommandFactory>::command();
    let man = clap_mangen::Man::new(command);
    let mut buffer: Vec<u8> = Vec::new();
    man.render(&mut buffer)
        .map_err(|error| Error::Log(error.to_string()))?;
    fs_err::create_dir_all(output_dir).map_err(|error| Error::Log(error.to_string()))?;
    fs_err::write(output_dir.join("sl-conformance.1"), buffer)
        .map_err(|error| Error::Log(error.to_string()))
}

/// Write shell completions for `shell` to `output_file`.
///
/// # Errors
///
/// Returns [`Error::Log`] if the file cannot be written.
fn generate_completion(output_file: &Path, shell: clap_complete::aot::Shell) -> Result<(), Error> {
    let mut command = <Options as clap::CommandFactory>::command();
    let mut file =
        fs_err::File::create(output_file).map_err(|error| Error::Log(error.to_string()))?;
    clap_complete::aot::generate(shell, &mut command, "sl-conformance", &mut file);
    Ok(())
}

/// The runner command-line.
#[derive(clap::Parser, Debug)]
#[clap(
    name = "sl-conformance",
    about = clap::crate_description!(),
    author = clap::crate_authors!(),
    version = clap::crate_version!(),
)]
struct Options {
    /// The subcommand to run.
    #[clap(subcommand)]
    command: Subcommand,
}

/// The runner subcommands. There is intentionally no "run all" variant for a
/// live grid.
#[derive(clap::Subcommand, Debug)]
enum Subcommand {
    /// Run exactly one test against one grid and record the result.
    Run(RunArgs),
    /// Run every offline case on the fake grid — both flavours, or the one
    /// `--grid` names — and record each result.
    RunOffline(RunOfflineArgs),
    /// Compare the committed LSL probe results grid against grid: what
    /// differs beyond the tolerance model (minted ids, a float's last digit,
    /// the fields a probe marks as measurements, the order of unordered
    /// records). No login.
    CompareProbes(CompareProbesArgs),
    /// Run LSL probes on a live grid and on the fake flavour imitating it,
    /// and print what differs between the two transcripts: the named
    /// probes, or the differential suite.
    Differential(DifferentialArgs),
    /// List the registered tests.
    List(ListArgs),
    /// Generate the man page.
    GenerateManpage {
        /// The directory to write the man page into.
        #[clap(long)]
        output_dir: PathBuf,
    },
    /// Generate shell completions.
    GenerateShellCompletion {
        /// The file to write completions into.
        #[clap(long)]
        output_file: PathBuf,
        /// The shell to generate completions for.
        #[clap(long)]
        shell: clap_complete::aot::Shell,
    },
}

/// Arguments for the `run` subcommand.
#[derive(clap::Args, Debug)]
struct RunArgs {
    /// The grid to test against.
    #[clap(long, value_enum)]
    grid: Grid,
    /// The primary avatar name in the credentials file (defaults to the file's
    /// default avatar).
    #[clap(long)]
    avatar: Option<String>,
    /// The secondary avatar name for two-account tests.
    #[clap(long)]
    secondary: Option<String>,
    /// The tertiary avatar name for three-account tests.
    #[clap(long)]
    tertiary: Option<String>,
    /// The credentials TOML file (defaults per grid: credentials.toml /
    /// credentials.aditi.toml).
    #[clap(long)]
    credentials: Option<PathBuf>,
    /// The fixtures TOML file (defaults per grid: fixtures.toml /
    /// fixtures.aditi.toml; absent default file means "no fixtures").
    #[clap(long)]
    fixtures: Option<PathBuf>,
    /// Bypass the per-avatar aditi login cooldown.
    #[clap(long)]
    force: bool,
    /// Override the case's overall timeout, in seconds. A case body still
    /// running when it elapses is cancelled and recorded as a timeout failure.
    #[clap(long, value_name = "SECONDS")]
    timeout: Option<u64>,
    /// Run only this probe of the LSL probe corpus (repeatable), for the
    /// `lsl-probes` cases; without it they run every probe.
    #[clap(long, value_name = "PROBE_ID")]
    probe: Vec<String>,
    /// The single test to run.
    test: String,
}

/// Arguments for the `run-offline` subcommand.
#[derive(clap::Args, Debug)]
struct RunOfflineArgs {
    /// Restrict the sweep to one fake flavour (`fake-sl` or `fake-opensim`).
    #[clap(long, value_enum)]
    grid: Option<Grid>,
}

/// Arguments for the `compare-probes` subcommand.
#[derive(clap::Args, Debug)]
struct CompareProbesArgs {
    /// A results grid to compare (repeatable, in order: the first that has
    /// a result is the baseline); without it, every results grid.
    #[clap(long, value_name = "RESULTS_GRID")]
    grid: Vec<String>,
    /// The probe ids to compare; without any, every probe.
    probes: Vec<String>,
}

/// Arguments for the `differential` subcommand.
#[derive(clap::Args, Debug)]
struct DifferentialArgs {
    /// The live grid; the fake flavour imitating it is the other run.
    #[clap(long, value_enum, default_value = "opensim")]
    grid: Grid,
    /// The primary avatar name in the live grid's credentials file.
    #[clap(long)]
    avatar: Option<String>,
    /// The secondary avatar name in the live grid's credentials file.
    #[clap(long)]
    secondary: Option<String>,
    /// The live grid's credentials TOML file.
    #[clap(long)]
    credentials: Option<PathBuf>,
    /// The live grid's fixtures TOML file.
    #[clap(long)]
    fixtures: Option<PathBuf>,
    /// Override each run's timeout, in seconds.
    #[clap(long, value_name = "SECONDS")]
    timeout: Option<u64>,
    /// The probe ids to run; without any, the differential suite.
    probes: Vec<String>,
}

/// Arguments for the `list` subcommand.
#[derive(clap::Args, Debug)]
struct ListArgs {
    /// Restrict the listing to tests applicable to this grid.
    #[clap(long, value_enum)]
    grid: Option<Grid>,
}

/// A runner error.
#[derive(Debug, thiserror::Error)]
enum Error {
    /// A git error computing the repository root or describe.
    #[error("git error: {0}")]
    Git(gitinfo::GitError),
    /// Credentials could not be loaded or an avatar could not be selected.
    #[error("credentials error: {0}")]
    Auth(String),
    /// The fixtures file could not be loaded or parsed.
    #[error("fixtures error: {0}")]
    Fixtures(#[from] sl_conformance::fixtures::FixturesError),
    /// The named test is not registered.
    #[error("unknown test `{0}`")]
    UnknownTest(String),
    /// The test does not apply to the chosen grid.
    #[error("test `{test}` does not apply to grid {grid}")]
    NotApplicable {
        /// The test name.
        test: String,
        /// The grid that was requested.
        grid: Grid,
    },
    /// The test needs more avatars than the credentials provide.
    #[error("test `{test}` needs {needed} avatars but only {found} configured")]
    NotEnoughAvatars {
        /// The test name.
        test: String,
        /// The number of avatars required.
        needed: u8,
        /// The number of avatars found.
        found: u8,
    },
    /// A test run failed, or a cooldown blocked it.
    #[error("{0}")]
    Test(String),
    /// A record could not be written.
    #[error("record error: {0}")]
    Record(record::RecordError),
    /// Logging or output-generation failed.
    #[error("{0}")]
    Log(String),
}
