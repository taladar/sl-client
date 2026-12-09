//! Optional, environment-specific test fixtures loaded from a gitignored
//! `fixtures.<grid>.toml` next to the credentials file.
//!
//! Some cases need a *stable, pre-existing* grid resource rather than one
//! created fresh on every run. On the throwaway local OpenSim grid, creating per
//! run is free and disposable, so no fixtures file is needed (the default is
//! empty). On Second Life, by contrast, creating a group costs **L$100**, the
//! grid has no on-demand group delete (an emptied group self-purges only after
//! ~48 h once it drops below two members), and the founder keeps a group slot
//! for every group they create until that purge — so a case that creates a group
//! per run both spends L$ and marches the founder toward Second Life's ~42-group
//! cap. To avoid that, such a case can be pointed at a **pre-made** group via
//! this file and reuse it across runs.
//!
//! The file is per grid (`fixtures.toml` for OpenSim, `fixtures.aditi.toml` for
//! aditi), mirroring the credentials-file naming, and is gitignored because the
//! ids in it are specific to one operator's avatars. Every field is optional; an
//! absent file is equivalent to an empty one.
//!
//! ```toml
//! # Pre-made open-enrollment groups the primary avatar owns, reused by the
//! # group cases instead of creating throwaway groups per run. A case takes the
//! # group(s) it needs by position: the membership/messaging cases use the
//! # first, `chat-invite-accept-decline` uses the first two (it needs two
//! # distinct pending sessions). On Second Life the secondary avatar should be
//! # a member of both and is left one, and neither should be founded or
//! # joined during the run's login: Second Life refuses the founder's
//! # session start in a group founded during its login, and invites a member
//! # that joined during its login by no line.
//! premade_groups = [
//!     "00000000-0000-0000-0000-000000000000",
//!     "11111111-1111-1111-1111-111111111111",
//! ]
//!
//! # A second, stable avatar whose profile the `avatar-properties` case reads.
//! # On OpenSim the case falls back to the local secondary test avatar, so this
//! # is only needed on Second Life (where there is no built-in second avatar).
//! other_avatar = "22222222-2222-2222-2222-222222222222"
//!
//! # A stable, fetchable mesh asset the `mesh-fetch-http` case pulls and decodes.
//! # Optional: absent it, the case scans the region's object stream for a
//! # mesh-shaped prim and records `partial` if it finds none.
//! mesh_asset = "33333333-3333-3333-3333-333333333333"
//!
//! # A stable experience the `experience-info` case resolves over
//! # `GetExperienceInfo` and searches for by name. Experiences are a Second Life
//! # feature the test avatar owns none of by default, so absent this the case
//! # records `partial`.
//! experience = "44444444-4444-4444-4444-444444444444"
//!
//! # Where the cases that rez objects log in, as a login `start` string. On
//! # Second Life the avatar's last location is often land that refuses a rez
//! # ("You cannot create objects here"), so a case that builds is pointed at a
//! # sandbox or a parcel the avatar may build on. Absent, such a case keeps
//! # the last location and records `partial` when the rez is refused.
//! build_location = "uri:Some Sandbox&128&128&25"
//!
//! # Where the `effects-sounds` case stands, in the build location's region:
//! # a parcel that allows building *and* avatar sounds (About Land's "avatar
//! # sounds: everyone"). A sandbox usually bars them, and a grid then passes
//! # no gesture sound on at all. Absent, the case stays at the build location.
//! sound_location = "uri:Some Sandbox&40&200&25"
//!
//! # Regions the `parcel-ban-line` case visits, in order, when the region it
//! # logged in to has no parcel that keeps strangers out. Absent, only the
//! # login region is looked at.
//! ban_line_regions = ["Some Mainland Region", "Another One"]
//!
//! # The group the `groups` census measures in: one the primary avatar owns,
//! # open to join, and that the secondary avatar is left a member of between
//! # runs (Second Life disbands a young group of fewer than two members).
//! # Absent, the census founds one and measures in that.
//! census_group = "55555555-5555-5555-5555-555555555555"
//!
//! # The e-mail address the `upload-http` case sends one postcard to. Absent,
//! # the case asks the `SendPostcard` capability for an uploader and posts
//! # nothing to it, so no mail is sent.
//! postcard_to = "somebody@example.org"
//!
//! # The parcel the `land-transactions` census sells, deeds and passes on:
//! # one the primary avatar owns. Absent on Second Life, the census measures
//! # only the refusals, on the parcel at the build location; on OpenSim it
//! # divides a corner off the region instead and needs none.
//! land_parcel = "66666666-6666-6666-6666-666666666666"
//!
//! # The group the `land-transactions` census deeds its parcel to: one the
//! # avatar that owns the land founded. Absent, the census founds one and
//! # prints its id to be named here.
//! land_group = "77777777-7777-7777-7777-777777777777"
//!
//! # The script engine settings the `lsl-probes` cases write into each result
//! # file's header, as the operator configured them (OpenSim's
//! # `MinTimerInterval`, `ScriptDelayFactor`, sensor limits). Absent, the
//! # header says the runner was not told.
//! lsl_settings = "MinTimerInterval=0.1 ScriptDelayFactor=1.0"
//! ```

use std::path::{Path, PathBuf};

use sl_client_tokio::{AgentKey, ExperienceKey, GroupKey, MeshKey, ParcelKey, Uuid, Vector};

use crate::grid::Grid;

/// Environment-specific fixtures for one grid.
#[derive(Clone, Debug, Default)]
pub struct Fixtures {
    /// Pre-made open-enrollment groups owned by the primary avatar, reused by the
    /// group cases (by position) instead of creating throwaway groups per run. An
    /// empty list (the default, and the norm on OpenSim) means "create per run".
    premade_groups: Vec<GroupKey>,
    /// A second, stable avatar whose profile the `avatar-properties` case reads.
    /// Needed only on Second Life, which has no built-in second avatar; on
    /// OpenSim the case falls back to the local secondary test avatar.
    other_avatar: Option<AgentKey>,
    /// A stable, fetchable mesh asset id the `mesh-fetch-http` case pulls and
    /// decodes. Optional: when absent the case instead scans the region's object
    /// stream for a mesh-shaped prim, and records `partial` if it finds none.
    mesh_asset: Option<MeshKey>,
    /// A stable experience the `experience-info` case resolves over
    /// `GetExperienceInfo` (and searches for by name over `FindExperienceByName`).
    /// Experiences are a Second Life feature with no stock OpenSim backend, and
    /// the test avatar owns none by default, so absent this the case has no
    /// guaranteed experience to resolve and records `partial`.
    experience: Option<ExperienceKey>,
    /// Where a case that rezzes objects logs in (a login `start` string,
    /// `"uri:Region&x&y&z"`), overriding its own
    /// [`start_location`](crate::registry::GridTest::start_location) — see
    /// [`GridTest::rezzes_objects`](crate::registry::GridTest::rezzes_objects).
    build_location: Option<String>,
    /// Where the `effects-sounds` case stands, in the build location's
    /// region: a parcel that allows building and avatar sounds.
    sound_location: Option<String>,
    /// The regions the `parcel-ban-line` case visits, in order, looking for a
    /// parcel that keeps strangers out, when its login region has none.
    ban_line_regions: Vec<String>,
    /// The address the `upload-http` case sends a postcard to; absent, it
    /// sends none.
    postcard_to: Option<String>,
    /// The group the `groups` census measures in; absent, it founds one.
    census_group: Option<GroupKey>,
    /// The parcel the `land-transactions` census works on; absent on Second
    /// Life, it measures only the refusals.
    land_parcel: Option<ParcelKey>,
    /// The group the `land-transactions` census deeds to; absent, it founds
    /// one.
    land_group: Option<GroupKey>,
    /// The script engine settings the `lsl-probes` cases state in a result
    /// file's header.
    lsl_settings: Option<String>,
}

/// The region-local position a login `start` string names
/// (`"uri:Region&x&y&z"`).
fn position_of(location: &str) -> Option<Vector> {
    let mut parts = location.split('&').skip(1);
    let mut coordinate = || parts.next()?.trim().parse::<f32>().ok();
    Some(Vector {
        x: coordinate()?,
        y: coordinate()?,
        z: coordinate()?,
    })
}

/// The raw TOML shape, before ids are parsed into typed keys.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFixtures {
    /// The pre-made group ids as UUID strings, parsed into
    /// [`Fixtures::premade_groups`].
    #[serde(default)]
    premade_groups: Vec<String>,
    /// The second-avatar id as a UUID string, parsed into
    /// [`Fixtures::other_avatar`].
    #[serde(default)]
    other_avatar: Option<String>,
    /// The mesh asset id as a UUID string, parsed into
    /// [`Fixtures::mesh_asset`].
    #[serde(default)]
    mesh_asset: Option<String>,
    /// The experience id as a UUID string, parsed into
    /// [`Fixtures::experience`].
    #[serde(default)]
    experience: Option<String>,
    /// The build location, verbatim ([`Fixtures::build_location`]).
    #[serde(default)]
    build_location: Option<String>,
    /// The sound location, verbatim ([`Fixtures::sound_position`]).
    #[serde(default)]
    sound_location: Option<String>,
    /// The region names, verbatim ([`Fixtures::ban_line_regions`]).
    #[serde(default)]
    ban_line_regions: Vec<String>,
    /// The postcard address, verbatim ([`Fixtures::postcard_to`]).
    #[serde(default)]
    postcard_to: Option<String>,
    /// The census group's id as a UUID string, parsed into
    /// [`Fixtures::census_group`].
    #[serde(default)]
    census_group: Option<String>,
    /// The land parcel's id as a UUID string, parsed into
    /// [`Fixtures::land_parcel`].
    #[serde(default)]
    land_parcel: Option<String>,
    /// The land group's id as a UUID string, parsed into
    /// [`Fixtures::land_group`].
    #[serde(default)]
    land_group: Option<String>,
    /// The script engine settings, verbatim ([`Fixtures::lsl_settings`]).
    #[serde(default)]
    lsl_settings: Option<String>,
}

/// Why a fixtures file could not be turned into [`Fixtures`].
#[expect(
    clippy::module_name_repetitions,
    reason = "matches the crate's `<Module>Error` convention (cf. gitinfo::GitError)"
)]
#[derive(Debug, thiserror::Error)]
pub enum FixturesError {
    /// The file could not be read.
    #[error("could not read fixtures file {path}: {source}")]
    Read {
        /// The path that could not be read.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// The TOML did not parse or did not match the expected shape.
    #[error("could not parse fixtures file {path}: {message}")]
    Parse {
        /// The path that failed to parse.
        path: PathBuf,
        /// The parser's message.
        message: String,
    },
    /// A field that should hold a UUID did not.
    #[error("fixtures field `{field}` is not a valid UUID: {value}")]
    BadUuid {
        /// The offending field name.
        field: &'static str,
        /// The value that failed to parse.
        value: String,
    },
}

impl Fixtures {
    /// These fixtures with the second, stable avatar set — what the fake grid
    /// supplies for itself.
    ///
    /// Every other grid reads this from a file an operator wrote, because on
    /// every other grid the second avatar is an account somebody created. The
    /// fake grid registers its own, so the one place that would have to be
    /// written down is instead handed over directly.
    #[must_use]
    pub const fn with_other_avatar(mut self, other_avatar: AgentKey) -> Self {
        self.other_avatar = Some(other_avatar);
        self
    }

    /// These fixtures with the stable experience set — what the fake grid
    /// supplies for itself, as it supplies
    /// [`with_other_avatar`](Self::with_other_avatar).
    #[must_use]
    pub const fn with_experience(mut self, experience: ExperienceKey) -> Self {
        self.experience = Some(experience);
        self
    }

    /// These fixtures with the regions `parcel-ban-line` looks for a closed
    /// parcel in after its login region — what the fake grid supplies for
    /// itself, as it supplies [`with_other_avatar`](Self::with_other_avatar).
    #[must_use]
    pub fn with_ban_line_regions(mut self, regions: Vec<String>) -> Self {
        self.ban_line_regions = regions;
        self
    }

    /// These fixtures with the census group set — what the fake grid supplies
    /// for itself, as it supplies [`with_other_avatar`](Self::with_other_avatar).
    #[must_use]
    pub const fn with_census_group(mut self, group: GroupKey) -> Self {
        self.census_group = Some(group);
        self
    }

    /// The default fixtures-file path for a grid (alongside the credentials
    /// file): `fixtures.toml` for OpenSim, `fixtures.<grid>.toml` otherwise,
    /// and `None` for a grid whose environment is not something an operator
    /// prepares.
    ///
    /// Either fake grid is that `None`: it *is* the fixture, so there is
    /// nothing for a file to point at — every id a case would look up there is
    /// a constant in [`sl_fake_grid::fixtures`], and both flavours serve the
    /// same fixture catalogue.
    #[must_use]
    pub fn default_path(grid: Grid) -> Option<PathBuf> {
        match grid {
            Grid::Opensim => Some(PathBuf::from("fixtures.toml")),
            Grid::Aditi => Some(PathBuf::from("fixtures.aditi.toml")),
            Grid::FakeSl | Grid::FakeOpensim => None,
        }
    }

    /// Load fixtures for `grid`.
    ///
    /// When `path` is `Some`, the file is required and a missing file is an
    /// error (the operator explicitly asked for it). When `path` is `None`, the
    /// grid's [`default_path`](Self::default_path) is consulted but a missing
    /// file is *not* an error — it yields the empty default, since most setups
    /// (and every OpenSim setup) need no fixtures.
    ///
    /// # Errors
    ///
    /// Returns a [`FixturesError`] if a required file is missing, an existing
    /// file cannot be read or parsed, or a field holds a malformed id.
    pub fn load(grid: Grid, path: Option<&Path>) -> Result<Self, FixturesError> {
        match path {
            Some(explicit) => Self::load_file(explicit),
            None => match Self::default_path(grid) {
                Some(default) if default.exists() => Self::load_file(&default),
                _absent => Ok(Self::default()),
            },
        }
    }

    /// Read and parse a fixtures file that is known to be wanted.
    fn load_file(path: &Path) -> Result<Self, FixturesError> {
        let text = fs_err::read_to_string(path).map_err(|source| FixturesError::Read {
            path: path.to_owned(),
            source,
        })?;
        let raw: RawFixtures = toml::from_str(&text).map_err(|error| FixturesError::Parse {
            path: path.to_owned(),
            message: error.to_string(),
        })?;
        Self::from_raw(raw)
    }

    /// Convert the parsed TOML into typed fixtures, validating ids.
    fn from_raw(raw: RawFixtures) -> Result<Self, FixturesError> {
        let premade_groups = raw
            .premade_groups
            .into_iter()
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(GroupKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "premade_groups",
                        value,
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let other_avatar = raw
            .other_avatar
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(AgentKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "other_avatar",
                        value,
                    })
            })
            .transpose()?;
        let mesh_asset = raw
            .mesh_asset
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(MeshKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "mesh_asset",
                        value,
                    })
            })
            .transpose()?;
        let experience = raw
            .experience
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(ExperienceKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "experience",
                        value,
                    })
            })
            .transpose()?;
        let census_group = raw
            .census_group
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(GroupKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "census_group",
                        value,
                    })
            })
            .transpose()?;
        let land_parcel = raw
            .land_parcel
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(ParcelKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "land_parcel",
                        value,
                    })
            })
            .transpose()?;
        let land_group = raw
            .land_group
            .map(|value| {
                Uuid::parse_str(&value)
                    .map(GroupKey::from)
                    .map_err(|_invalid| FixturesError::BadUuid {
                        field: "land_group",
                        value,
                    })
            })
            .transpose()?;
        Ok(Self {
            premade_groups,
            other_avatar,
            mesh_asset,
            experience,
            build_location: raw.build_location,
            sound_location: raw.sound_location,
            ban_line_regions: raw.ban_line_regions,
            postcard_to: raw.postcard_to,
            census_group,
            land_parcel,
            land_group,
            lsl_settings: raw.lsl_settings,
        })
    }

    /// Where a case that rezzes objects logs in on this grid, if the operator
    /// named a place that allows building.
    #[must_use]
    pub fn build_location(&self) -> Option<&str> {
        self.build_location.as_deref()
    }

    /// The region the build location is in (`"uri:Region&x&y&z"`), if the
    /// operator named one.
    #[must_use]
    pub fn build_region(&self) -> Option<&str> {
        self.build_location()?
            .strip_prefix("uri:")?
            .split('&')
            .next()
            .filter(|region| !region.is_empty())
    }

    /// The regions the `parcel-ban-line` case visits after its login region,
    /// in order, looking for a parcel that keeps strangers out.
    #[must_use]
    pub fn ban_line_regions(&self) -> &[String] {
        &self.ban_line_regions
    }

    /// The address the `upload-http` case sends a postcard to, if the
    /// operator named one.
    #[must_use]
    pub fn postcard_to(&self) -> Option<&str> {
        self.postcard_to.as_deref()
    }

    /// The script engine settings the `lsl-probes` cases state in a result
    /// file's header, if the operator named them.
    #[must_use]
    pub fn lsl_settings(&self) -> Option<&str> {
        self.lsl_settings.as_deref()
    }

    /// The region-local position named by [`build_location`](Self::build_location)
    /// (`"uri:Region&x&y&z"`), where a case that rezzes places its objects.
    ///
    /// The login itself may not land there — a region's telehub or a parcel's
    /// landing point redirects an arrival — so the cases rez at this position
    /// rather than next to wherever the avatar arrived.
    #[must_use]
    pub fn build_position(&self) -> Option<Vector> {
        position_of(self.build_location()?)
    }

    /// The region-local position of the spot the `effects-sounds` case stands
    /// at, if the operator named one: a parcel of the build location's region
    /// that allows building and avatar sounds.
    #[must_use]
    pub fn sound_position(&self) -> Option<Vector> {
        position_of(self.sound_location.as_deref()?)
    }

    /// The group the `groups` census measures in, if the operator named one.
    #[must_use]
    pub const fn census_group(&self) -> Option<GroupKey> {
        self.census_group
    }

    /// The parcel the `land-transactions` census works on, if the operator
    /// named one.
    #[must_use]
    pub const fn land_parcel(&self) -> Option<ParcelKey> {
        self.land_parcel
    }

    /// The group the `land-transactions` census deeds to, if the operator
    /// named one.
    #[must_use]
    pub const fn land_group(&self) -> Option<GroupKey> {
        self.land_group
    }

    /// The `index`-th pre-made group, if one is configured at that position for
    /// this grid. Cases take the group(s) they need by position (the
    /// membership/messaging cases use `0`; `chat-invite-accept-decline` uses `0`
    /// and `1`).
    #[must_use]
    pub fn premade_group(&self, index: usize) -> Option<GroupKey> {
        self.premade_groups.get(index).copied()
    }

    /// The configured second avatar whose profile the `avatar-properties` case
    /// reads, if any. Needed only on Second Life; OpenSim falls back to the local
    /// secondary test avatar.
    #[must_use]
    pub const fn other_avatar(&self) -> Option<AgentKey> {
        self.other_avatar
    }

    /// The configured fetchable mesh asset the `mesh-fetch-http` case pulls, if
    /// any. When absent the case scans the region's object stream for a
    /// mesh-shaped prim instead.
    #[must_use]
    pub const fn mesh_asset(&self) -> Option<MeshKey> {
        self.mesh_asset
    }

    /// The configured stable experience the `experience-info` case resolves and
    /// searches for, if any. When absent the case has no guaranteed experience to
    /// resolve and records `partial`.
    #[must_use]
    pub const fn experience(&self) -> Option<ExperienceKey> {
        self.experience
    }
}

#[cfg(test)]
mod tests {
    use super::{Fixtures, RawFixtures};
    use crate::grid::Grid;
    use pretty_assertions::{assert_eq, assert_ne};

    /// The default fixtures path mirrors the credentials-file naming per live
    /// grid, and the fake grid — which is its own fixture — names no file.
    #[test]
    fn default_path_per_grid() {
        assert_eq!(
            Fixtures::default_path(Grid::Opensim).map(|path| path.to_string_lossy().into_owned()),
            Some("fixtures.toml".to_owned())
        );
        assert_eq!(
            Fixtures::default_path(Grid::Aditi).map(|path| path.to_string_lossy().into_owned()),
            Some("fixtures.aditi.toml".to_owned())
        );
        assert_eq!(Fixtures::default_path(Grid::FakeSl), None);
    }

    /// With no file to consult, the fake grid loads the empty fixtures rather
    /// than failing.
    #[test]
    fn the_fake_grid_needs_no_fixtures_file() {
        assert!(matches!(Fixtures::load(Grid::FakeSl, None), Ok(_empty)));
    }

    /// An explicit, non-existent fixtures path is a read error, not silently
    /// empty — an operator who names a file means to use it.
    #[test]
    fn explicit_missing_is_error() {
        let path = std::path::Path::new("does-not-exist.fixtures.toml");
        assert!(matches!(
            Fixtures::load(Grid::Opensim, Some(path)),
            Err(super::FixturesError::Read { .. })
        ));
    }

    /// The empty default carries no pre-made group at any index.
    #[test]
    fn empty_default_has_no_group() {
        assert_eq!(Fixtures::default().premade_group(0), None);
    }

    /// Well-formed `premade_groups` parse into typed keys, addressable by index.
    #[test]
    fn parses_premade_groups() -> Result<(), super::FixturesError> {
        let raw = RawFixtures {
            premade_groups: vec![
                "11111111-2222-3333-4444-555555555555".to_owned(),
                "22222222-3333-4444-5555-666666666666".to_owned(),
            ],
            other_avatar: None,
            mesh_asset: None,
            experience: None,
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        let fixtures = Fixtures::from_raw(raw)?;
        assert!(fixtures.premade_group(0).is_some());
        assert!(fixtures.premade_group(1).is_some());
        // Distinct ids parsed in order.
        assert_ne!(fixtures.premade_group(0), fixtures.premade_group(1));
        // No third group configured.
        assert_eq!(fixtures.premade_group(2), None);
        // No other-avatar configured here.
        assert_eq!(fixtures.other_avatar(), None);
        Ok(())
    }

    /// A well-formed `other_avatar` parses into a typed key; an absent one is
    /// `None`.
    #[test]
    fn parses_other_avatar() -> Result<(), super::FixturesError> {
        let raw = RawFixtures {
            premade_groups: Vec::new(),
            other_avatar: Some("33333333-4444-5555-6666-777777777777".to_owned()),
            mesh_asset: None,
            experience: None,
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        let fixtures = Fixtures::from_raw(raw)?;
        assert!(fixtures.other_avatar().is_some());
        Ok(())
    }

    /// A well-formed `mesh_asset` parses into a typed key; an absent one is
    /// `None`.
    #[test]
    fn parses_mesh_asset() -> Result<(), super::FixturesError> {
        let raw = RawFixtures {
            premade_groups: Vec::new(),
            other_avatar: None,
            mesh_asset: Some("44444444-5555-6666-7777-888888888888".to_owned()),
            experience: None,
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        let fixtures = Fixtures::from_raw(raw)?;
        assert!(fixtures.mesh_asset().is_some());
        assert_eq!(Fixtures::default().mesh_asset(), None);
        Ok(())
    }

    /// A malformed `mesh_asset` is a `BadUuid` error, not a silent drop.
    #[test]
    fn rejects_bad_mesh_asset() {
        let raw = RawFixtures {
            premade_groups: Vec::new(),
            other_avatar: None,
            mesh_asset: Some("not-a-uuid".to_owned()),
            experience: None,
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        assert!(matches!(
            Fixtures::from_raw(raw),
            Err(super::FixturesError::BadUuid {
                field: "mesh_asset",
                ..
            })
        ));
    }

    /// A malformed `other_avatar` is a `BadUuid` error, not a silent drop.
    #[test]
    fn rejects_bad_other_avatar() {
        let raw = RawFixtures {
            premade_groups: Vec::new(),
            other_avatar: Some("not-a-uuid".to_owned()),
            mesh_asset: None,
            experience: None,
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        assert!(matches!(
            Fixtures::from_raw(raw),
            Err(super::FixturesError::BadUuid {
                field: "other_avatar",
                ..
            })
        ));
    }

    /// A malformed entry in `premade_groups` is a `BadUuid` error, not a silent
    /// drop.
    #[test]
    fn rejects_bad_premade_group() {
        let raw = RawFixtures {
            premade_groups: vec!["not-a-uuid".to_owned()],
            other_avatar: None,
            mesh_asset: None,
            experience: None,
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        assert!(matches!(
            Fixtures::from_raw(raw),
            Err(super::FixturesError::BadUuid {
                field: "premade_groups",
                ..
            })
        ));
    }

    /// A well-formed `experience` parses into a typed key; an absent one is
    /// `None`.
    #[test]
    fn parses_experience() -> Result<(), super::FixturesError> {
        let raw = RawFixtures {
            premade_groups: Vec::new(),
            other_avatar: None,
            mesh_asset: None,
            experience: Some("55555555-6666-7777-8888-999999999999".to_owned()),
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        let fixtures = Fixtures::from_raw(raw)?;
        assert!(fixtures.experience().is_some());
        assert_eq!(Fixtures::default().experience(), None);
        Ok(())
    }

    /// A malformed `experience` is a `BadUuid` error, not a silent drop.
    #[test]
    fn rejects_bad_experience() {
        let raw = RawFixtures {
            premade_groups: Vec::new(),
            other_avatar: None,
            mesh_asset: None,
            experience: Some("not-a-uuid".to_owned()),
            build_location: None,
            sound_location: None,
            ban_line_regions: Vec::new(),
            postcard_to: None,
            census_group: None,
            land_parcel: None,
            land_group: None,
            lsl_settings: None,
        };
        assert!(matches!(
            Fixtures::from_raw(raw),
            Err(super::FixturesError::BadUuid {
                field: "experience",
                ..
            })
        ));
    }

    /// The build location's coordinates parse out of its `uri:` start string,
    /// and a location without them names no position.
    #[test]
    fn build_position_parses_the_start_uri() -> Result<(), super::FixturesError> {
        let with = |location: &str| {
            Fixtures::from_raw(RawFixtures {
                premade_groups: Vec::new(),
                other_avatar: None,
                mesh_asset: None,
                experience: None,
                build_location: Some(location.to_owned()),
                sound_location: None,
                ban_line_regions: Vec::new(),
                postcard_to: None,
                census_group: None,
                land_parcel: None,
                land_group: None,
                lsl_settings: None,
            })
        };
        let position = with("uri:Mauve&48&64&30")?.build_position();
        assert_eq!(
            position.map(|vector| (vector.x, vector.y, vector.z)),
            Some((48.0, 64.0, 30.0))
        );
        assert_eq!(with("last")?.build_position(), None);
        assert_eq!(with("uri:Mauve&48&64&30")?.build_region(), Some("Mauve"));
        assert_eq!(with("last")?.build_region(), None);
        Ok(())
    }
}
