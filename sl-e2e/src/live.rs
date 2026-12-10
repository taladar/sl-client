//! A live grid's accounts: which avatar of its credentials file each stage
//! viewer logs in as, where, and at which login URI.
//!
//! - `SL_E2E_CREDENTIALS` names the credentials file; unset, it is the
//!   workspace's `credentials.toml` (OpenSim) or `credentials.aditi.toml`
//!   (aditi) — the files `sl-conformance` and the viewer read.
//! - `SL_E2E_AVATARS` lists the avatar keys (`[avatars.<key>]`) in the order
//!   the stage's viewers take them, comma-separated; unset, `primary`,
//!   `secondary` and `tertiary` come first and every other key follows in
//!   sorted order.
//! - `SL_E2E_START` is the start location every viewer logs in at (`last`,
//!   `home` or `uri:Region&x&y&z`); unset, the grid's
//!   ([`Grid::default_start`]): on OpenSim one spot for every viewer of a
//!   stage, picked by its first avatar, so that stages running at once start
//!   apart; `last` on aditi.
//! - `RATION_UNITS` names the avatars rationd (the machine's resource broker)
//!   assigned the test, when the run claims the grid's account pools
//!   (`account:opensim` or `account:aditi` for ordinary avatars, and
//!   `account:<grid>-<type>` for a type of avatar a test must ask for by
//!   name, such as OpenSim's estate owner; units named by the credentials
//!   file's keys): the viewers take exactly those, every pool's together,
//!   whatever `SL_E2E_AVATARS` says, so that tests running at the same time
//!   never share an avatar.
//!   They take them in the default order above, so a test that claims the
//!   whole pool (one that must have the region to itself) has the avatars of
//!   a run without rationd. The nextest profiles `live-opensim` and `live-aditi`
//!   claim the pools. Without such units (no rationd, the plain `live`
//!   profile) the order above applies, and the live tests must run one at a
//!   time.

use std::path::{Path, PathBuf};

use sl_client_bevy::StartLocation;
use sl_repl::{Avatar, Credentials};

use crate::error::StageError;
use crate::grid::Grid;

/// The variable naming a live grid's credentials file.
pub const CREDENTIALS_VARIABLE: &str = "SL_E2E_CREDENTIALS";

/// The variable ordering the avatar keys the viewers take.
pub const AVATARS_VARIABLE: &str = "SL_E2E_AVATARS";

/// The variable naming the start location on a live grid.
pub const START_VARIABLE: &str = "SL_E2E_START";

/// The variable carrying the units rationd assigned the test's grant, as
/// JSON: `{"account:aditi": [{"name": "primary"}, …], …}`.
pub const UNITS_VARIABLE: &str = "RATION_UNITS";

/// The keys the viewers take first, in this order, when `SL_E2E_AVATARS`
/// is unset — the keys the credentials files and `sl-conformance` use.
const PREFERRED: [&str; 3] = ["primary", "secondary", "tertiary"];

/// One account of a live grid.
#[derive(Debug, Clone)]
pub(crate) struct LiveAccount {
    /// Its key in the credentials file.
    pub(crate) key: String,
    /// Its credentials.
    pub(crate) avatar: Avatar,
    /// The login URI it logs in at.
    pub(crate) login_uri: String,
}

impl LiveAccount {
    /// Its `First Last` name: its cooldown stamp, and what the grid calls it.
    pub(crate) fn name(&self) -> String {
        format!("{} {}", self.avatar.first(), self.avatar.last())
    }
}

/// A live grid's accounts, in the order the viewers take them, and where
/// they start.
#[derive(Debug, Clone)]
pub(crate) struct LiveAccounts {
    /// The credentials file, which a process viewer is handed.
    pub(crate) file: PathBuf,
    /// The accounts, in order.
    pub(crate) accounts: Vec<LiveAccount>,
    /// Where every viewer starts.
    pub(crate) start: StartLocation,
    /// The account pools rationd assigned the accounts from, by name, if it
    /// did: then they are all the test may use.
    pub(crate) assigned_from: Option<String>,
}

/// The account pool of `grid` that rationd hands avatars out of.
fn account_pool(grid: Grid) -> String {
    format!("account:{}", grid.name())
}

/// Sorts assigned avatar keys as the credentials file's are taken by default:
/// the preferred keys first, the rest by name. Viewers then take the avatars
/// they took before rationd assigned them wherever those were assigned, as
/// some tests know who stands where (`primary` in Mauve on aditi), and a
/// claim on the whole pool gets exactly the fixed assignment.
fn sort_preferred(keys: &mut [String]) {
    keys.sort_by(|a, b| {
        let rank = |key: &str| {
            PREFERRED
                .iter()
                .position(|preferred| *preferred == key)
                .unwrap_or(PREFERRED.len())
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
}

/// Whether `resource` is one of `grid`'s account pools: its ordinary one,
/// `account:<grid>`, or one of a type of avatar, `account:<grid>-<type>` (on
/// OpenSim the estate owner, the grid god and the avatar that owns nothing
/// each have their own, so that only a test that claims one gets it).
fn is_account_pool_of(resource: &str, grid: Grid) -> bool {
    let pool = account_pool(grid);
    resource
        .strip_prefix(pool.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// The avatars rationd assigned from `grid`'s account pools.
#[derive(Debug, PartialEq, Eq)]
struct Assigned {
    /// The pools they came from, by name.
    pools: Vec<String>,
    /// Their keys, every pool's together.
    keys: Vec<String>,
}

/// The avatar keys rationd assigned from `grid`'s account pools, read from
/// `units` (a [`UNITS_VARIABLE`] value), or `None` when it assigned none:
/// no rationd, or the run claims no account.
///
/// # Errors
///
/// [`StageError::Credentials`] when `units` is not the JSON rationd writes,
/// or when it assigned accounts of another grid only: the run claims one
/// grid's avatars and logs into another, so nothing keeps two tests off the
/// same avatar.
fn assigned_keys(grid: Grid, units: Option<&str>) -> Result<Option<Assigned>, StageError> {
    let Some(units) = units.map(str::trim).filter(|units| !units.is_empty()) else {
        return Ok(None);
    };
    let units: serde_json::Map<String, serde_json::Value> = serde_json::from_str(units)
        .map_err(|error| StageError::Credentials(format!("{UNITS_VARIABLE}: {error}")))?;
    let mut assigned = Assigned {
        pools: Vec::new(),
        keys: Vec::new(),
    };
    for (pool, pool_units) in units
        .iter()
        .filter(|(resource, _)| is_account_pool_of(resource, grid))
    {
        assigned.pools.push(pool.clone());
        for unit in pool_units.as_array().into_iter().flatten() {
            let name = unit
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    StageError::Credentials(format!(
                        "{UNITS_VARIABLE}: a unit of {pool} without a name: {unit}"
                    ))
                })?;
            assigned.keys.push(name.to_owned());
        }
    }
    if assigned.pools.is_empty() {
        if let Some(other) = units
            .keys()
            .find(|resource| resource.starts_with("account:"))
        {
            return Err(StageError::Credentials(format!(
                "rationd assigned avatars of {other}, but the stage runs on the {grid} grid: \
                 run it with the nextest profile live-{grid}"
            )));
        }
        return Ok(None);
    }
    Ok(Some(assigned))
}

impl LiveAccounts {
    /// Why a stage with `viewers` viewers cannot run with these accounts
    /// although the run is set up for it: rationd assigned fewer avatars than
    /// it has viewers, which the test's claim in `.config/nextest.toml` has
    /// to say. `None` when it can, or when the accounts are the credentials
    /// file's (too few of those is a skip).
    pub(crate) fn too_few_assigned(&self, viewers: usize) -> Option<String> {
        let pools = self.assigned_from.as_deref()?;
        (self.accounts.len() < viewers).then(|| {
            format!(
                "rationd assigned {} avatar(s) of {pools} and the stage has {viewers} \
                 viewers: claim as many for this test in .config/nextest.toml",
                self.accounts.len()
            )
        })
    }

    /// `grid`'s accounts, as the environment configures them.
    ///
    /// # Errors
    ///
    /// [`StageError::Credentials`] when the file cannot be read, a key named
    /// in `SL_E2E_AVATARS` is not in it, an avatar's login URI cannot be
    /// resolved, or `SL_E2E_START` is not a start location.
    pub(crate) fn from_env(grid: Grid) -> Result<Self, StageError> {
        let file = match std::env::var_os(CREDENTIALS_VARIABLE) {
            Some(file) => PathBuf::from(file),
            None => {
                let name = grid.credentials_file().ok_or_else(|| {
                    StageError::Credentials(format!("the {grid} grid has no credentials file"))
                })?;
                workspace_root().join(name)
            }
        };
        let mut assigned = assigned_keys(grid, std::env::var(UNITS_VARIABLE).ok().as_deref())?;
        if let Some(assigned) = &mut assigned {
            sort_preferred(&mut assigned.keys);
        }
        let order = match &assigned {
            Some(assigned) => Some(assigned.keys.join(",")),
            None => std::env::var(AVATARS_VARIABLE).ok(),
        };
        let start = std::env::var(START_VARIABLE).ok();
        let mut live = Self::load(grid, &file, order.as_deref(), start.as_deref())?;
        live.assigned_from = assigned.map(|assigned| assigned.pools.join(", "));
        let keys: Vec<&str> = live
            .accounts
            .iter()
            .map(|account| account.key.as_str())
            .collect();
        match &live.assigned_from {
            Some(pool) => tracing::info!(
                "the viewers take the avatars rationd assigned from {pool}: {}",
                keys.join(", ")
            ),
            None => tracing::info!(
                "the viewers take the avatars of {} in this order: {}",
                file.display(),
                keys.join(", ")
            ),
        }
        Ok(live)
    }

    /// `grid`'s accounts from the credentials `file`, taken in `order` (a
    /// comma-separated key list) and starting at `start`, each defaulted as
    /// the module says.
    ///
    /// # Errors
    ///
    /// As [`from_env`](Self::from_env).
    pub(crate) fn load(
        grid: Grid,
        file: &Path,
        order: Option<&str>,
        start: Option<&str>,
    ) -> Result<Self, StageError> {
        let credentials = Credentials::load(file)
            .map_err(|error| StageError::Credentials(format!("{}: {error}", file.display())))?;
        let accounts = avatar_order(&credentials, order)
            .into_iter()
            .map(|key| {
                let avatar = credentials
                    .select(Some(&key))
                    .map_err(|error| {
                        StageError::Credentials(format!("{}: {error}", file.display()))
                    })?
                    .clone();
                let login_uri = login_uri(grid, &avatar).ok_or_else(|| {
                    StageError::Credentials(format!(
                        "avatar {key} of {} names a grid with no known login URI",
                        file.display()
                    ))
                })?;
                Ok(LiveAccount {
                    key,
                    avatar,
                    login_uri,
                })
            })
            .collect::<Result<Vec<_>, StageError>>()?;
        // The first avatar's place in the default order picks the spot: two
        // stages running at once never share an avatar, so never a spot.
        let place = accounts
            .first()
            .and_then(|first| {
                avatar_order(&credentials, None)
                    .iter()
                    .position(|key| *key == first.key)
            })
            .unwrap_or(0);
        let start = start
            .map(str::trim)
            .filter(|start| !start.is_empty())
            .unwrap_or_else(|| grid.default_start(place))
            .parse()
            .map_err(|error| StageError::Credentials(format!("{START_VARIABLE}: {error}")))?;
        // Absolute: a process viewer runs in its own directory.
        let file = std::path::absolute(file)
            .map_err(|error| StageError::Credentials(format!("{}: {error}", file.display())))?;
        Ok(Self {
            file,
            accounts,
            start,
            assigned_from: None,
        })
    }
}

/// The workspace root this crate was built in, where the credentials files
/// are.
fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap_or(manifest).to_path_buf()
}

/// The avatar keys in the order the viewers take them: `order`'s, or the
/// preferred keys first and the rest sorted. A key `order` names twice is
/// taken once.
fn avatar_order(credentials: &Credentials, order: Option<&str>) -> Vec<String> {
    let names = credentials.avatar_names();
    let mut keys: Vec<String> = match order {
        Some(order) => order
            .split(',')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect(),
        None => PREFERRED
            .iter()
            .copied()
            .filter(|key| names.contains(key))
            .chain(names.iter().copied().filter(|key| !PREFERRED.contains(key)))
            .map(str::to_owned)
            .collect(),
    };
    let mut seen = Vec::new();
    keys.retain(|key| {
        let first = !seen.contains(key);
        if first {
            seen.push(key.clone());
        }
        first
    });
    keys
}

/// The login URI of `avatar` on `grid`: its own, else its grid nickname's,
/// else the grid's.
fn login_uri(grid: Grid, avatar: &Avatar) -> Option<String> {
    if let Some(uri) = avatar.login_uri() {
        return Some(uri.to_owned());
    }
    avatar
        .grid()
        .or_else(|| grid.nickname())
        .and_then(sl_client_bevy_viewer::grid_login_uri)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Assigned, LiveAccounts, assigned_keys, avatar_order, sort_preferred};
    use crate::error::StageError;
    use crate::grid::Grid;

    /// A credentials file with the conventional keys and one more, none with
    /// a login URI of its own but one.
    const CREDENTIALS: &str = "\
[avatars.estate-owner]
first = \"Estate\"
last = \"Owner\"
password = \"x\"

[avatars.secondary]
first = \"Second\"
last = \"Tester\"
password = \"x\"

[avatars.primary]
first = \"First\"
last = \"Tester\"
password = \"x\"
login_uri = \"http://127.0.0.1:9100/\"
";

    /// Write [`CREDENTIALS`] to a scratch file.
    fn credentials_file(name: &str) -> Result<std::path::PathBuf, std::io::Error> {
        let file = std::env::temp_dir().join(format!(
            "sl-e2e-credentials-{name}-{}.toml",
            std::process::id()
        ));
        fs_err::write(&file, CREDENTIALS)?;
        Ok(file)
    }

    /// Unset, the conventional keys come first and the rest follow sorted;
    /// set, the list is taken as given, once each.
    #[test]
    fn the_viewers_take_the_avatars_in_order() -> Result<(), String> {
        let credentials =
            sl_repl::Credentials::from_toml_str(CREDENTIALS).map_err(|error| error.to_string())?;
        assert_eq!(
            avatar_order(&credentials, None),
            ["primary", "secondary", "estate-owner"]
        );
        assert_eq!(
            avatar_order(&credentials, Some("secondary, primary,secondary")),
            ["secondary", "primary"]
        );
        Ok(())
    }

    /// Each account logs in at its own URI, else its grid's; the start is
    /// the grid's unless one is given.
    #[test]
    fn an_account_logs_in_at_its_own_uri_else_the_grids() -> Result<(), Box<dyn core::error::Error>>
    {
        let file = credentials_file("uri")?;
        let live = LiveAccounts::load(Grid::OpenSim, &file, None, None)?;
        let uris: Vec<&str> = live
            .accounts
            .iter()
            .map(|account| account.login_uri.as_str())
            .collect();
        assert_eq!(
            uris,
            [
                "http://127.0.0.1:9100/",
                "http://127.0.0.1:9000/",
                "http://127.0.0.1:9000/"
            ]
        );
        assert_eq!(live.start.to_wire_string(), "uri:Default Region&128&128&30");
        let aditi = LiveAccounts::load(
            Grid::Aditi,
            &file,
            Some("secondary"),
            Some("uri:Somewhere&10&20&30"),
        )?;
        assert_eq!(
            aditi
                .accounts
                .iter()
                .map(|account| account.login_uri.as_str())
                .collect::<Vec<_>>(),
            ["https://login.aditi.lindenlab.com/cgi-bin/login.cgi"]
        );
        assert_eq!(aditi.start.to_wire_string(), "uri:Somewhere&10&20&30");
        fs_err::remove_file(&file)?;
        Ok(())
    }

    /// On OpenSim a stage starts at the spot of its first avatar's place in
    /// the default order, so stages on different avatars start apart; on
    /// aditi every avatar starts where it was.
    #[test]
    fn a_stage_starts_at_its_first_avatars_spot() -> Result<(), Box<dyn core::error::Error>> {
        let file = credentials_file("spot")?;
        let start = |grid, order| -> Result<String, StageError> {
            Ok(LiveAccounts::load(grid, &file, Some(order), None)?
                .start
                .to_wire_string())
        };
        assert_eq!(
            start(Grid::OpenSim, "primary,secondary")?,
            "uri:Default Region&128&128&30"
        );
        assert_eq!(
            start(Grid::OpenSim, "secondary,primary")?,
            "uri:Default Region&40&216&23"
        );
        assert_eq!(
            start(Grid::OpenSim, "estate-owner")?,
            "uri:Default Region&40&40&23"
        );
        assert_eq!(start(Grid::Aditi, "estate-owner")?, "last");
        fs_err::remove_file(&file)?;
        Ok(())
    }

    /// The avatars rationd assigned from the grid's pools are the ones taken,
    /// every pool's together; units of other resources are not avatars (a
    /// pool whose name merely starts like the grid's included), and none at
    /// all leaves the credentials file's order.
    #[test]
    fn rationd_assigns_the_avatars_of_the_grids_pools() -> Result<(), StageError> {
        let units = r#"{
            "account:opensim": [{"name": "secondary"}],
            "account:opensim-object-free": [{"name": "resident", "data": {}}],
            "account:opensimulator": [{"name": "elsewhere"}],
            "worktree:/repo": [{"name": "wt1", "data": {"path": "/repo-wt1"}}]
        }"#;
        assert_eq!(
            assigned_keys(Grid::OpenSim, Some(units))?,
            Some(Assigned {
                pools: vec![
                    "account:opensim".to_owned(),
                    "account:opensim-object-free".to_owned()
                ],
                keys: vec!["secondary".to_owned(), "resident".to_owned()],
            })
        );
        assert_eq!(assigned_keys(Grid::OpenSim, None)?, None);
        let mut keys = ["resident", "secondary", "estate-owner", "primary"].map(str::to_owned);
        sort_preferred(&mut keys);
        assert_eq!(
            keys,
            ["primary", "secondary", "estate-owner", "resident"],
            "the viewers take them in the credentials file's default order"
        );
        assert_eq!(
            assigned_keys(Grid::OpenSim, Some(r#"{"worktree:/repo": []}"#))?,
            None
        );
        Ok(())
    }

    /// Avatars of another grid's pool mean the run claims the wrong pool,
    /// and too few assigned avatars a claim too small: both are errors, since
    /// a skip would hide them.
    #[test]
    fn a_wrong_or_too_small_claim_is_refused() -> Result<(), Box<dyn core::error::Error>> {
        let aditi = r#"{"account:aditi": [{"name": "primary"}]}"#;
        assert!(matches!(
            assigned_keys(Grid::OpenSim, Some(aditi)),
            Err(StageError::Credentials(message)) if message.contains("live-opensim")
        ));
        let file = credentials_file("assigned")?;
        let mut live = LiveAccounts::load(Grid::OpenSim, &file, Some("secondary"), None)?;
        assert_eq!(live.too_few_assigned(2), None, "unassigned: a skip");
        live.assigned_from = Some("account:opensim".to_owned());
        assert_eq!(live.too_few_assigned(1), None);
        assert!(
            live.too_few_assigned(2)
                .is_some_and(|problem| problem.contains("1 avatar(s) of account:opensim"))
        );
        fs_err::remove_file(&file)?;
        Ok(())
    }

    /// A key the credentials file does not have is an error, not a skip:
    /// the run was configured wrongly.
    #[test]
    fn an_unknown_avatar_key_is_refused() -> Result<(), std::io::Error> {
        let file = credentials_file("unknown")?;
        assert!(matches!(
            LiveAccounts::load(Grid::OpenSim, &file, Some("quaternary"), None),
            Err(StageError::Credentials(message)) if message.contains("quaternary")
        ));
        fs_err::remove_file(&file)?;
        Ok(())
    }
}
