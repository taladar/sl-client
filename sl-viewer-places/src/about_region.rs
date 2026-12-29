//! The **Region / Estate** ("About Region") floater
//! (`viewer-region-options-debug` / `-general` / `-terrain` / `-estate`): the
//! region-and-estate information surface. It presents the reference viewer's
//! `llfloaterregioninfo` as tabs — **Region**, **Debug**, **Terrain**,
//! **Estate**, **Covenant**, **Access**, **Experiences**, plus a placeholder
//! **Environment** tab (its write path, the `ExtEnvironment` PUT, is its own
//! roadmap item).
//!
//! # The Experiences tab
//!
//! The estate's three experience lists — **Key** (trusted), **Allowed** and
//! **Blocked** — over the `RegionExperiences` capability
//! ([`Command::RequestRegionExperiences`] to read,
//! [`Command::SetRegionExperiences`] to write, both answered by
//! [`SlSessionEvent::RegionExperiences`]). Each list is a bounded table of
//! name / rating rows with a per-row **Profile** and **Remove**, over an
//! **Add** that opens the reusable experience picker
//! ([`crate::intents::OpenExperiencePicker`]) with that list's filter — Key
//! takes anything, Allowed only land-scoped experiences, Blocked only
//! grid-scoped, non-privileged ones, exactly as `LLPanelRegionExperiences`
//! filters its three pickers.
//!
//! The cap takes the **whole** set rather than a delta, so every add and remove
//! posts all three lists and the region's reply replaces them — an edit it
//! refused visibly reverts instead of appearing to have stuck.
//!
//! The reply may name a fourth thing beside the three arrays: the estate's
//! **default experience** (`default`). As in the reference, it is pinned into
//! the Key list whether or not the trusted array names it, its row offers no
//! Remove, and neither the Allowed nor the Blocked picker offers it — the
//! estate's own default is not something to allow or to block. A reply that
//! omits the key leaves the last default standing rather than clearing it,
//! because that is what `content.has("default")` means.
//!
//! One deliberate divergence from the reference remains: it writes the
//! incremental `estateexperiencedelta` estate message *as well*, behind a "this
//! estate / all estates" confirmation, and neither the message nor the
//! all-estates scope is in our protocol surface.
//!
//! # One window per region
//!
//! The floater opens on the region the agent is standing in, and that region is
//! its **subject** from then on: the window is keyed by the region's id, so
//! crossing into a new region and opening Region / Estate again gives a second
//! window rather than repointing the first. Everything a window knows lives on
//! its root entity as components, and closing it ends that instance.
//!
//! The reference keeps `LLFloaterRegionInfo` a singleton, because it only ever
//! describes where you are. Keying it is a deliberate divergence, recorded in
//! `viewer-keyed-floater-audit`: comparing two regions' settings, or reading a
//! covenant after stepping across the border, is a real thing to want.
//!
//! **A window for a region the agent has left is frozen and read-only.** Every
//! reply this floater reads — `RegionInfo`, the estate `getinfo`, the covenant,
//! the access lists — is about the *current* region and names no region of its
//! own, and every write goes out on the current circuit. So a window whose
//! region is no longer current keeps the last snapshot it had, takes no further
//! replies, and hides its write controls: showing one region's settings while a
//! save would land on another is the one outcome worth ruling out. Walking back
//! into the region wakes it again.
//!
//! # Build once, update in place (no despawn)
//!
//! Every tab's structure is spawned **once**, when the window opens, and never
//! torn down while it lives.
//! Replies update values *in place*: value labels via `set_value_node`,
//! checkbox ticks by moving the `Checked` the skin selects on, the maturity
//! combo by writing its
//! [`ComboSelection`](crate::ui_combo), edit fields by seeding
//! `EditableText::editor_mut().set_text` (through the crate's `edit_fields`,
//! which keeps an unapplied edit out of that write), and the four estate
//! access lists (managers, allowed residents, allowed groups, banned residents)
//! through the **table widget** ([`crate::ui_table`]) — a bounded, scrolling
//! viewport that pools and binds its rows, never despawning them. Churn is the
//! root cause of the Bevy despawn panics that plagued the profile floaters
//! (`never-hide-errors`), so this floater — like About Land — refuses it.
//!
//! # Editing and disabled controls
//!
//! The editable region settings mutate a single [`RegionInfoUpdate`] draft,
//! seeded from the live region when the window opens and **merged** with every
//! record that arrives after — an unapplied edit is the manager's and is kept,
//! everything else is the grid's to state (`refresh_on_region`); the **Apply**
//! button commits it with [`Command::SetRegionInfo`]. The estate access **Add** /
//! **Remove** buttons mutate a list with [`Command::UpdateEstateAccess`], and the
//! Debug tab's restart controls send [`Command::RestartRegion`]. When the agent
//! is not an estate manager every editable control carries
//! [`bevy::ui::InteractionDisabled`] — the widgets grey out and refuse input —
//! and the write buttons hide. Controls with no protocol write path (the Debug
//! `setregiondebug` toggles, the terrain `setregionterrain` fields) are shown as
//! **permanently disabled** controls reflecting the grid's value, not as prose.
//!
//! # The Terrain tab's owner actions
//!
//! **Download RAW terrain…**, **Upload RAW terrain…** and **Bake Terrain** are
//! the region **owner's** (or a god's), not an estate manager's — the
//! reference's `owner_or_god` — so they carry their own gate
//! (`OwnerOnlyButton`, `AboutRegionState::owner_or_god`) beside the managers'
//! one. They, and the terrain **Apply**, wait on a file chooser or a
//! confirmation, so this floater only asks and
//! [`crate::region_terrain_actions`] carries each one to the wire.
//!
//! The tab's **PBR-material variant** — the "PBR Metallic Roughness" switch,
//! the material swatches, the `ModifyRegion` transforms, and the texture and
//! material checks Apply makes before anything is sent — is the
//! `terrain_pbr` child module.
//!
//! # The covenant and the region message
//!
//! The Covenant tab reads the covenant over the estate's own UDP transfer
//! ([`Command::FetchEstateCovenantAsset`]), as the reference's
//! `getEstateAsset` does — Second Life's `ViewerAsset` refuses every notecard.
//! An estate manager sets it by dropping a notecard on the tab (an
//! [`ItemDropTarget`]) and clears it with **Reset**; the Region tab's **Send
//! Message To Region…** asks for the text in a prompt. All three ask first,
//! and the `estate_prompts` child module carries each to the wire.
//!
//! # The windows this one opens
//!
//! The Region tab's **Manage Telehub…** opens [`crate::telehub`], the estate
//! owner's view of the region's telehub and its spawn points. It is an
//! estate-manager write button like the two Teleport Home ones beside it, and
//! it is the only way into that window — as in the reference, where it lives on
//! `panel_region_general.xml`. Unlike the reference, opening it does **not**
//! hide this floater: that made sense for a singleton over the build tools, and
//! hiding one of several keyed windows the person opened would not.
//!
//! Reference (Firestorm, read-only): `llfloaterregioninfo.cpp`,
//! `panel_region_*.xml`; the `EstateOwnerMessage` `setregioninfo` /
//! `estateaccessdelta` / `restart` methods.

use std::collections::{BTreeMap, BTreeSet};

use sl_viewer_ui_core::semantic::{Role, Semantic};
use sl_viewer_ui_core::skin::{TEXT_CLASS, text_role};

use crate::skin_palette::SkinPalette;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::ValueChange;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AgentKey, CAP_DISPATCH_REGION_INFO, CAP_REGION_EXPERIENCES, Command, EstateAccessDelta,
    EstateAccessKind, EstateAccessLists, EstateBan, EstateCovenant, EstateInfo, EstateInfoUpdate,
    ExperienceInfo, ExperienceKey, GroupKey, InventoryType, LandArea, LandStatReportType, Maturity,
    OwnerKey, ProductType, RegionDebugUpdate, RegionFlags, RegionIdentity, RegionInfoUpdate,
    RegionName, RegionTerrainUpdate, SlCapabilities, SlCommand, SlCurrentRegion, SlEvent,
    SlGrantedCapabilities, SlIdentity, SlRegionIdentity, SlRegionLimits, SlSessionEvent,
    TextureKey, Uuid,
};
use sl_viewer_notices::experience_profile::{OpenExperienceProfile, maturity_key};
use sl_viewer_social::AgentGodLevel;

mod estate_prompts;
mod terrain_pbr;

use terrain_pbr::{
    ModifyRegionSupport, PbrHandles, TerrainChecks, TerrainPbr, apply_material_picks,
    build_caption_row, build_material_swatch, build_terrain_sub_tabs, build_transforms,
    ingest_modify_region_capability, ingest_terrain_overrides, read_transform_fields,
    request_terrain_overrides, resolve_terrain_kind, sync_terrain_pbr_controls,
};

use crate::region_terrain_actions::{
    RegionTerrainActionsPlugin, RegionTerrainRequest, TerrainRequest,
};

use crate::notifications::ShowNotification;

use crate::edit_fields::{
    FieldSeed, seed_field_deferred, seed_one_field, set_combo, set_combo_deferred,
};
use crate::floater::{
    Floater, FloaterCaps, FloaterHost, FloaterKey, FloaterSpec, FloaterSystems, KeyedFloaterOpen,
    KeyedFloaters, host_floater,
};
use crate::i18n::{Translated, Translator};
use estate_prompts::{EstatePrompts, RegionPrompt, RegionPromptRequest};

use crate::intents::TexturePicked;
use crate::intents::{AvatarPicked, OpenAvatarPicker};
use crate::intents::{ExperiencePicked, ExperiencePickerFilter, OpenExperiencePicker};
use crate::intents::{GroupPicked, OpenGroupPicker};
use crate::intents::{ItemDropTarget, ItemDropped};
use crate::inventory_properties::format_unix_date;
use crate::land_environment::{
    AllowEnvironmentOverrideRequested, LandEnvironmentPlugin, LandEnvironmentSubject,
    LandPanelKind, show_sample_land_environment, spawn_land_environment_panel,
};
use crate::name_revisions::{NameRevisions, ViewBuilt};
use crate::social::GroupsModel;
use crate::telehub::{OpenTelehub, TelehubPlugin};
use crate::top_objects::{OpenTopObjects, TopObjectsPlugin};
use crate::ui::{column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use crate::ui_font::UiFont;
use crate::ui_name_link::{NameLink, NameLinkSpec, NameTarget, set_name_link, spawn_name_link};
use crate::ui_spawn::{self, ButtonSpec, LabeledRowSpec, UiLabel, spawn_button};
use crate::ui_spinner::{SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabContainerHandle, TabPlacement, TabSpec, fill_tab_container,
    spawn_tab_container,
};
use crate::ui_table::{
    TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableSelectionMode, TableSpec,
    set_table_cell, spawn_table, spawn_table_row,
};
use crate::ui_text::set_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::ui_texture_picker::{TextureSwatchValue, spawn_texture_swatch};
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::AvatarState;

/// The floater's body font size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// A read value's text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dim label / secondary text colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// An action button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);

/// An action button's border.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// The bounded height of each estate access list, in logical pixels — the widget
/// scrolls beyond it rather than growing the tab.
const LIST_HEIGHT: f32 = 130.0;

/// One list row's height, in logical pixels.
const ROW_HEIGHT: f32 = 22.0;

/// The avatar-picker **field** name for adding an estate manager — which of
/// this window's pickers it is (see `OpenAvatarPicker::field`).
const PICK_MANAGER: &str = "about-region-manager";

/// The avatar-picker field name for adding an allowed resident.
const PICK_ALLOWED: &str = "about-region-allowed";

/// The avatar-picker field name for adding a banned resident.
const PICK_BANNED: &str = "about-region-banned";

/// The **group**-picker field name for adding an allowed group (see
/// `OpenGroupPicker::field`).
const PICK_ALLOWED_GROUP: &str = "about-region-allowed-group";

/// The avatar-picker field name for teleporting one resident home.
const PICK_TELEPORT: &str = "about-region-teleport";

/// The avatar-picker field name for kicking a resident from the estate.
const PICK_KICK: &str = "about-region-kick";

/// The experience-picker field name for the estate's Key (trusted) list.
const PICK_EXPERIENCE_TRUSTED: &str = "about-region-experience-trusted";

/// The experience-picker field name for the estate's Allowed list.
const PICK_EXPERIENCE_ALLOWED: &str = "about-region-experience-allowed";

/// The experience-picker field name for the estate's Blocked list.
const PICK_EXPERIENCE_BLOCKED: &str = "about-region-experience-blocked";

/// The most experiences an estate list may hold — the reference's
/// `ESTATE_MAX_EXPERIENCE_IDS` (`indra/llmessage/llregionflags.h`). A full list
/// refuses an Add rather than posting a set the region would truncate.
const MAX_ESTATE_EXPERIENCES: usize = 8;

/// The bounded height of each estate experience list, in logical pixels. Lower
/// than [`LIST_HEIGHT`] because a list bounded to eight rows has a known
/// ceiling, and where the tab's grid wraps it stacks the three over their
/// captions.
const EXPERIENCE_LIST_HEIGHT: f32 = 96.0;

/// The Key (trusted) experiences table.
const TRUSTED_EXPERIENCES_TABLE: TableSpec = experience_table("about-region-experiences-trusted");

/// The allowed experiences table.
const ALLOWED_EXPERIENCES_TABLE: TableSpec = experience_table("about-region-experiences-allowed");

/// The blocked experiences table.
const BLOCKED_EXPERIENCES_TABLE: TableSpec = experience_table("about-region-experiences-blocked");

/// The estate-manager list table (name + per-row remove).
const MANAGERS_TABLE: TableSpec = access_table("about-region-managers");

/// The allowed-residents list table.
const ALLOWED_TABLE: TableSpec = access_table("about-region-allowed");

/// The allowed-groups list table.
const ALLOWED_GROUPS_TABLE: TableSpec = access_table("about-region-allowed-groups");

/// The banned-residents list table: the name, the three ban details only the
/// `EstateAccess` capability carries (the reference's `last_login_date`,
/// `ban_date` and `bannedby` columns), and the Remove button.
const BANNED_TABLE: TableSpec = TableSpec {
    columns: &[
        TableColumn {
            header_key: "about-region-access-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "about-region-ban-last-login",
            token: "last_login_date",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 120.0 },
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "about-region-ban-date",
            token: "ban_date",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 120.0 },
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "about-region-banned-by",
            token: "bannedby",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "about-region-access-remove",
            token: "remove",
            kind: TableColumnKind::Custom,
            width: TableColumnWidth::Fixed { default: 70.0 },
            align: TableAlign::End,
            sortable: false,
        },
    ],
    ..access_table("about-region-banned")
};

/// The column the Remove button sits in, per list: the last.
const fn remove_column(list: AccessList) -> usize {
    match list {
        AccessList::Banned => 4,
        AccessList::Managers | AccessList::Allowed | AccessList::AllowedGroups => 1,
    }
}

/// The shared two-column layout (name, remove) of an estate access list table,
/// parameterised by element.
const fn access_table(element: &'static str) -> TableSpec {
    TableSpec {
        element,
        selection: TableSelectionMode::None,
        columns: &[
            TableColumn {
                header_key: "about-region-access-name",
                token: "name",
                kind: TableColumnKind::Text,
                width: TableColumnWidth::Flex(1.0),
                align: TableAlign::Start,
                sortable: false,
            },
            TableColumn {
                header_key: "about-region-access-remove",
                token: "remove",
                kind: TableColumnKind::Custom,
                width: TableColumnWidth::Fixed { default: 70.0 },
                align: TableAlign::End,
                sortable: false,
            },
        ],
        default_sort: &[],
        builtin_sort: false,
        row_height: ROW_HEIGHT,
        font_size: FONT_SIZE,
        header_color: DIM_LABEL_COLOR,
        cell_color: LABEL_COLOR,
        column_gap: 6.0,
        row_padding: 4.0,
        sort_setting: None,
        widths_setting: None,
    }
}

/// The shared three-column layout (name, rating, actions) of an estate
/// experience list table, parameterised by element.
///
/// The actions column is one cell holding the row's **Profile** and **Remove**
/// buttons — the reference's `panel_experience_list_editor` puts both beside
/// the list and drives them off the selection; a pooled row is a *view* of an
/// item, so putting them in the row is what keeps them addressing the right
/// experience without a rebind on every scroll.
const fn experience_table(element: &'static str) -> TableSpec {
    TableSpec {
        element,
        selection: TableSelectionMode::None,
        columns: &[
            TableColumn {
                header_key: "experiences-col-name",
                token: "name",
                kind: TableColumnKind::Text,
                width: TableColumnWidth::Flex(1.0),
                align: TableAlign::Start,
                sortable: false,
            },
            TableColumn {
                header_key: "experiences-col-rating",
                token: "rating",
                kind: TableColumnKind::Text,
                width: TableColumnWidth::Fixed { default: 76.0 },
                align: TableAlign::Start,
                sortable: false,
            },
            TableColumn {
                header_key: "about-region-access-remove",
                token: "actions",
                kind: TableColumnKind::Custom,
                width: TableColumnWidth::Fixed { default: 138.0 },
                align: TableAlign::End,
                sortable: false,
            },
        ],
        default_sort: &[],
        builtin_sort: false,
        row_height: ROW_HEIGHT,
        font_size: FONT_SIZE,
        header_color: DIM_LABEL_COLOR,
        cell_color: LABEL_COLOR,
        column_gap: 6.0,
        row_padding: 4.0,
        sort_setting: None,
        widths_setting: None,
    }
}

/// The maturity combo's option keys, indexed to match [`maturity_from_index`].
const MATURITY_KEYS: &[&str] = &[
    "about-region-rating-pg",
    "about-region-rating-mature",
    "about-region-rating-adult",
];

// ---------------------------------------------------------------------------
// Open request.
// ---------------------------------------------------------------------------

/// A request to open the Region / Estate floater on the agent's current region.
#[derive(Message, Debug, Clone, Copy, Default)]
pub struct OpenAboutRegion;

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// One window's data model — **one per region** (see the module header), on the
/// window's root entity.
#[derive(Component, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a distinct floater flag (requested / seeded / manage rights)"
)]
struct AboutRegionState {
    /// The region this window is about — its subject, fixed at open.
    region: Uuid,
    /// The region record this window last saw, kept as a **snapshot**: a window
    /// whose region the agent has left goes on showing what it had rather than
    /// the region the agent walked into.
    identity: Option<RegionIdentity>,
    /// Whether [`region`](Self::region) is still the region the agent is in.
    /// A window that is not takes no replies and offers no writes — see the
    /// module header.
    is_current: bool,
    /// Whether the agent may manage the estate (owner or manager) **and** this
    /// window is current; gates editing.
    can_manage: bool,
    /// Whether the agent **owns** the region or is a god, **and** this window is
    /// current; gates the terrain actions the reference keeps from estate
    /// managers (Download / Upload RAW and Bake Terrain, `owner_or_god` in
    /// `LLPanelRegionTerrainInfo::refreshFromRegion`).
    owner_or_god: bool,
    /// The editable region-settings draft, seeded from the live region.
    draft: RegionInfoUpdate,
    /// The editable region-debug draft (disable scripts / collisions / physics).
    debug_draft: RegionDebugUpdate,
    /// The editable region-terrain draft (water / limits / textures / elevation).
    terrain_draft: RegionTerrainUpdate,
    /// The Terrain tab's PBR-material variant: which set of assets the detail
    /// slots hold, the material set, and the materials' transforms.
    terrain_pbr: TerrainPbr,
    /// The editable estate-flags draft (access / limit / voice / teleport bits).
    estate_draft: RegionFlags,
    /// The three records the drafts were last seeded or merged from — the
    /// **base** of their three-way merge, and `None` until the first region
    /// record arrives (which is also what "the drafts are not seeded yet"
    /// means).
    ///
    /// A draft field that still equals its base is one this manager has not
    /// edited, so an arriving record owns it; a field that has moved away is a
    /// pending edit and is kept. See [`RegionInfoUpdate::merge_unedited`].
    seeded: Option<RegionBases>,
    /// What the region and terrain text fields were last written with, or `None`
    /// before the first write.
    ///
    /// The text fields are not mirrored into the drafts until **Apply** reads
    /// them, so the merge cannot see typing in flight and this is what does —
    /// the same shape About Land uses. See [`FieldSeed`].
    shown_fields: Option<RegionFieldText>,
    /// Whether the estate-flags draft has been seeded from the estate reply.
    estate_seeded: bool,
    /// The estate configuration (name / owner / abuse email), from `getinfo`.
    estate: Option<EstateInfo>,
    /// The estate covenant summary, from `EstateCovenantReply`.
    covenant: Option<EstateCovenant>,
    /// The decoded covenant notecard text, once fetched.
    covenant_text: Option<String>,
    /// The covenant notecard asset id awaiting fetch.
    covenant_pending: Option<Uuid>,
    /// Whether the grid refused the covenant notecard's read, so the tab says
    /// so rather than "loading" for good.
    covenant_unavailable: bool,
    /// The estate managers.
    managers: Vec<Uuid>,
    /// The allowed residents.
    allowed: Vec<Uuid>,
    /// The allowed groups.
    allowed_groups: Vec<Uuid>,
    /// The banned residents.
    banned: Vec<Uuid>,
    /// Who banned each banned resident and when, by the resident — what only
    /// the `EstateAccess` capability tells.
    ban_details: BTreeMap<Uuid, EstateBan>,
    /// Whether the region answered the `EstateAccess` read with lists, which
    /// makes it this window's source for them: a `setaccess` reply is then
    /// only the cue to read them again, as the reference treats it.
    access_over_capability: bool,
    /// A monotonically-increasing revision bumped when [`Self::managers`] changes.
    managers_revision: u64,
    /// A revision bumped when [`Self::allowed`] changes.
    allowed_revision: u64,
    /// A revision bumped when [`Self::allowed_groups`] changes.
    allowed_groups_revision: u64,
    /// A revision bumped when [`Self::banned`] changes.
    banned_revision: u64,
    /// The estate's three experience lists, in [`ExperienceList::index`] order.
    experiences: [Vec<ExperienceKey>; 3],
    /// One revision per experience list, bumped when that list changes.
    experience_revisions: [u64; 3],
    /// Resolved experience metadata, folded in as `GetExperienceInfo` replies
    /// arrive — the names and ratings the rows show.
    experience_infos: BTreeMap<ExperienceKey, ExperienceInfo>,
    /// The ids a metadata fetch has already gone out for, so a list naming an
    /// id the grid will not resolve is not re-asked every frame.
    experience_infos_asked: BTreeSet<ExperienceKey>,
    /// Whether the `RegionExperiences` GET has gone out for this window's
    /// region since it last became current.
    experiences_requested: bool,
    /// The estate's default experience, from the reply's `default` key.
    ///
    /// Kept once read and never cleared by a reply that omits the key — the
    /// reference's `mDefaultExperience` is assigned only under
    /// `content.has("default")`. It is shown in the **Key** list whether or not
    /// the trusted array names it, cannot be removed there, and is offered by
    /// neither the Allowed nor the Blocked picker.
    default_experience: Option<ExperienceKey>,
}

/// The three records the region drafts are merged against, read from the live
/// region together — [`seed_draft`], [`seed_debug_draft`] and
/// [`seed_terrain_draft`] all answer the same `RegionHandshake` plus `RegionInfo`
/// pair, so they arrive and advance as one.
#[derive(Debug, Clone, PartialEq)]
struct RegionBases {
    /// The Region tab's nine fields.
    info: RegionInfoUpdate,
    /// The Debug tab's three toggles.
    debug: RegionDebugUpdate,
    /// The Terrain tab's nine fields.
    terrain: RegionTerrainUpdate,
}

impl RegionBases {
    /// Read all three from the live region identity and limits.
    fn read(identity: &SlRegionIdentity, limits: Option<&SlRegionLimits>) -> Self {
        Self {
            info: seed_draft(identity, limits),
            debug: seed_debug_draft(identity, limits),
            terrain: seed_terrain_draft(identity, limits),
        }
    }
}

/// The Region / Estate form's thirteen editable text values, rendered.
///
/// Both what a seeding pass is about to write and what the previous pass wrote,
/// so the two can be compared field by field — see
/// [`AboutRegionState::shown_fields`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RegionFieldText {
    /// The maximum concurrent agents.
    agent_limit: String,
    /// The object-bonus multiplier.
    object_bonus: String,
    /// The water height, in metres.
    water_height: String,
    /// The terrain raise limit, in metres.
    raise_limit: String,
    /// The terrain lower limit, in metres.
    lower_limit: String,
    /// The four per-corner blend-start heights, in slot order.
    start_heights: [String; 4],
    /// The four per-corner blend ranges, in slot order.
    height_ranges: [String; 4],
}

impl RegionFieldText {
    /// Render the region and terrain drafts' editable text values.
    fn from_drafts(info: &RegionInfoUpdate, terrain: &RegionTerrainUpdate) -> Self {
        Self {
            agent_limit: info.agent_limit.to_string(),
            object_bonus: format!("{:.2}", info.object_bonus),
            water_height: format!("{:.2}", terrain.water_height),
            raise_limit: format!("{:.2}", terrain.terrain_raise_limit),
            lower_limit: format!("{:.2}", terrain.terrain_lower_limit),
            start_heights: terrain.start_heights.map(|start| format!("{start:.2}")),
            height_ranges: terrain.height_ranges.map(|range| format!("{range:.2}")),
        }
    }
}

impl AboutRegionState {
    /// Fold a freshly read region record into the three drafts, keeping this
    /// manager's pending edits and taking the grid's word for everything else,
    /// and report whether any draft field moved.
    ///
    /// The first record has no base to merge against, so it simply seeds — and
    /// that is also what a fresh open resets to, by clearing
    /// [`seeded`](Self::seeded).
    ///
    /// Every region record comes through here, not only the `RegionInfo` a
    /// simulator pushes to the whole region when another estate manager saves.
    /// Three things arrive on this path and the merge is the right answer to all
    /// of them: a foreign push (carry their change), the read-back this floater
    /// asks for after its own **Apply** (agrees with the drafts, so nothing
    /// moves), and an ordinary refresh. Telling them apart is not possible — the
    /// pushed `RegionInfo` and the requested one are the same message.
    fn merge_region(&mut self, fresh: RegionBases) -> bool {
        let moved = match self.seeded.as_ref() {
            Some(base) => {
                let info = self.draft.merge_unedited(&base.info, &fresh.info);
                let debug = self.debug_draft.merge_unedited(&base.debug, &fresh.debug);
                let terrain = self
                    .terrain_draft
                    .merge_unedited(&base.terrain, &fresh.terrain);
                info || debug || terrain
            }
            None => {
                self.draft = fresh.info.clone();
                self.debug_draft = fresh.debug;
                self.terrain_draft = fresh.terrain.clone();
                true
            }
        };
        self.seeded = Some(fresh);
        moved
    }

    /// Clear the estate access lists (on a fresh `getinfo`), bumping revisions so
    /// the views rebind to the empty lists before the reply chunks arrive.
    fn clear_access(&mut self) {
        self.managers.clear();
        self.allowed.clear();
        self.allowed_groups.clear();
        self.banned.clear();
        self.ban_details.clear();
        self.managers_revision = self.managers_revision.wrapping_add(1);
        self.allowed_revision = self.allowed_revision.wrapping_add(1);
        self.allowed_groups_revision = self.allowed_groups_revision.wrapping_add(1);
        self.banned_revision = self.banned_revision.wrapping_add(1);
    }

    /// One estate experience list's ids.
    fn experiences(&self, list: ExperienceList) -> &[ExperienceKey] {
        self.experiences
            .get(list.index())
            .map_or(&[], Vec::as_slice)
    }

    /// Replace the three experience lists from a `RegionExperiences` reply,
    /// bumping every revision so all three views rebind.
    ///
    /// The estate's [`default_experience`](Self::default_experience) is
    /// appended to the **Key** list if the reply's trusted array did not
    /// already name it, which is what the reference does before handing the
    /// list to its panel (`processResponse`: `trusted.append(mDefaultExperience)`).
    /// It appends into a `std::set`, so the append is a no-op for a default the
    /// array already carried — and it *does* already carry it after any write,
    /// because the panel posts the list it is showing.
    fn set_experiences(
        &mut self,
        allowed: Vec<ExperienceKey>,
        blocked: Vec<ExperienceKey>,
        mut trusted: Vec<ExperienceKey>,
    ) {
        if let Some(default) = self.default_experience
            && !trusted.contains(&default)
        {
            trusted.push(default);
        }
        self.experiences = [trusted, allowed, blocked];
        for revision in &mut self.experience_revisions {
            *revision = revision.wrapping_add(1);
        }
    }

    /// Whether `id` is a row this window refuses to take off `list`: the
    /// estate's default experience, in the **Key** list the reference pins it
    /// into (`LLPanelExperienceListEditor::setStickyFunction`, set on the
    /// trusted panel alone).
    fn experience_is_sticky(&self, list: ExperienceList, id: ExperienceKey) -> bool {
        list == ExperienceList::Trusted && self.default_experience == Some(id)
    }

    /// Add an experience to one list, answering whether it was added — a
    /// duplicate, or a list already at [`MAX_ESTATE_EXPERIENCES`], is refused.
    fn add_experience(&mut self, list: ExperienceList, id: ExperienceKey) -> bool {
        let index = list.index();
        let Some(ids) = self.experiences.get_mut(index) else {
            return false;
        };
        if ids.contains(&id) || ids.len() >= MAX_ESTATE_EXPERIENCES {
            return false;
        }
        ids.push(id);
        if let Some(revision) = self.experience_revisions.get_mut(index) {
            *revision = revision.wrapping_add(1);
        }
        true
    }

    /// Drop an experience from one list, answering whether it was there.
    ///
    /// A [sticky](Self::experience_is_sticky) row is refused: the estate's
    /// default experience is not something the estate can stop trusting, and
    /// the region would put it straight back.
    fn remove_experience(&mut self, list: ExperienceList, id: ExperienceKey) -> bool {
        if self.experience_is_sticky(list, id) {
            return false;
        }
        let index = list.index();
        let Some(ids) = self.experiences.get_mut(index) else {
            return false;
        };
        let Some(position) = ids.iter().position(|entry| *entry == id) else {
            return false;
        };
        let _removed = ids.remove(position);
        if let Some(revision) = self.experience_revisions.get_mut(index) {
            *revision = revision.wrapping_add(1);
        }
        true
    }

    /// The three lists as the `RegionExperiences` POST names them — the write
    /// is a whole-set replace, so every edit posts all three.
    fn experiences_update(&self) -> (Vec<ExperienceKey>, Vec<ExperienceKey>, Vec<ExperienceKey>) {
        (
            self.experiences(ExperienceList::Allowed).to_vec(),
            self.experiences(ExperienceList::Blocked).to_vec(),
            self.experiences(ExperienceList::Trusted).to_vec(),
        )
    }

    /// Replace the four lists with the `EstateAccess` capability's answer,
    /// bumping every revision so the views rebind. The capability's answer is
    /// the whole of each list, so it replaces rather than merges.
    fn set_access_lists(&mut self, lists: &EstateAccessLists) {
        self.managers = lists.managers.iter().map(|agent| agent.uuid()).collect();
        self.allowed = lists
            .allowed_agents
            .iter()
            .map(|agent| agent.uuid())
            .collect();
        self.allowed_groups = lists
            .allowed_groups
            .iter()
            .map(|group| group.uuid())
            .collect();
        self.banned = lists
            .banned_agents
            .iter()
            .map(|ban| ban.agent.uuid())
            .collect();
        self.ban_details = lists
            .banned_agents
            .iter()
            .map(|ban| (ban.agent.uuid(), ban.clone()))
            .collect();
        self.managers_revision = self.managers_revision.wrapping_add(1);
        self.allowed_revision = self.allowed_revision.wrapping_add(1);
        self.allowed_groups_revision = self.allowed_groups_revision.wrapping_add(1);
        self.banned_revision = self.banned_revision.wrapping_add(1);
    }

    /// The list for an access-list kind, with its revision counter.
    const fn list_mut(&mut self, list: AccessList) -> (&mut Vec<Uuid>, &mut u64) {
        match list {
            AccessList::Managers => (&mut self.managers, &mut self.managers_revision),
            AccessList::Allowed => (&mut self.allowed, &mut self.allowed_revision),
            AccessList::AllowedGroups => {
                (&mut self.allowed_groups, &mut self.allowed_groups_revision)
            }
            AccessList::Banned => (&mut self.banned, &mut self.banned_revision),
        }
    }
}

/// One window's per-tab dirty flags: a value refresh runs only when its data
/// changed.
#[derive(Component, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one independent dirty flag per tab / refresh pass"
)]
struct AboutRegionDirty {
    /// The Region tab's values need refreshing.
    region_values: bool,
    /// The Debug tab's values need refreshing.
    debug_values: bool,
    /// The Terrain tab's values need refreshing.
    terrain_values: bool,
    /// The Terrain tab's PBR variant — which swatches show, the checkbox, the
    /// material swatches — needs refreshing.
    terrain_pbr: bool,
    /// The Estate tab's values need refreshing.
    estate_values: bool,
    /// The Covenant tab's values need refreshing.
    covenant_values: bool,
    /// The checkbox glyphs / control-enable states need refreshing.
    controls: bool,
    /// How much of the edit fields' text (and the maturity combo / swatches) the
    /// next seeding pass may rewrite from the drafts.
    seed_fields: FieldSeed,
}

impl AboutRegionDirty {
    /// Mark every panel dirty, seeding the text fields as `seed` says.
    ///
    /// [`FieldSeed::All`] belongs to a fresh open, where the widgets' text has
    /// nothing to do with the subject about to be read; [`FieldSeed::Unedited`]
    /// to a record arriving under a form somebody may be typing in.
    const fn mark_all(&mut self, seed: FieldSeed) {
        self.region_values = true;
        self.debug_values = true;
        self.terrain_values = true;
        self.terrain_pbr = true;
        self.estate_values = true;
        self.covenant_values = true;
        self.controls = true;
        self.seed_fields = seed;
    }
}

/// One resolved access-list row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AccessRowData {
    /// The resolved display name (or `(id)` fallback).
    name: String,
    /// The agent / group id (for the Remove command).
    id: Uuid,
    /// A ban's details, for the banned-residents list.
    ban: Option<BanRow>,
}

/// A ban's three detail cells, as the banned-residents list shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BanRow {
    /// When the banned resident last logged in, or "n/a".
    last_login: String,
    /// When the ban was set, or "n/a".
    ban_date: String,
    /// Who set it, or "n/a".
    banned_by: String,
}

/// The estate-managers list view model.
#[derive(Component, Debug, Default)]
struct ManagersView {
    /// The resolved rows.
    rows: Vec<AccessRowData>,
}

/// The allowed-residents list view model.
#[derive(Component, Debug, Default)]
struct AllowedView {
    /// The resolved rows.
    rows: Vec<AccessRowData>,
}

/// The allowed-groups list view model.
#[derive(Component, Debug, Default)]
struct AllowedGroupsView {
    /// The resolved rows.
    rows: Vec<AccessRowData>,
}

/// The banned-residents list view model.
#[derive(Component, Debug, Default)]
struct BannedView {
    /// The resolved rows.
    rows: Vec<AccessRowData>,
}

/// What each of one window's four access-list views was last built from.
///
/// Beside the views, not inside them — see [`ViewBuilt`].
#[derive(Component, Debug, Default)]
struct AboutRegionBuilt {
    /// The estate-managers list.
    managers: ViewBuilt,
    /// The allowed residents.
    allowed: ViewBuilt,
    /// The allowed groups.
    allowed_groups: ViewBuilt,
    /// The banned residents.
    banned: ViewBuilt,
}

/// One resolved estate-experience row.
#[derive(Debug, Clone)]
struct ExperienceRowData {
    /// The resolved experience name (or a short-id fallback).
    name: String,
    /// The content rating's label, or empty while the metadata is unknown.
    rating: String,
    /// The experience the row stands for (for Remove / Profile).
    id: ExperienceKey,
    /// Whether this row refuses Remove — the estate's default experience in the
    /// Key list ([`AboutRegionState::experience_is_sticky`]).
    sticky: bool,
}

/// The three estate experience lists' view models — one component, because the
/// three are rebuilt by one pass from one metadata cache.
#[derive(Component, Debug, Default)]
struct ExperiencesView {
    /// The resolved rows, in [`ExperienceList::index`] order.
    rows: [Vec<ExperienceRowData>; 3],
    /// The revision each list's rows were built from.
    built: [u64; 3],
}

impl ExperiencesView {
    /// One list's rendered rows.
    fn rows(&self, list: ExperienceList) -> &[ExperienceRowData] {
        self.rows.get(list.index()).map_or(&[], Vec::as_slice)
    }
}

// ---------------------------------------------------------------------------
// Handles.
// ---------------------------------------------------------------------------

/// The Region tab's live value / field handles.
#[derive(Debug, Default)]
struct RegionHandles {
    /// The region-name value node.
    name: Option<Entity>,
    /// The region-type (product) value node.
    region_type: Option<Entity>,
    /// The region-owner name value node.
    owner: Option<Entity>,
    /// The grid-position value node.
    grid_position: Option<Entity>,
    /// The maturity combo.
    maturity_combo: Option<Entity>,
    /// The agent-limit edit field.
    agent_limit_field: Option<Entity>,
    /// The object-bonus edit field.
    object_bonus_field: Option<Entity>,
}

/// The Debug tab's handles.
#[derive(Debug, Default)]
struct DebugHandles {
    /// The region-name value node.
    name: Option<Entity>,
    /// The restart-delay (seconds) edit field.
    restart_field: Option<Entity>,
}

/// The Terrain tab's editable field / swatch handles.
#[derive(Debug, Default)]
struct TerrainHandles {
    /// The region-name value node.
    name: Option<Entity>,
    /// The water-height edit field.
    water_field: Option<Entity>,
    /// The terrain-raise-limit edit field.
    raise_field: Option<Entity>,
    /// The terrain-lower-limit edit field.
    lower_field: Option<Entity>,
    /// The four detail-texture swatch value nodes (lowest to highest ground).
    textures: [Option<Entity>; 4],
    /// The four per-corner blend-start edit fields (slot order 00, 01, 10, 11).
    start_fields: [Option<Entity>; 4],
    /// The four per-corner blend-range edit fields (slot order 00, 01, 10, 11).
    range_fields: [Option<Entity>; 4],
    /// The PBR variant's checkbox, captions, material swatches and transforms.
    pbr: PbrHandles,
}

/// The Estate tab's handles.
#[derive(Debug, Default)]
struct EstateHandles {
    /// The estate-name value node.
    name: Option<Entity>,
    /// The estate-owner name value node.
    owner: Option<Entity>,
    /// The abuse-email value node.
    abuse_email: Option<Entity>,
    /// The estate-message compose field.
    message_field: Option<Entity>,
}

/// The Covenant tab's handles.
#[derive(Debug, Default)]
struct CovenantHandles {
    /// The estate-name value node.
    estate: Option<Entity>,
    /// The estate-owner name value node.
    estate_owner: Option<Entity>,
    /// The covenant-body value node.
    text: Option<Entity>,
    /// The last-modified timestamp value node.
    timestamp: Option<Entity>,
    /// The region-name value node.
    region: Option<Entity>,
    /// The region-type value node.
    region_type: Option<Entity>,
    /// The region-rating value node.
    region_rating: Option<Entity>,
    /// The resale-clause value node.
    resale: Option<Entity>,
    /// The subdivide-clause value node.
    subdivide: Option<Entity>,
    /// The tab's panel, which takes a dropped notecard as the new covenant
    /// ([`ItemDropTarget`]).
    drop_area: Option<Entity>,
}

/// The Access tab's table handles (one viewport + root per list).
#[derive(Debug, Default)]
struct AccessHandles {
    /// The estate-managers viewport (carries [`VirtualList`]).
    managers_viewport: Option<Entity>,
    /// The estate-managers table root.
    managers_table: Option<Entity>,
    /// The allowed-residents viewport.
    allowed_viewport: Option<Entity>,
    /// The allowed-residents table root.
    allowed_table: Option<Entity>,
    /// The allowed-groups viewport.
    allowed_groups_viewport: Option<Entity>,
    /// The allowed-groups table root.
    allowed_groups_table: Option<Entity>,
    /// The banned-residents viewport.
    banned_viewport: Option<Entity>,
    /// The banned-residents table root.
    banned_table: Option<Entity>,
}

/// The Experiences tab's table handles (one viewport + root per list), in
/// [`ExperienceList::index`] order.
#[derive(Debug, Default)]
struct ExperienceHandles {
    /// Each list's virtual-list viewport.
    viewports: [Option<Entity>; 3],
    /// Each list's table root.
    tables: [Option<Entity>; 3],
    /// The grid holding the three lists, hidden where the region has none.
    grid: Option<Entity>,
    /// The note saying the region has no experiences, shown in the grid's place.
    unavailable_note: Option<Entity>,
}

impl ExperienceHandles {
    /// The list whose viewport is `viewport`, with its table root.
    fn list_of_viewport(&self, viewport: Entity) -> Option<(ExperienceList, Entity)> {
        ExperienceList::ALL.into_iter().find_map(|list| {
            (self.viewports.get(list.index()).copied().flatten() == Some(viewport))
                .then(|| self.tables.get(list.index()).copied().flatten())
                .flatten()
                .map(|table| (list, table))
        })
    }
}

/// One window's live entity handles.
#[derive(Component, Debug)]
struct AboutRegionUi {
    /// The floater's title text node — rewritten with the region's name, so two
    /// windows are tellable apart in the title bar and the window list.
    title_text: Entity,
    /// The Region tab's handles.
    region: RegionHandles,
    /// The Debug tab's handles.
    debug: DebugHandles,
    /// The Terrain tab's handles.
    terrain: TerrainHandles,
    /// The Estate tab's handles.
    estate: EstateHandles,
    /// The Covenant tab's handles.
    covenant: CovenantHandles,
    /// The Access tab's handles.
    access: AccessHandles,
    /// The Environment tab's shared land-environment panel.
    environment: Entity,
    /// The Experiences tab's handles.
    experiences: ExperienceHandles,
}

// ---------------------------------------------------------------------------
// Components.
// ---------------------------------------------------------------------------

/// A checkbox on the Region / Debug tabs.
///
/// It names the setting the box reflects and nothing else: the box, the tick
/// and the caption belong to [`spawn_checkbox`], and all of their looks are the
/// skin's — `:checked` for the tick, `:disabled` for the greying.
#[derive(Component, Debug, Clone, Copy)]
struct AboutRegionCheck {
    /// What the checkbox reflects.
    kind: CheckKind,
}

/// Which region / debug / estate setting a checkbox drives. Every kind is
/// editable and backed by one of the three drafts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckKind {
    /// Block terraforming (→ region draft).
    BlockTerraform,
    /// Block flying (→ region draft).
    BlockFly,
    /// Allow damage / combat (→ region draft).
    AllowDamage,
    /// Restrict pushing (→ region draft).
    RestrictPush,
    /// Allow land resell (→ region draft).
    AllowLandResell,
    /// Allow parcel join / divide (→ region draft).
    AllowLandJoinDivide,
    /// Block flying over parcels above their access height (→ region
    /// draft; written only where the region grants `DispatchRegionInfo`).
    BlockFlyOver,
    /// Keep the region's parcels out of search (→ region draft; written only
    /// where the region grants `DispatchRegionInfo`).
    BlockParcelSearch,
    /// Disable scripts region-wide (→ debug draft).
    DisableScripts,
    /// Disable collisions region-wide (→ debug draft).
    DisableCollisions,
    /// Disable physics region-wide (→ debug draft).
    DisablePhysics,
    /// Estate is publicly visible / anyone may visit (→ estate draft).
    EstatePublicAccess,
    /// Allow direct teleport (→ estate draft).
    EstateAllowDirectTeleport,
    /// Require payment info on file — deny anonymous (→ estate draft).
    EstateRequirePayment,
    /// Require age verification (→ estate draft).
    EstateRequireAgeVerified,
    /// Allow voice chat (→ estate draft).
    EstateAllowVoice,
    /// Parcel owners may set stricter access (→ estate draft).
    EstateParcelOverride,
    /// Deny scripted agents / bots (→ estate draft).
    EstateDenyBots,
}

impl CheckKind {
    /// The estate flag bit this checkbox drives, for the estate kinds.
    const fn estate_bit(self) -> Option<RegionFlags> {
        match self {
            Self::EstatePublicAccess => Some(RegionFlags::EXTERNALLY_VISIBLE),
            Self::EstateAllowDirectTeleport => Some(RegionFlags::ALLOW_DIRECT_TELEPORT),
            Self::EstateRequirePayment => Some(RegionFlags::DENY_ANONYMOUS),
            Self::EstateRequireAgeVerified => Some(RegionFlags::DENY_AGEUNVERIFIED),
            Self::EstateAllowVoice => Some(RegionFlags::ALLOW_VOICE),
            Self::EstateParcelOverride => Some(RegionFlags::ALLOW_ACCESS_OVERRIDE),
            Self::EstateDenyBots => Some(RegionFlags::DENY_BOTS),
            _other => None,
        }
    }

    /// Flip the draft field this checkbox drives.
    const fn toggle(self, state: &mut AboutRegionState) {
        match self {
            Self::BlockTerraform => state.draft.block_terraform = !state.draft.block_terraform,
            Self::BlockFly => state.draft.block_fly = !state.draft.block_fly,
            Self::AllowDamage => state.draft.allow_damage = !state.draft.allow_damage,
            Self::RestrictPush => {
                state.draft.restrict_pushobject = !state.draft.restrict_pushobject;
            }
            Self::AllowLandResell => {
                state.draft.allow_land_resell = !state.draft.allow_land_resell;
            }
            Self::AllowLandJoinDivide => {
                state.draft.allow_parcel_changes = !state.draft.allow_parcel_changes;
            }
            Self::BlockFlyOver => state.draft.block_fly_over = !state.draft.block_fly_over,
            Self::BlockParcelSearch => {
                state.draft.block_parcel_search = !state.draft.block_parcel_search;
            }
            Self::DisableScripts => {
                state.debug_draft.disable_scripts = !state.debug_draft.disable_scripts;
            }
            Self::DisableCollisions => {
                state.debug_draft.disable_collisions = !state.debug_draft.disable_collisions;
            }
            Self::DisablePhysics => {
                state.debug_draft.disable_physics = !state.debug_draft.disable_physics;
            }
            _estate => {
                if let Some(bit) = self.estate_bit() {
                    let on = state.estate_draft.contains(bit);
                    state.estate_draft = state.estate_draft.with(bit, !on);
                }
            }
        }
    }

    /// The checkbox's on-state, read from the draft it drives.
    fn checked(self, state: &AboutRegionState) -> bool {
        match self {
            Self::BlockTerraform => state.draft.block_terraform,
            Self::BlockFly => state.draft.block_fly,
            Self::AllowDamage => state.draft.allow_damage,
            Self::RestrictPush => state.draft.restrict_pushobject,
            Self::AllowLandResell => state.draft.allow_land_resell,
            Self::AllowLandJoinDivide => state.draft.allow_parcel_changes,
            Self::BlockFlyOver => state.draft.block_fly_over,
            Self::BlockParcelSearch => state.draft.block_parcel_search,
            Self::DisableScripts => state.debug_draft.disable_scripts,
            Self::DisableCollisions => state.debug_draft.disable_collisions,
            Self::DisablePhysics => state.debug_draft.disable_physics,
            _estate => self
                .estate_bit()
                .is_some_and(|bit| state.estate_draft.contains(bit)),
        }
    }
}

/// A control whose interactivity follows the agent's estate rights: `Manager` is
/// A marker on every editable control (checkbox, edit field, combo, texture
/// swatch): its [`InteractionDisabled`] follows the agent's estate rights.
#[derive(Component, Debug, Clone, Copy)]
struct EditGate;

/// A marker on a control only the `DispatchRegionInfo` capability can save
/// (the Region tab's fly-over and search boxes, which the UDP
/// `setregioninfo` has no room for): greyed where the region does not grant
/// it — on OpenSim — whatever the agent's rights.
#[derive(Component, Debug, Clone, Copy)]
struct NeedsDispatch;

/// Whether the agent's region grants `DispatchRegionInfo`, folded from each
/// capability map: Second Life does, OpenSim does not
/// (`book/src/gridspec/estate.md` § Region info).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RegionDispatchSupport {
    /// Whether the region grants the capability.
    supported: bool,
}

impl RegionDispatchSupport {
    /// The state a grid that does — or does not — grant the capability puts
    /// this in, for a test that stands the window up without a session.
    #[must_use]
    pub const fn new(supported: bool) -> Self {
        Self { supported }
    }
}

/// Fold each capability map into [`RegionDispatchSupport`], and have every
/// window repaint its controls when the answer changes.
fn ingest_dispatch_capability(
    mut capabilities: MessageReader<SlCapabilities>,
    mut support: ResMut<RegionDispatchSupport>,
    mut windows: Query<&mut AboutRegionDirty>,
) {
    for SlCapabilities(map) in capabilities.read() {
        let supported = map.contains_key(CAP_DISPATCH_REGION_INFO);
        if supported != support.supported {
            support.supported = supported;
            for mut dirty in &mut windows {
                dirty.controls = true;
            }
        }
    }
}

/// A marker on every write button (Apply / Add / Restart / …), so their
/// visibility follows the agent's estate rights in one pass.
#[derive(Component, Debug, Clone, Copy)]
struct WriteButton;

/// A marker on the write buttons only the region's **owner** (or a god) may
/// press — the terrain RAW transfers and Bake Terrain. An estate manager sees
/// them greyed, as in the reference ("Available only to estate owners, not
/// managers").
#[derive(Component, Debug, Clone, Copy)]
struct OwnerOnlyButton;

/// A per-row access Remove button: which list it targets and the pooled table
/// row it sits in (so a press resolves the current entry via the table view).
#[derive(Component, Debug, Clone, Copy)]
struct RemoveAccessButton {
    /// Which list the row belongs to.
    list: AccessList,
    /// The pooled [`VirtualRow`] this button sits in.
    row: Entity,
}

/// Which estate access list a control targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessList {
    /// The estate-managers list.
    Managers,
    /// The allowed-residents list.
    Allowed,
    /// The allowed-groups list.
    AllowedGroups,
    /// The banned-residents list.
    Banned,
}

impl AccessList {
    /// The `estateaccessdelta` for adding to this list.
    const fn add_delta(self) -> EstateAccessDelta {
        match self {
            Self::Managers => EstateAccessDelta::ManagerAdd,
            Self::Allowed => EstateAccessDelta::AllowedAgentAdd,
            Self::AllowedGroups => EstateAccessDelta::AllowedGroupAdd,
            Self::Banned => EstateAccessDelta::BannedAgentAdd,
        }
    }

    /// The `estateaccessdelta` for removing from this list.
    const fn remove_delta(self) -> EstateAccessDelta {
        match self {
            Self::Managers => EstateAccessDelta::ManagerRemove,
            Self::Allowed => EstateAccessDelta::AllowedAgentRemove,
            Self::AllowedGroups => EstateAccessDelta::AllowedGroupRemove,
            Self::Banned => EstateAccessDelta::BannedAgentRemove,
        }
    }

    /// Whether this list holds groups (rather than agents).
    const fn is_group(self) -> bool {
        matches!(self, Self::AllowedGroups)
    }

    /// The command target for a `target` id on this list.
    fn target(self, target: Uuid) -> OwnerKey {
        if self.is_group() {
            OwnerKey::Group(GroupKey::from(target))
        } else {
            OwnerKey::Agent(AgentKey::from(target))
        }
    }
}

/// What one of an experience row's two buttons does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExperienceRowAction {
    /// Open the experience's profile window (the reference's `btn_profile`).
    Profile,
    /// Take the experience off this list (the reference's `btn_remove`).
    Remove,
}

impl ExperienceRowAction {
    /// The button's label key.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Profile => "about-region-experiences-profile",
            Self::Remove => "about-region-remove",
        }
    }
}

/// A per-row estate-experience button, naming the list and the pooled row it
/// acts on — a pooled row is a *view*, so the row entity is what resolves back
/// to whichever experience it currently shows.
#[derive(Component, Debug, Clone, Copy)]
struct ExperienceRowButton {
    /// Which of the three lists the row is in.
    list: ExperienceList,
    /// The pooled row the button sits in.
    row: Entity,
    /// What the button does.
    action: ExperienceRowAction,
}

/// Which of the estate's three experience lists a row, table or Add button
/// belongs to — the reference's `panel_trusted` / `panel_allowed` /
/// `panel_blocked` (`LLPanelRegionExperiences::postBuild`).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ExperienceList {
    /// **Key** experiences: allowed to run here whatever their scope, and (on a
    /// closed estate) admitting the residents taking part in them.
    Trusted,
    /// **Allowed** experiences: land-scoped ones this estate admits.
    Allowed,
    /// **Blocked** experiences: grid-scoped ones this estate refuses.
    Blocked,
}

impl ExperienceList {
    /// The three lists, in the reference panel's top-to-bottom order.
    const ALL: [Self; 3] = [Self::Trusted, Self::Allowed, Self::Blocked];

    /// The list's index into the per-window row / revision arrays.
    const fn index(self) -> usize {
        match self {
            Self::Trusted => 0,
            Self::Allowed => 1,
            Self::Blocked => 2,
        }
    }

    /// The list's section-heading Fluent key.
    const fn label_key(self) -> &'static str {
        match self {
            Self::Trusted => "about-region-experiences-trusted",
            Self::Allowed => "about-region-experiences-allowed",
            Self::Blocked => "about-region-experiences-blocked",
        }
    }

    /// The read-only caption explaining where this list applies — the
    /// reference's `trusted_estate_text` / `allowed_estate_text` /
    /// `blocked_estate_text` panel strings.
    const fn help_key(self) -> &'static str {
        match self {
            Self::Trusted => "about-region-experiences-trusted-help",
            Self::Allowed => "about-region-experiences-allowed-help",
            Self::Blocked => "about-region-experiences-blocked-help",
        }
    }

    /// The list's Add button label.
    const fn add_key(self) -> &'static str {
        match self {
            Self::Trusted => "about-region-experiences-add-trusted",
            Self::Allowed => "about-region-experiences-add-allowed",
            Self::Blocked => "about-region-experiences-add-blocked",
        }
    }

    /// The experience-picker **field** name this list's Add opens with — half
    /// of that picker window's identity (the window it was pressed in is the
    /// other half).
    const fn pick_tag(self) -> &'static str {
        match self {
            Self::Trusted => PICK_EXPERIENCE_TRUSTED,
            Self::Allowed => PICK_EXPERIENCE_ALLOWED,
            Self::Blocked => PICK_EXPERIENCE_BLOCKED,
        }
    }

    /// Which experiences this list may hold — the reference's per-list picker
    /// filters (`LLPanelRegionExperiences::refreshFromRegion`).
    const fn filter(self) -> ExperiencePickerFilter {
        match self {
            Self::Trusted => ExperiencePickerFilter::Any,
            Self::Allowed => ExperiencePickerFilter::LandScoped,
            Self::Blocked => ExperiencePickerFilter::GridScopedUnprivileged,
        }
    }

    /// The list's table spec.
    const fn spec(self) -> &'static TableSpec {
        match self {
            Self::Trusted => &TRUSTED_EXPERIENCES_TABLE,
            Self::Allowed => &ALLOWED_EXPERIENCES_TABLE,
            Self::Blocked => &BLOCKED_EXPERIENCES_TABLE,
        }
    }
}

/// A press-dispatch tag on the floater's action buttons.
#[derive(Component, Debug, Clone, Copy)]
enum AboutRegionAction {
    /// Commit the region-settings draft via [`Command::SetRegionInfo`].
    Apply,
    /// Commit the region-debug draft via [`Command::SetRegionDebug`].
    ApplyDebug,
    /// Commit the region-terrain draft via [`Command::SetRegionTerrain`], once
    /// its elevation ranges pass ([`crate::region_terrain_actions`]).
    ApplyTerrain,
    /// Bake the region's current heightmap as its revert baseline via
    /// [`Command::BakeRegionTerrain`], once the user confirms.
    BakeTerrain,
    /// Save the region's heightmap to a RAW file the user names.
    DownloadRawTerrain,
    /// Replace the region's heightmap with a RAW file the user picks.
    UploadRawTerrain,
    /// Commit the estate-flags draft via [`Command::SetEstateInfo`].
    ApplyEstate,
    /// Open the avatar picker to teleport one resident home.
    TeleportHomeOne,
    /// Teleport every resident in the region home.
    TeleportHomeAll,
    /// Restart the region after the entered delay.
    Restart,
    /// Cancel a pending region restart.
    CancelRestart,
    /// Send the composed estate message.
    SendEstateMessage,
    /// Ask for a message and send it to everyone in the region
    /// (`estate_prompts`).
    MessageRegion,
    /// Clear the estate's covenant, once the user confirms (`estate_prompts`).
    ResetCovenant,
    /// Open the avatar picker to kick a resident from the estate.
    KickEstate,
    /// Open the avatar picker to add an estate manager.
    AddManager,
    /// Open the avatar picker to add an allowed resident.
    AddAllowed,
    /// Open the avatar picker to add a banned resident.
    AddBanned,
    /// Open the group picker to add an allowed group.
    AddAllowedGroup,
    /// Open the experience picker to add to one of the estate's three
    /// experience lists.
    AddExperience(ExperienceList),
    /// Open the Telehub window ([`crate::telehub`]) on this region.
    ManageTelehub,
    /// Open the Top Objects window ([`crate::top_objects`]) on the region's
    /// top-colliders report.
    TopColliders,
    /// Open the Top Objects window on the region's top-scripts report.
    TopScripts,
}

impl AboutRegionAction {
    /// Whether only the region's owner or a god may take this action — the
    /// terrain RAW transfers and Bake, which the reference keeps from estate
    /// managers.
    const fn is_owner_only(self) -> bool {
        matches!(
            self,
            Self::BakeTerrain | Self::DownloadRawTerrain | Self::UploadRawTerrain
        )
    }
}

/// A marker on a terrain texture-swatch button carrying which detail slot it
/// edits, so a texture pick routes back to the right terrain-draft slot.
#[derive(Component, Debug, Clone, Copy)]
struct TerrainSwatch {
    /// The detail-texture slot index (0–3).
    slot: usize,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The plugin wiring the Region / Estate floater into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct AboutRegionPlugin;

impl Plugin for AboutRegionPlugin {
    fn build(&self, app: &mut App) {
        // The Environment tab is the shared land-environment panel, which
        // About Land hosts too — whichever floater's plugin is built first
        // brings its systems.
        if !app.is_plugin_added::<LandEnvironmentPlugin>() {
            app.add_plugins(LandEnvironmentPlugin);
        }
        // The Region tab's Manage Telehub… button writes `OpenTelehub`, and a
        // message nothing registered panics on the first write — so the window
        // it opens comes with the button.
        if !app.is_plugin_added::<TelehubPlugin>() {
            app.add_plugins(TelehubPlugin);
        }
        // Same for the Debug tab's two report buttons and the window they open.
        if !app.is_plugin_added::<TopObjectsPlugin>() {
            app.add_plugins(TopObjectsPlugin);
        }
        if !app.is_plugin_added::<RegionTerrainActionsPlugin>() {
            app.add_plugins(RegionTerrainActionsPlugin);
        }
        app.add_message::<OpenAboutRegion>()
            .add_message::<SlCapabilities>()
            .init_resource::<SlGrantedCapabilities>()
            .init_resource::<RegionDispatchSupport>()
            .init_resource::<ModifyRegionSupport>()
            .add_message::<crate::world_api::BoostTexture>()
            .add_message::<TexturePicked>()
            .add_message::<ItemDropped>()
            .add_message::<RegionPromptRequest>()
            .init_resource::<EstatePrompts>()
            // Every capability map is folded in, window or no window: the
            // first comes at login, long before anybody opens the floater.
            .add_systems(
                Update,
                (ingest_dispatch_capability, ingest_modify_region_capability),
            )
            .add_systems(
                Update,
                // After the manager's command pass — see `FloaterSystems`: the
                // menu click that opens this window also raises the window it
                // was clicked in, and the later raise wins.
                open_about_region
                    .after(FloaterSystems::Commands)
                    .before(layout_virtual_lists),
            )
            .add_systems(Update, close_region_under_showloc.after(open_about_region))
            .add_systems(
                Update,
                (
                    ingest_about_region_events,
                    refresh_on_region,
                    refresh_on_names,
                    seed_edit_fields,
                    update_control_enable,
                    update_region_tab,
                    update_debug_tab,
                    update_terrain_tab,
                    update_estate_tab,
                    update_covenant_tab,
                    sync_managers_view,
                    sync_allowed_view,
                    sync_allowed_groups_view,
                    sync_banned_view,
                    apply_combo_edits,
                    apply_avatar_picks,
                    apply_texture_edits,
                    aim_environment_panel,
                    apply_environment_override,
                )
                    .chain()
                    .after(open_about_region)
                    .before(layout_virtual_lists)
                    .run_if(any_with_component::<AboutRegionState>),
            )
            // The Experiences tab's own pass, a second tuple only because
            // `chain` is bounded at twenty systems and the pass above is full.
            // Ordered after it: the GET is gated on the estate rights
            // `refresh_on_region` sets, and the views read the lists
            // `ingest_about_region_events` folded in.
            .add_systems(
                Update,
                (
                    show_region_experiences_availability,
                    request_region_experiences,
                    request_unknown_region_experience_infos,
                    sync_experiences_view,
                    apply_experience_picks,
                    // Here rather than beside `apply_avatar_picks` only
                    // because that first pass is at the twenty-system `chain`
                    // bound; it needs nothing this tuple produces.
                    apply_group_picks,
                )
                    .chain()
                    .after(ingest_about_region_events)
                    .after(refresh_on_region)
                    .before(layout_virtual_lists)
                    .run_if(any_with_component::<AboutRegionState>),
            )
            // The Terrain tab's PBR variant: which kind the region's detail
            // assets are, the material picks, the `ModifyRegion` overrides and
            // the controls that show them.
            .add_systems(
                Update,
                (
                    resolve_terrain_kind,
                    apply_material_picks,
                    request_terrain_overrides,
                    ingest_terrain_overrides,
                    sync_terrain_pbr_controls,
                )
                    .chain()
                    .after(refresh_on_region)
                    .before(layout_virtual_lists)
                    .run_if(any_with_component::<AboutRegionState>),
            )
            // The actions that ask first: the covenant drop and Reset, and the
            // region message. After the ingest, so a covenant set here is not
            // overwritten by a summary read in the same frame.
            .add_systems(
                Update,
                (
                    estate_prompts::sync_covenant_drop_target,
                    estate_prompts::take_covenant_drops,
                    estate_prompts::start_region_prompts,
                    estate_prompts::answer_region_prompts,
                    estate_prompts::finish_covenant_loads,
                )
                    .chain()
                    .after(ingest_about_region_events)
                    .after(refresh_on_region)
                    .before(update_covenant_tab)
                    .run_if(any_with_component::<AboutRegionState>),
            )
            .add_systems(
                Update,
                (
                    populate_access_rows,
                    bind_access_rows,
                    populate_experience_rows,
                    bind_experience_rows,
                )
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(any_with_component::<AboutRegionState>),
            );
    }
}

// ---------------------------------------------------------------------------
// Spawn.
// ---------------------------------------------------------------------------

/// The focus stop the Environment tab's panel starts its run of tab indices
/// at. The other tabs' controls sit in `1..=6`, and the panel takes a dozen.
const ENV_TAB_INDEX: i32 = 10;

/// The Region / Estate floater's stable [`crate::floater::Floater::id`], the
/// key [`open_about_region`] looks the panel up by.
const ABOUT_REGION_FLOATER_ID: &str = "about-region";

/// The about region floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn about_region_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: ABOUT_REGION_FLOATER_ID,
        title: "Region / Estate".to_owned(),
        position: Vec2::new(400.0, 80.0),
        // Wide enough that the whole eight-tab strip shows rather than
        // scrolling, and tall enough for the tallest tab without a scrollbar
        // — at the default font, in English. That is now Experiences: its
        // three lists need room for a name beside the rating and the
        // buttons, so two share a row and the third wraps under them. The
        // Access tab lays its lists out side by side.
        default_size: Some(Vec2::new(800.0, 670.0)),
        min_size: Some(Vec2::new(430.0, 340.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Every tab's retained handles, as [`build_region_content`] returns them — the
/// window's [`AboutRegionUi`] less its title, which the content does not own.
#[derive(Debug)]
struct RegionTabs {
    /// The Region tab's handles.
    region: RegionHandles,
    /// The Debug tab's handles.
    debug: DebugHandles,
    /// The Terrain tab's handles.
    terrain: TerrainHandles,
    /// The Estate tab's handles.
    estate: EstateHandles,
    /// The Covenant tab's handles.
    covenant: CovenantHandles,
    /// The Access tab's handles.
    access: AccessHandles,
    /// The Environment tab's shared land-environment panel.
    environment: Entity,
    /// The Experiences tab's handles.
    experiences: ExperienceHandles,
}

impl AboutRegionUi {
    /// A window's handles: its title text node and the tabs built into it.
    const fn new(title_text: Entity, tabs: RegionTabs) -> Self {
        let RegionTabs {
            region,
            debug,
            terrain,
            estate,
            covenant,
            access,
            environment,
            experiences,
        } = tabs;
        Self {
            title_text,
            region,
            debug,
            terrain,
            estate,
            covenant,
            access,
            environment,
            experiences,
        }
    }
}

/// Build one window's content into `content` at `font_size`: the tab container
/// and every tab, returning the handles the update passes write through.
/// Shared by the live window and its specimen.
///
/// Called once per window, as it is spawned — a keyed instance's content is
/// built into the window it belongs to, not deferred to a first open that no
/// longer exists ([`KeyedFloaters`]).
fn build_region_content(commands: &mut Commands, content: Entity, font_size: f32) -> RegionTabs {
    let labels: Vec<String> = [
        "about-region-tab-region",
        "about-region-tab-debug",
        "about-region-tab-terrain",
        "about-region-tab-estate",
        "about-region-tab-covenant",
        "about-region-tab-access",
        "about-region-tab-environment",
        "about-region-tab-experiences",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let tabs: TabContainerHandle = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "about-region-tabs",
            placement: TabPlacement::BlockStart,
            labels: &labels,
            active: 0,
            tab_index: 1,
            font_size,
            strip_width: None,
            ellipsis: DEFAULT_ELLIPSIS,
            translate_labels: true,
            names: &[],
        },
    );
    fill_tab_container(commands, TabPlacement::BlockStart, &tabs);
    let panel = |index: usize| tabs.panels.get(index).copied().unwrap_or(content);

    let region = build_region_tab(commands, panel(0), font_size);
    let debug = build_debug_tab(commands, panel(1), font_size);
    let terrain = build_terrain_tab(commands, panel(2), font_size);
    let estate = build_estate_tab(commands, panel(3), font_size);
    let covenant = build_covenant_tab(commands, panel(4), font_size);
    let access = build_access_tab(commands, panel(5), font_size);
    let environment = spawn_land_environment_panel(
        commands,
        panel(6),
        LandPanelKind::Region,
        ENV_TAB_INDEX,
        font_size,
    );
    let experiences = build_experiences_tab(commands, panel(7), font_size);

    RegionTabs {
        region,
        debug,
        terrain,
        estate,
        covenant,
        access,
        environment,
        experiences,
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The Region / Estate window's gallery / `ui_test` specimen: the live
/// content, built by the same `build_region_content` the viewer's window is
/// (every tab, as the live window builds them all), with the Region tab — the
/// one it opens on — showing a sample region. Its fields and maturity combo
/// are seeded from a region draft through the live `RegionFieldText` and
/// `maturity_index`, as `seed_edit_fields` seeds them, and its values are the
/// renderings `update_region_tab` writes.
pub fn spawn_about_region_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    // The buttons' live press observer writes these; a host without the
    // plugin (the gallery) would fail its parameter validation on a click.
    // With them present the press finds no window state and does nothing,
    // which is what a specimen's button should do.
    commands.init_resource::<Messages<OpenAvatarPicker>>();
    commands.init_resource::<Messages<OpenGroupPicker>>();
    commands.init_resource::<Messages<OpenExperiencePicker>>();
    commands.init_resource::<Messages<OpenTelehub>>();
    commands.init_resource::<Messages<OpenTopObjects>>();
    commands.init_resource::<Messages<ShowNotification>>();

    let tabs = build_region_content(commands, parent, cx.font_size);
    let region = &tabs.region;
    let draft = RegionInfoUpdate {
        maturity: Maturity::Mature,
        ..RegionInfoUpdate::default()
    };
    let fields = RegionFieldText::from_drafts(&draft, &RegionTerrainUpdate::default());
    seed_field_deferred(commands, region.agent_limit_field, fields.agent_limit);
    seed_field_deferred(commands, region.object_bonus_field, fields.object_bonus);
    set_combo_deferred(
        commands,
        region.maturity_combo,
        maturity_index(draft.maturity),
    );
    let values = [
        (region.name, cx.text("Sample Region")),
        (region.grid_position, format!("{}, {}", 1000, 1002)),
        // The owner is a name link, which resolves through the name caches a
        // specimen host does not run; the sample name is written where it
        // would land.
        (region.owner, cx.text("Sample Resident")),
    ];
    for (node, value) in values {
        if let Some(node) = node {
            commands.entity(node).insert(Text::new(value));
        }
    }
    if let Some(node) = region.region_type {
        commands
            .entity(node)
            .insert(Translated::new(product_key(Some(ProductType::FullRegion))));
    }
    // The Environment tab is the shared land-environment panel, whose own
    // plugin composes its state into this window live and is added by no
    // specimen host: aim it as `aim_environment_panel` aims it at a region the
    // agent stands in with estate rights, and let the panel's systems draw it.
    let panel = tabs.environment;
    let subject = LandEnvironmentSubject {
        parcel_id: None,
        live: true,
        editable: true,
        allow_override: true,
        area: LandArea::ZERO,
    };
    commands.queue(move |world: &mut World| {
        let settings = sl_client_bevy::EnvironmentSettings::legacy_windlight_default();
        show_sample_land_environment(world, panel, subject, &settings);
    });
    parent
}

// ---------------------------------------------------------------------------
// Structure builders.
// ---------------------------------------------------------------------------

/// Build the Region tab: the read-only identity, the editable settings, and the
/// estate-manager actions.
fn build_region_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> RegionHandles {
    let mut handles = RegionHandles::default();
    let name_row = spawn_labeled_row(commands, panel, "about-region-region", font_size);
    handles.name = Some(spawn_value_node(commands, name_row, font_size));
    let type_row = spawn_labeled_row(commands, panel, "about-region-type", font_size);
    handles.region_type = Some(spawn_value_node(commands, type_row, font_size));
    let owner_row = spawn_labeled_row(commands, panel, "about-region-owner", font_size);
    handles.owner = Some(spawn_name_link(
        commands,
        owner_row,
        NameLinkSpec::new("about-region-loading", "about-region-none").with_font_size(font_size),
    ));
    let grid_row = spawn_labeled_row(commands, panel, "about-region-grid-position", font_size);
    handles.grid_position = Some(spawn_value_node(commands, grid_row, font_size));

    spawn_check(
        commands,
        panel,
        "about-region-block-terraform",
        CheckKind::BlockTerraform,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-block-fly",
        CheckKind::BlockFly,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-allow-damage",
        CheckKind::AllowDamage,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-restrict-push",
        CheckKind::RestrictPush,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-allow-resell",
        CheckKind::AllowLandResell,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-allow-join-divide",
        CheckKind::AllowLandJoinDivide,
        font_size,
    );
    for (label, kind) in [
        ("about-region-block-fly-over", CheckKind::BlockFlyOver),
        (
            "about-region-block-parcel-search",
            CheckKind::BlockParcelSearch,
        ),
    ] {
        let checkbox = spawn_check(commands, panel, label, kind, font_size);
        commands.entity(checkbox).insert(NeedsDispatch);
    }

    let limit_row = spawn_labeled_row(commands, panel, "about-region-agent-limit", font_size);
    handles.agent_limit_field = Some(spawn_edit_spinner(
        commands,
        limit_row,
        EditFieldShape {
            element: "about-region-agent-limit-field",
            kind: TextInputKind::NonNegativeInteger,
            width_glyphs: 6.0,
            tab_index: 2,
            max_characters: 5,
        },
        AGENT_LIMIT_STEP,
        font_size,
    ));
    let bonus_row = spawn_labeled_row(commands, panel, "about-region-object-bonus", font_size);
    handles.object_bonus_field = Some(spawn_edit_spinner(
        commands,
        bonus_row,
        EditFieldShape {
            element: "about-region-object-bonus-field",
            kind: TextInputKind::Float,
            width_glyphs: 6.0,
            tab_index: 3,
            max_characters: 6,
        },
        OBJECT_BONUS_STEP,
        font_size,
    ));
    let maturity_row = spawn_labeled_row(commands, panel, "about-region-maturity", font_size);
    handles.maturity_combo = Some(spawn_maturity_combo(commands, maturity_row, 4, font_size));

    spawn_apply_button(commands, panel, 5, font_size);
    let actions = spawn_row(commands, panel);
    spawn_action_button(
        commands,
        actions,
        "about-region-teleport-home-one",
        AboutRegionAction::TeleportHomeOne,
        6,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        actions,
        "about-region-teleport-home-all",
        AboutRegionAction::TeleportHomeAll,
        7,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        actions,
        "about-region-manage-telehub",
        AboutRegionAction::ManageTelehub,
        8,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        actions,
        "about-region-message-region",
        AboutRegionAction::MessageRegion,
        9,
        true,
        font_size,
    );
    handles
}

/// Build the Debug tab: the editable script/collision/physics toggles and the
/// region-restart controls.
fn build_debug_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> DebugHandles {
    let mut handles = DebugHandles::default();
    let name_row = spawn_labeled_row(commands, panel, "about-region-region", font_size);
    handles.name = Some(spawn_value_node(commands, name_row, font_size));
    spawn_check(
        commands,
        panel,
        "about-region-disable-scripts",
        CheckKind::DisableScripts,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-disable-collisions",
        CheckKind::DisableCollisions,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-disable-physics",
        CheckKind::DisablePhysics,
        font_size,
    );
    spawn_row_action_button(
        commands,
        panel,
        "about-region-apply",
        AboutRegionAction::ApplyDebug,
        1,
        font_size,
    );

    // The two report buttons, where the reference puts them — above the restart
    // controls, since asking a region what is costing it the most is what one
    // does *before* restarting it.
    let reports = spawn_row(commands, panel);
    spawn_action_button(
        commands,
        reports,
        "about-region-top-colliders",
        AboutRegionAction::TopColliders,
        2,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        reports,
        "about-region-top-scripts",
        AboutRegionAction::TopScripts,
        3,
        true,
        font_size,
    );

    let restart_row = spawn_labeled_row(commands, panel, "about-region-restart-delay", font_size);
    handles.restart_field = Some(spawn_edit_spinner(
        commands,
        restart_row,
        EditFieldShape {
            element: "about-region-restart-field",
            kind: TextInputKind::NonNegativeInteger,
            width_glyphs: 6.0,
            tab_index: 4,
            max_characters: 5,
        },
        RESTART_DELAY_STEP,
        font_size,
    ));
    let actions = spawn_row(commands, panel);
    spawn_action_button(
        commands,
        actions,
        "about-region-restart",
        AboutRegionAction::Restart,
        5,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        actions,
        "about-region-cancel-restart",
        AboutRegionAction::CancelRestart,
        6,
        true,
        font_size,
    );
    handles
}

/// Build the Terrain tab: the editable water/limit fields, the four detail
/// texture swatches, and the per-corner elevation fields.
fn build_terrain_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> TerrainHandles {
    let mut handles = TerrainHandles::default();
    let name_row = spawn_labeled_row(commands, panel, "about-region-region", font_size);
    handles.name = Some(spawn_value_node(commands, name_row, font_size));
    let water_row = spawn_labeled_row(commands, panel, "about-region-water-height", font_size);
    handles.water_field = Some(spawn_terrain_field(
        commands,
        water_row,
        "about-region-water-field",
        2,
        WATER_HEIGHT_STEP,
        font_size,
    ));
    let raise_row = spawn_labeled_row(commands, panel, "about-region-terrain-raise", font_size);
    handles.raise_field = Some(spawn_terrain_field(
        commands,
        raise_row,
        "about-region-raise-field",
        3,
        TERRAIN_RAISE_STEP,
        font_size,
    ));
    let lower_row = spawn_labeled_row(commands, panel, "about-region-terrain-lower", font_size);
    handles.lower_field = Some(spawn_terrain_field(
        commands,
        lower_row,
        "about-region-lower-field",
        4,
        TERRAIN_LOWER_STEP,
        font_size,
    ));

    build_caption_row(commands, panel, &mut handles, font_size);
    // The four slots side by side, each captioned above its swatch, as the
    // reference lays them out — stacked, they push the sub-tabs out of the
    // window.
    let slots_row = spawn_row(commands, panel);
    for (index, key) in [
        "about-region-terrain-tex-1",
        "about-region-terrain-tex-2",
        "about-region-terrain-tex-3",
        "about-region-terrain-tex-4",
    ]
    .into_iter()
    .enumerate()
    {
        let row_entity = commands
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    ..Default::default()
                },
                ChildOf(slots_row),
            ))
            .id();
        spawn_section_label(commands, row_entity, key, font_size);
        if let Some(slot) = handles.textures.get_mut(index) {
            *slot = Some(spawn_detail_swatch(commands, row_entity, index));
        }
        build_material_swatch(commands, row_entity, index, &mut handles);
        // The caption above is not a row label, so the swatch is called what
        // it says (the material swatch names itself the same way).
        if let Some(swatch) = handles.textures.get(index).copied().flatten() {
            commands
                .entity(swatch)
                .insert(Semantic::new(Role::Button).name_key(key));
        }
    }

    // Elevation and, on materials, Transforms share one sub-tab strip, as the
    // reference's `terrain_tabs` do — stacked, the two sections no longer fit
    // the window.
    let sub_tabs = build_terrain_sub_tabs(commands, panel, &mut handles, font_size);
    let elevation = sub_tabs.first().copied().unwrap_or(panel);
    spawn_section_label(
        commands,
        elevation,
        "about-region-terrain-elevation",
        font_size,
    );
    for (index, keys) in [
        ("about-region-corner-sw-low", "about-region-corner-sw-high"),
        ("about-region-corner-se-low", "about-region-corner-se-high"),
        ("about-region-corner-nw-low", "about-region-corner-nw-high"),
        ("about-region-corner-ne-low", "about-region-corner-ne-high"),
    ]
    .into_iter()
    .enumerate()
    {
        let (low_key, high_key) = keys;
        let row_entity = spawn_row(commands, elevation);
        spawn_key_label(commands, row_entity, low_key, DIM_LABEL_COLOR, font_size);
        let low = spawn_terrain_field(
            commands,
            row_entity,
            "about-region-corner-low",
            6,
            CORNER_HEIGHT_STEP,
            font_size,
        );
        spawn_key_label(commands, row_entity, high_key, DIM_LABEL_COLOR, font_size);
        let high = spawn_terrain_field(
            commands,
            row_entity,
            "about-region-corner-high",
            6,
            CORNER_HEIGHT_STEP,
            font_size,
        );
        // Each field is called what the caption before it says.
        commands
            .entity(low)
            .insert(Semantic::new(Role::SpinButton).name_key(low_key));
        commands
            .entity(high)
            .insert(Semantic::new(Role::SpinButton).name_key(format!("{high_key}-name")));
        if let Some(slot) = handles.start_fields.get_mut(index) {
            *slot = Some(low);
        }
        if let Some(slot) = handles.range_fields.get_mut(index) {
            *slot = Some(high);
        }
    }
    let transforms = sub_tabs.get(1).copied().unwrap_or(panel);
    build_transforms(commands, transforms, &mut handles, font_size);
    spawn_row_action_button(
        commands,
        panel,
        "about-region-apply",
        AboutRegionAction::ApplyTerrain,
        7,
        font_size,
    );
    // The owner's three, in the reference's order: the heightmap to a file,
    // from a file, and Bake — the current heightmap becomes the region's revert
    // baseline, which is what the Land tool's Revert brush restores to. None of
    // them commits anything from the draft above, so they are buttons of their
    // own rather than part of Apply.
    let owner_row = spawn_row(commands, panel);
    for (label_key, action, tab_index) in [
        (
            "about-region-terrain-download-raw",
            AboutRegionAction::DownloadRawTerrain,
            8,
        ),
        (
            "about-region-terrain-upload-raw",
            AboutRegionAction::UploadRawTerrain,
            9,
        ),
        (
            "about-region-terrain-bake",
            AboutRegionAction::BakeTerrain,
            10,
        ),
    ] {
        let button = spawn_action_button(
            commands, owner_row, label_key, action, tab_index, false, font_size,
        );
        commands.entity(button).insert(OwnerOnlyButton);
    }
    handles
}

/// Build the Estate tab: the read-only estate identity plus the estate-message
/// and kick actions.
fn build_estate_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> EstateHandles {
    let mut handles = EstateHandles::default();
    let name_row = spawn_labeled_row(commands, panel, "about-region-estate", font_size);
    let name = spawn_value_node(commands, name_row, font_size);
    // Empty until the grid's estate reply: what says the flags below are the
    // estate's, not the window's defaults.
    commands
        .entity(name)
        .insert(Name::new("about-region-estate-name"));
    handles.name = Some(name);
    let owner_row = spawn_labeled_row(commands, panel, "about-region-estate-owner", font_size);
    handles.owner = Some(spawn_name_link(
        commands,
        owner_row,
        NameLinkSpec::new("about-region-loading", "about-region-none").with_font_size(font_size),
    ));
    let email_row = spawn_labeled_row(commands, panel, "about-region-abuse-email", font_size);
    handles.abuse_email = Some(spawn_value_node(commands, email_row, font_size));
    spawn_note(commands, panel, "about-region-estate-note", font_size);

    spawn_check(
        commands,
        panel,
        "about-region-estate-public",
        CheckKind::EstatePublicAccess,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-estate-direct-tp",
        CheckKind::EstateAllowDirectTeleport,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-estate-payment",
        CheckKind::EstateRequirePayment,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-estate-age",
        CheckKind::EstateRequireAgeVerified,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-estate-bots",
        CheckKind::EstateDenyBots,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-estate-voice",
        CheckKind::EstateAllowVoice,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-region-estate-override",
        CheckKind::EstateParcelOverride,
        font_size,
    );
    spawn_row_action_button(
        commands,
        panel,
        "about-region-apply-estate",
        AboutRegionAction::ApplyEstate,
        2,
        font_size,
    );

    spawn_section_label(commands, panel, "about-region-estate-message", font_size);
    let message_field = spawn_edit_field(
        commands,
        panel,
        EditFieldShape {
            element: "about-region-estate-message-field",
            kind: TextInputKind::Line,
            width_glyphs: 36.0,
            tab_index: 2,
            max_characters: 255,
        },
        font_size,
    );
    // Called what the section label above it says.
    commands
        .entity(message_field)
        .insert(Semantic::new(Role::Textbox).name_key("about-region-estate-message"));
    handles.message_field = Some(message_field);
    let actions = spawn_row(commands, panel);
    spawn_action_button(
        commands,
        actions,
        "about-region-send-estate-message",
        AboutRegionAction::SendEstateMessage,
        3,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        actions,
        "about-region-kick-estate",
        AboutRegionAction::KickEstate,
        4,
        true,
        font_size,
    );
    handles
}

/// Build the Covenant tab: the covenant and the estate it binds, read-only, a
/// **Reset**, and the whole panel a drop target for a notecard to set as the
/// covenant (both for estate managers, `estate_prompts`).
fn build_covenant_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> CovenantHandles {
    let mut handles = CovenantHandles::default();
    commands.entity(panel).insert(ItemDropTarget {
        accepts: InventoryType::Notecard,
        enabled: false,
    });
    handles.drop_area = Some(panel);
    let estate_row = spawn_labeled_row(commands, panel, "about-region-estate", font_size);
    handles.estate = Some(spawn_value_node(commands, estate_row, font_size));
    let owner_row = spawn_labeled_row(commands, panel, "about-region-estate-owner", font_size);
    handles.estate_owner = Some(spawn_name_link(
        commands,
        owner_row,
        NameLinkSpec::new("about-region-loading", "about-region-none").with_font_size(font_size),
    ));
    let body = spawn_value_block(commands, panel, font_size);
    commands
        .entity(body)
        .insert(Name::new("about-region-covenant-body"));
    handles.text = Some(body);
    let reset_row = spawn_row(commands, panel);
    spawn_action_button(
        commands,
        reset_row,
        "about-region-reset-covenant",
        AboutRegionAction::ResetCovenant,
        1,
        true,
        font_size,
    );
    spawn_key_label(
        commands,
        reset_row,
        "about-region-covenant-help",
        DIM_LABEL_COLOR,
        font_size,
    );
    let ts_row = spawn_labeled_row(commands, panel, "about-region-last-modified", font_size);
    handles.timestamp = Some(spawn_value_node(commands, ts_row, font_size));
    let region_row = spawn_labeled_row(commands, panel, "about-region-region", font_size);
    handles.region = Some(spawn_value_node(commands, region_row, font_size));
    let type_row = spawn_labeled_row(commands, panel, "about-region-type", font_size);
    handles.region_type = Some(spawn_value_node(commands, type_row, font_size));
    let rating_row = spawn_labeled_row(commands, panel, "about-region-maturity", font_size);
    handles.region_rating = Some(spawn_value_node(commands, rating_row, font_size));
    let resale_row = spawn_labeled_row(commands, panel, "about-region-resale", font_size);
    handles.resale = Some(spawn_value_node(commands, resale_row, font_size));
    let subdivide_row = spawn_labeled_row(commands, panel, "about-region-subdivide", font_size);
    handles.subdivide = Some(spawn_value_node(commands, subdivide_row, font_size));
    handles
}

/// Build the Access tab: the four estate lists — Estate Managers, Allowed
/// Residents, Allowed Groups, Banned Residents, in the reference's order
/// (`panel_region_access.xml`) — each a caption, a bounded table and its Add
/// button, laid out **two to a row**.
///
/// The reference gives each list a sub-tab of its own; stacked in one column,
/// four lists made this the one tab of the window taller than the window. Two
/// columns halve that, and the grid wraps to one column where two would not
/// fit (a narrow window, a large font), so a column is never squeezed below
/// a usable list.
fn build_access_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> AccessHandles {
    let mut handles = AccessHandles::default();
    let grid = spawn_list_grid(commands, panel, "about-region-access:grid");

    let cell = spawn_list_cell(commands, grid, ACCESS_COLUMN_BASIS, LIST_COLUMN_MIN_WIDTH);
    spawn_section_label(commands, cell, "about-region-managers", font_size);
    let managers = spawn_bounded_table(commands, cell, &MANAGERS_TABLE, font_size);
    handles.managers_viewport = Some(managers.viewport);
    handles.managers_table = Some(managers.root);
    spawn_row_action_button(
        commands,
        cell,
        "about-region-add-manager",
        AboutRegionAction::AddManager,
        2,
        font_size,
    );

    let cell = spawn_list_cell(commands, grid, ACCESS_COLUMN_BASIS, LIST_COLUMN_MIN_WIDTH);
    spawn_section_label(commands, cell, "about-region-allowed", font_size);
    let allowed = spawn_bounded_table(commands, cell, &ALLOWED_TABLE, font_size);
    handles.allowed_viewport = Some(allowed.viewport);
    handles.allowed_table = Some(allowed.root);
    spawn_row_action_button(
        commands,
        cell,
        "about-region-add-allowed",
        AboutRegionAction::AddAllowed,
        3,
        font_size,
    );

    let cell = spawn_list_cell(commands, grid, ACCESS_COLUMN_BASIS, LIST_COLUMN_MIN_WIDTH);
    spawn_section_label(commands, cell, "about-region-allowed-groups", font_size);
    let groups = spawn_bounded_table(commands, cell, &ALLOWED_GROUPS_TABLE, font_size);
    handles.allowed_groups_viewport = Some(groups.viewport);
    handles.allowed_groups_table = Some(groups.root);
    spawn_row_action_button(
        commands,
        cell,
        "about-region-add-allowed-group",
        AboutRegionAction::AddAllowedGroup,
        4,
        font_size,
    );

    let cell = spawn_list_cell(commands, grid, ACCESS_COLUMN_BASIS, BANNED_COLUMN_MIN_WIDTH);
    spawn_section_label(commands, cell, "about-region-banned", font_size);
    let banned = spawn_bounded_table(commands, cell, &BANNED_TABLE, font_size);
    handles.banned_viewport = Some(banned.viewport);
    handles.banned_table = Some(banned.root);
    spawn_row_action_button(
        commands,
        cell,
        "about-region-add-banned",
        AboutRegionAction::AddBanned,
        5,
        font_size,
    );

    handles
}

/// The narrowest a list's column in an Access or Experiences grid may get
/// before the grid wraps it to a row of its own, logical px — room for a name
/// and the list's scrollbar.
const LIST_COLUMN_MIN_WIDTH: f32 = 180.0;

/// The Access tab's lists sit two to a row: each column's basis, as a share of
/// the row, leaving room for the gap between two and none for a third.
const ACCESS_COLUMN_BASIS: f32 = 40.0;

/// The narrowest the banned list's column may get before the grid wraps it,
/// logical px. Its row is five columns, three of them fixed — the two dates
/// (120 each) and Remove (70) — so the name and the banner need room of their
/// own on top: at [`LIST_COLUMN_MIN_WIDTH`] both read "…".
const BANNED_COLUMN_MIN_WIDTH: f32 = 620.0;

/// The Experiences tab's lists sit three to a row, likewise.
const EXPERIENCE_COLUMN_BASIS: f32 = 30.0;

/// The narrowest an Experiences list's column may get before the grid wraps
/// it, logical px. An experience row is three columns, two of them fixed — the
/// rating (76) and the Profile / Remove buttons (138) — so on top of their
/// gaps, the row padding and the scrollbar the name needs room of its own: at
/// the Access lists' [`LIST_COLUMN_MIN_WIDTH`] it was squeezed to an
/// ellipsis, and every row read "…".
const EXPERIENCE_COLUMN_MIN_WIDTH: f32 = 380.0;

/// A tab's wrapping grid of lists, under `panel`, named `name`.
fn spawn_list_grid(commands: &mut Commands, panel: Entity, name: &'static str) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(10.0),
                // Its lists keep their height, as each list does in its cell:
                // the panel scrolls rather than squeezing the grid.
                flex_shrink: 0.0,
                ..row(Val::Px(12.0))
            },
            Name::new(name),
            ChildOf(panel),
        ))
        .id()
}

/// One list's column in a list grid: `basis` percent of the row, growing into
/// what is left, and never narrower than `min_width` — below which it takes
/// the row alone.
fn spawn_list_cell(commands: &mut Commands, grid: Entity, basis: f32, min_width: f32) -> Entity {
    commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Percent(basis),
                min_width: Val::Px(min_width),
                ..column(Val::Px(6.0))
            },
            ChildOf(grid),
        ))
        .id()
}

/// Build the Experiences tab: the estate-wide caption, then the three lists —
/// Key, Allowed, Blocked — each a caption, its help, a bounded table and an Add
/// button, **side by side** in a grid that wraps a column onto a row of its
/// own where three would not fit. Stacked, the three lists and their wrapped
/// help made this the tallest tab in the window.
fn build_experiences_tab(
    commands: &mut Commands,
    panel: Entity,
    font_size: f32,
) -> ExperienceHandles {
    let mut handles = ExperienceHandles::default();
    spawn_note(
        commands,
        panel,
        "about-region-experiences-caption",
        font_size,
    );
    // Shown instead of the lists on a region that grants no
    // `RegionExperiences` (`show_region_experiences_availability`).
    handles.unavailable_note = Some(
        commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    display: Display::None,
                    ..column(Val::Px(0.0))
                },
                Name::new("about-region-experiences:unavailable"),
                ChildOf(panel),
            ))
            .with_child((
                Text::default(),
                Translated::new("about-region-experiences-unavailable"),
                UiFont::Sans.at(font_size),
                text_role(LABEL_COLOR),
                Pickable::IGNORE,
            ))
            .id(),
    );
    let grid = spawn_list_grid(commands, panel, "about-region-experiences:grid");
    handles.grid = Some(grid);
    for (offset, list) in ExperienceList::ALL.into_iter().enumerate() {
        let cell = spawn_list_cell(
            commands,
            grid,
            EXPERIENCE_COLUMN_BASIS,
            EXPERIENCE_COLUMN_MIN_WIDTH,
        );
        spawn_section_label(commands, cell, list.label_key(), font_size);
        spawn_note(commands, cell, list.help_key(), font_size);
        let table = spawn_experience_table(commands, cell, list, font_size);
        if let Some(slot) = handles.viewports.get_mut(list.index()) {
            *slot = Some(table.viewport);
        }
        if let Some(slot) = handles.tables.get_mut(list.index()) {
            *slot = Some(table.root);
        }
        let button_row = spawn_row(commands, cell);
        let _add = spawn_action_button(
            commands,
            button_row,
            list.add_key(),
            AboutRegionAction::AddExperience(list),
            // After the Access tab's four Add buttons (tab indices 2–5),
            // continuing the window's single tab order rather than restarting
            // it.
            6_i32.saturating_add(i32::try_from(offset).unwrap_or(0)),
            true,
            font_size,
        );
    }
    handles
}

/// Spawn one estate experience list's table, bounded to
/// [`EXPERIENCE_LIST_HEIGHT`].
fn spawn_experience_table(
    commands: &mut Commands,
    parent: Entity,
    list: ExperienceList,
    font_size: f32,
) -> BoundedTable {
    let wrapper = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(EXPERIENCE_LIST_HEIGHT),
                // **A height, not a suggestion.** Where the grid wraps, this
                // tab stacks three lists over three wrapped captions in a
                // scrolling column, which can ask for more block space than
                // the panel has — and a flex item's
                // default `flex_shrink: 1` answers that by squeezing whatever
                // has a fixed height. The tables lost almost all of theirs: a
                // header and half a row each. Refusing to shrink puts the
                // overflow where it belongs, on the panel's scrollbar.
                flex_shrink: 0.0,
                ..default()
            },
            ChildOf(parent),
        ))
        .id();
    let table = spawn_table(commands, wrapper, list.spec(), font_size);
    BoundedTable {
        root: table.root,
        viewport: table.viewport,
    }
}

/// The root + viewport handles a table hosts.
struct BoundedTable {
    /// The table root.
    root: Entity,
    /// The virtual-list viewport (carries [`VirtualList`]).
    viewport: Entity,
}

/// Spawn a table bounded to [`LIST_HEIGHT`] under `parent`.
fn spawn_bounded_table(
    commands: &mut Commands,
    parent: Entity,
    spec: &'static TableSpec,
    font_size: f32,
) -> BoundedTable {
    let wrapper = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(LIST_HEIGHT),
                // A height, not a suggestion: the tab panel scrolls when its
                // column runs out of room, but a flex item's default
                // `flex_shrink: 1` squeezes whatever has a fixed height first —
                // at a large font the lists lost every row to the labels above
                // them. Refusing to shrink puts the overflow on the panel's
                // scrollbar instead.
                flex_shrink: 0.0,
                ..default()
            },
            ChildOf(parent),
        ))
        .id();
    let table = spawn_table(commands, wrapper, spec, font_size);
    BoundedTable {
        root: table.root,
        viewport: table.viewport,
    }
}

// ---------------------------------------------------------------------------
// Open.
// ---------------------------------------------------------------------------

/// The [`FloaterKey`] of the window describing the region `identity`.
///
/// The region's own id where the grid sent one, and its handle otherwise (an
/// OpenSim region can answer a handshake before its `RegionInfo2` block is
/// known) — either way, two regions are two subjects.
///
/// Shared with the windows this one opens *on its region*
/// ([`crate::top_objects`]), so a child window is the same instance-per-region
/// its opener is, keyed the same way.
pub(crate) fn region_key(identity: &RegionIdentity) -> FloaterKey {
    if identity.region_id.is_nil() {
        FloaterKey::subject(&format!("handle/{}", identity.region_handle.get()))
    } else {
        FloaterKey::subject(&identity.region_id)
    }
}

/// Open a window on the region the agent is in — that region's window if it is
/// already up — and request fresh region / estate data.
fn open_about_region(
    mut requests: MessageReader<OpenAboutRegion>,
    mut windows: KeyedFloaters,
    mut regions_state: Query<(&mut AboutRegionState, &mut AboutRegionDirty)>,
    regions: Query<&SlRegionIdentity, With<SlCurrentRegion>>,
    mut spawner: Commands,
    mut commands: MessageWriter<SlCommand>,
) {
    if requests.read().last().is_none() {
        return;
    }
    let Some(identity) = regions.iter().next().map(|region| region.0.clone()) else {
        // Nothing to open *on*: this floater's every reply is about the region
        // the agent is in, and there is no such region yet.
        warn!("About Region asked for with no current region");
        return;
    };
    let opened = windows.open(about_region_floater_spec(), region_key(&identity));
    // A fresh open re-asks the grid, whether the window is new or was already
    // up: the estate data is a snapshot, and re-opening is how a resident asks
    // for a newer one.
    commands.write(SlCommand(Command::RequestRegionInfo));
    commands.write(SlCommand(Command::RequestEstateInfo));
    // The lists again, over the `EstateAccess` capability, for the ban
    // details the `setaccess` replies do not carry — the reference reads its
    // Access tab from there. Without the capability the runtime sends nothing
    // and the `setaccess` replies stand.
    commands.write(SlCommand(Command::RequestEstateAccessLists));
    commands.write(SlCommand(Command::RequestEstateCovenant));
    match opened {
        KeyedFloaterOpen::Spawned(handle) => {
            let ui = AboutRegionUi::new(
                handle.title_text,
                build_region_content(&mut spawner, handle.content, FONT_SIZE),
            );
            spawner
                .entity(handle.title_text)
                .insert(Translated::new("about-region-title"));
            // Seeded here rather than after the insert: the components only
            // reach the world when this frame's commands flush, so a window
            // spawned now is not queryable yet.
            let mut state = AboutRegionState {
                region: identity.region_id,
                is_current: true,
                ..AboutRegionState::default()
            };
            let mut dirty = AboutRegionDirty::default();
            restart_region_open(&mut state, &mut dirty);
            spawner.entity(handle.root).insert((
                state,
                dirty,
                ManagersView::default(),
                AllowedView::default(),
                AllowedGroupsView::default(),
                BannedView::default(),
                AboutRegionBuilt::default(),
                ExperiencesView::default(),
                ui,
            ));
        }
        KeyedFloaterOpen::Existing(window) => {
            if let Ok((mut state, mut dirty)) = regions_state.get_mut(window) {
                restart_region_open(&mut state, &mut dirty);
            }
        }
    }
}

/// Close Region / Estate under RLV's `@showloc`: every window the moment the
/// restriction arrives (`RlvUIEnabler::onToggleShowLoc`), and while it holds
/// any window opened by someone who neither owns the region nor manages its
/// estate (`RlvUIEnabler::canViewRegionProperties`, which has no god
/// exception).
fn close_region_under_showloc(
    rules: Option<Res<crate::world_api::rlv::RlvDisplayRules>>,
    identity: Res<SlIdentity>,
    current: Query<&SlRegionIdentity, With<SlCurrentRegion>>,
    windows: Query<Entity, With<AboutRegionState>>,
    mut closes: MessageWriter<crate::floater::FloaterCommand>,
) {
    let Some(rules) = rules else {
        return;
    };
    if rules.can_show_location() {
        return;
    }
    let own = identity.agent_id.map(|agent| agent.uuid());
    let manages = current.single().is_ok_and(|region| {
        region.0.is_estate_manager || (own.is_some() && region.0.owner() == own)
    });
    if !rules.is_changed() && rules.can_view_region_properties(manages) {
        return;
    }
    for window in &windows {
        closes.write(crate::floater::FloaterCommand {
            floater: window,
            op: crate::floater::FloaterOp::CloseNow,
        });
    }
}

/// Reset a window's drafts and access lists for a fresh open, so the replies
/// the open asks for reseed everything.
///
/// Re-opening is how a resident asks for newer data, and it is the one moment
/// that deliberately throws a half-finished form away: dropping the merge base
/// makes the next record seed rather than merge, and [`FieldSeed::All`] lets it
/// rewrite every text field.
fn restart_region_open(state: &mut AboutRegionState, dirty: &mut AboutRegionDirty) {
    state.seeded = None;
    state.shown_fields = None;
    state.estate_seeded = false;
    state.clear_access();
    dirty.mark_all(FieldSeed::All);
}

// ---------------------------------------------------------------------------
// Ingest.
// ---------------------------------------------------------------------------

/// Fold estate info / covenant / access-list / covenant-asset replies into state.
/// Fold estate info / covenant / access-list / covenant-asset replies into the
/// window whose region the agent is in.
///
/// Only that window: every reply here is about the current region and names no
/// region of its own, so a window the agent has walked out of keeps the
/// snapshot it had (see the module header).
fn ingest_about_region_events(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(&mut AboutRegionState, &mut AboutRegionDirty)>,
    mut commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    let mut refetch_access = false;
    for (mut state, mut dirty) in &mut windows {
        if !state.is_current {
            continue;
        }
        for event in &frame {
            match &event.0 {
                SlSessionEvent::EstateInfo(info) => {
                    if !info.estate_owner.is_nil() {
                        request_name(AgentKey::from(info.estate_owner), &mut commands);
                    }
                    // Seed the estate-flags draft from the estate's current flags on
                    // the first reply after an open, preserving bits the UI omits.
                    if !state.estate_seeded {
                        state.estate_draft = info.estate_flags;
                        state.estate_seeded = true;
                        dirty.controls = true;
                    }
                    state.estate = Some((**info).clone());
                    dirty.estate_values = true;
                }
                SlSessionEvent::EstateCovenant(covenant) => {
                    state.covenant_unavailable = false;
                    if let Some(id) = covenant.covenant_id {
                        // Read over the estate's own transfer, as the
                        // reference's `getEstateAsset` does: Second Life's
                        // `ViewerAsset` refuses every notecard, and a covenant
                        // is the estate's to hand out, not an item the agent
                        // holds. Once per covenant: the summary comes again
                        // after every change, and the body already shown (or
                        // being read) is the one it names.
                        let shown = state
                            .covenant
                            .as_ref()
                            .and_then(|previous| previous.covenant_id)
                            == Some(id)
                            && (state.covenant_text.is_some() || state.covenant_pending.is_some());
                        if !shown {
                            state.covenant_text = None;
                            state.covenant_pending = Some(id);
                            commands.write(SlCommand(Command::FetchEstateCovenantAsset));
                        }
                    } else {
                        state.covenant_text = None;
                        state.covenant_pending = None;
                    }
                    if !covenant.estate_owner_id.is_nil() {
                        request_name(AgentKey::from(covenant.estate_owner_id), &mut commands);
                    }
                    state.covenant = Some(covenant.clone());
                    dirty.covenant_values = true;
                }
                SlSessionEvent::EstateAccessList { kind, members, .. } => {
                    if state.access_over_capability {
                        // The reference ignores the payload of a `setaccess`
                        // reply and reads the lists again over the
                        // capability; once per frame however many arrive.
                        refetch_access = true;
                    } else {
                        ingest_access_list(&mut state, *kind, members, &mut commands);
                    }
                }
                SlSessionEvent::EstateAccessLists(lists) => {
                    // Second Life answers a resident without estate rights four
                    // empty lists: that is no list to read the estate from, and
                    // the `setaccess` replies it never sends such a resident are
                    // no loss.
                    let empty = lists.allowed_agents.is_empty()
                        && lists.allowed_groups.is_empty()
                        && lists.banned_agents.is_empty()
                        && lists.managers.is_empty();
                    if empty && !state.can_manage {
                        continue;
                    }
                    state.access_over_capability = true;
                    let mut names: Vec<AgentKey> =
                        lists
                            .managers
                            .iter()
                            .chain(lists.allowed_agents.iter())
                            .copied()
                            .chain(lists.banned_agents.iter().flat_map(|ban| {
                                std::iter::once(ban.agent).chain(ban.banning_agent)
                            }))
                            .collect();
                    names.sort_unstable();
                    names.dedup();
                    if !names.is_empty() {
                        commands.write(SlCommand(Command::RequestAvatarNames(names)));
                    }
                    state.set_access_lists(lists);
                }
                SlSessionEvent::EstateCovenantAssetReceived { data, .. }
                    if state.covenant_pending.is_some() =>
                {
                    state.covenant_pending = None;
                    state.covenant_text = Some(decode_covenant(data));
                    dirty.covenant_values = true;
                }
                // The covenant read is the one transfer that names no item.
                SlSessionEvent::TransferFailed {
                    item: None, status, ..
                } if state.covenant_pending.is_some() => {
                    warn!(?status, "the grid refused the estate covenant's notecard");
                    state.covenant_pending = None;
                    state.covenant_unavailable = true;
                    dirty.covenant_values = true;
                }
                SlSessionEvent::RegionExperiences {
                    allowed,
                    blocked,
                    trusted,
                    default_experience,
                } => {
                    // The reply is the whole of the estate's three lists,
                    // whether it answers the GET or a POST — so it replaces
                    // them, and an optimistic edge the region refused reverts
                    // here rather than standing.
                    //
                    // The default is remembered across a reply that does not
                    // name one, exactly as the reference's `mDefaultExperience`
                    // is: `processResponse` assigns it only under
                    // `content.has("default")`, so an omission says the reply
                    // did not mention the default, not that there is none.
                    if let Some(id) = default_experience {
                        state.default_experience = Some(*id);
                    }
                    state.set_experiences(allowed.clone(), blocked.clone(), trusted.clone());
                }
                SlSessionEvent::ExperienceInfo(infos) => {
                    for info in infos.iter().filter(|info| !info.missing) {
                        let _previous = state.experience_infos.insert(info.public_id, info.clone());
                    }
                }
                SlSessionEvent::ExperienceUpdated(info) if !info.missing => {
                    let _previous = state.experience_infos.insert(info.public_id, info.clone());
                }
                _other => {}
            }
        }
    }
    if refetch_access {
        commands.write(SlCommand(Command::RequestEstateAccessLists));
    }
}

/// Fold one estate access-list reply chunk into its list, resolving names.
fn ingest_access_list(
    state: &mut AboutRegionState,
    kind: EstateAccessKind,
    members: &[Uuid],
    commands: &mut MessageWriter<SlCommand>,
) {
    let list = match kind {
        EstateAccessKind::Managers => AccessList::Managers,
        EstateAccessKind::AllowedAgents => AccessList::Allowed,
        EstateAccessKind::AllowedGroups => AccessList::AllowedGroups,
        EstateAccessKind::BannedAgents => AccessList::Banned,
        _other => return,
    };
    let is_group = list.is_group();
    {
        let (target, revision) = state.list_mut(list);
        for id in members {
            if !target.contains(id) {
                target.push(*id);
            }
        }
        *revision = revision.wrapping_add(1);
    }
    if is_group {
        let groups: Vec<GroupKey> = members.iter().map(|id| GroupKey::from(*id)).collect();
        if !groups.is_empty() {
            commands.write(SlCommand(Command::RequestGroupNames(groups)));
        }
    } else {
        let agents: Vec<AgentKey> = members.iter().map(|id| AgentKey::from(*id)).collect();
        if !agents.is_empty() {
            commands.write(SlCommand(Command::RequestAvatarNames(agents)));
        }
    }
}

/// Decode the covenant notecard's body (empty on error), by the same rule a
/// dropped covenant is read by ([`estate_prompts::read_covenant`]).
fn decode_covenant(data: &[u8]) -> String {
    estate_prompts::read_covenant(data).unwrap_or_else(|_notice| {
        warn!("failed to decode the covenant notecard");
        String::new()
    })
}

/// Request a single agent's display name.
fn request_name(agent: AgentKey, commands: &mut MessageWriter<SlCommand>) {
    commands.write(SlCommand(Command::RequestAvatarNames(vec![agent])));
}

// ---------------------------------------------------------------------------
// Region-change refresh + draft seeding.
// ---------------------------------------------------------------------------

/// Keep each window's snapshot, rights and drafts in step with the region it is
/// about — and freeze the ones the agent has left.
///
/// A window is **current** while its region is the one the agent is in. That
/// window takes the live record (a `RegionHandshake`, a `RegionInfo` reply, a
/// teleport) and folds it into its drafts; every other window keeps the last
/// snapshot it had and loses its write rights, because every write this floater
/// makes goes out on the current circuit and would land on the wrong region.
///
/// # Folded in, not re-seeded
///
/// The record is **merged** rather than assigned. A `RegionInfo` arrives unasked
/// whenever any estate manager in the region saves, and re-seeding from it threw
/// away every box the person at this keyboard had ticked and every number they
/// had typed and not yet applied. Worse than it sounds, because
/// `SlRegionIdentity` and `SlRegionLimits` are **inserted** rather than mutated
/// (`sl-client-bevy`'s world layer) and an insert marks a component changed in
/// Bevy whether or not anything in it moved — so a `RegionInfo` reporting
/// nothing new wiped the form too.
#[expect(
    clippy::type_complexity,
    reason = "the region query needs the identity plus the optional limits with change detection"
)]
fn refresh_on_region(
    mut windows: Query<(&mut AboutRegionState, &mut AboutRegionDirty)>,
    regions: Query<(Ref<SlRegionIdentity>, Option<Ref<SlRegionLimits>>), With<SlCurrentRegion>>,
    agent: AgentRights,
    mut commands: MessageWriter<SlCommand>,
) {
    // A god grant moves the owner-only rights without any region record
    // arriving, so it counts as a change of its own.
    let god_changed = agent
        .god_level
        .as_ref()
        .is_some_and(DetectChanges::is_changed);
    let current = regions.iter().next();
    let current_region = current
        .as_ref()
        .map(|(identity, _limits)| identity.0.region_id);
    for (mut state, mut dirty) in &mut windows {
        let is_current = current_region == Some(state.region);
        if state.is_current != is_current {
            state.is_current = is_current;
            if !is_current {
                state.can_manage = false;
                state.owner_or_god = false;
            }
            // Re-arm the experiences GET: a window walked back into asks again,
            // since the lists may have moved while it was frozen.
            state.experiences_requested = false;
            // Walking out of a region and back in is not a fresh open: the
            // drafts are still this manager's, so the rights repaint must not
            // rewrite a field they had typed in.
            dirty.mark_all(FieldSeed::Unedited);
        }
        if !is_current {
            continue;
        }
        let Some((identity, limits)) = current.as_ref() else {
            continue;
        };
        let changed = identity.is_changed()
            || limits.as_ref().is_some_and(|limits| limits.is_changed())
            || god_changed;
        if !changed && state.seeded.is_some() {
            continue;
        }
        state.identity = Some(identity.0.clone());
        state.can_manage = identity.0.is_estate_manager;
        state.owner_or_god = agent.owns_or_rules(&identity.0);
        // `FieldSeed::All` only where there was no form to protect: the first
        // record a window ever reads, and the one a re-open asked for.
        let seed = if state.seeded.is_some() {
            FieldSeed::Unedited
        } else {
            FieldSeed::All
        };
        state.merge_region(RegionBases::read(identity, limits.as_deref()));
        if !identity.0.sim_owner.is_nil() {
            request_name(AgentKey::from(identity.0.sim_owner), &mut commands);
        }
        // Marked whatever the merge decided: the read-only panels show the
        // snapshot, which moved even when no draft field did, and the rights may
        // have changed with it.
        dirty.mark_all(seed);
    }
}

/// Who the agent is, for the rights only a region's owner or a god has: its id
/// and its god level, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct AgentRights<'w> {
    /// The agent's identity, for its id.
    identity: Option<Res<'w, SlIdentity>>,
    /// The god level the simulator last granted.
    god_level: Option<Res<'w, AgentGodLevel>>,
}

impl AgentRights<'_> {
    /// Whether the agent owns `region` or is a god — the reference's
    /// `owner_or_god` (`gAgent.isGodlike() || region->getOwner() ==
    /// gAgent.getID()`).
    fn owns_or_rules(&self, region: &RegionIdentity) -> bool {
        let is_god = self.god_level.as_ref().is_some_and(|level| level.0 > 0);
        let is_owner = !region.sim_owner.is_nil()
            && self
                .identity
                .as_ref()
                .and_then(|identity| identity.agent_id)
                .is_some_and(|agent| agent == AgentKey::from(region.sim_owner));
        is_god || is_owner
    }
}

/// The region flags to seed a draft from, newest source first.
///
/// `SlRegionIdentity` is written **only** by a `RegionHandshake`, which arrives
/// once on entry. `SlRegionLimits` is written by every `RegionInfo` — including
/// the one a simulator pushes to the whole region when another estate manager
/// saves — and it carries the same `RegionFlags` bitfield. Seeding the flag
/// checkboxes from the identity therefore re-read a record frozen at entry, and
/// since `SetRegionInfo` sends the **whole** form, Apply re-asserted those stale
/// flags and reverted the other manager's change
/// ([[viewer-floaters-never-reread-after-a-push]]).
fn region_flags_for_draft(
    identity: &SlRegionIdentity,
    limits: Option<&SlRegionLimits>,
) -> RegionFlags {
    freshest_region_flags(identity.0.flags(), limits.map(|limits| limits.0.flags()))
}

/// The precedence [`region_flags_for_draft`] applies, without the components
/// wrapped around it: the `RegionInfo`'s bits when there are any, else the
/// handshake's.
const fn freshest_region_flags(
    handshake: RegionFlags,
    region_info: Option<RegionFlags>,
) -> RegionFlags {
    match region_info {
        Some(bits) => bits,
        None => handshake,
    }
}

/// Build the region-settings draft from the live region identity and limits.
fn seed_draft(identity: &SlRegionIdentity, limits: Option<&SlRegionLimits>) -> RegionInfoUpdate {
    let flags = region_flags_for_draft(identity, limits);
    RegionInfoUpdate {
        block_terraform: flags.contains(RegionFlags::BLOCK_TERRAFORM),
        block_fly: flags.contains(RegionFlags::BLOCK_FLY),
        allow_damage: flags.contains(RegionFlags::ALLOW_DAMAGE),
        allow_land_resell: !flags.contains(RegionFlags::BLOCK_LAND_RESELL),
        restrict_pushobject: flags.contains(RegionFlags::RESTRICT_PUSHOBJECT),
        allow_parcel_changes: flags.contains(RegionFlags::ALLOW_PARCEL_CHANGES),
        agent_limit: limits.map_or(40, |limits| {
            i32::try_from(limits.0.max_agents).unwrap_or(40)
        }),
        object_bonus: limits.map_or(1.0, |limits| limits.0.object_bonus_factor),
        // Same reason as the flags: the handshake's maturity is the one it had
        // at entry, and a `RegionInfo` carries the current one.
        maturity: limits.map_or(identity.0.maturity, |limits| limits.0.maturity),
        block_fly_over: flags.contains(RegionFlags::BLOCK_FLYOVER),
        block_parcel_search: flags.contains(RegionFlags::BLOCK_PARCEL_SEARCH),
    }
}

/// Build the region-debug draft from the live region flags.
fn seed_debug_draft(
    identity: &SlRegionIdentity,
    limits: Option<&SlRegionLimits>,
) -> RegionDebugUpdate {
    let flags = region_flags_for_draft(identity, limits);
    RegionDebugUpdate {
        disable_scripts: flags.contains(RegionFlags::SKIP_SCRIPTS),
        disable_collisions: flags.contains(RegionFlags::SKIP_COLLISIONS),
        disable_physics: flags.contains(RegionFlags::SKIP_PHYSICS),
    }
}

/// Build the region-terrain draft from the live region terrain composition and
/// limits.
fn seed_terrain_draft(
    identity: &SlRegionIdentity,
    limits: Option<&SlRegionLimits>,
) -> RegionTerrainUpdate {
    let terrain = identity.0.terrain;
    let sun_hour = limits.map_or(0.0, |limits| limits.0.sun_hour.max(0.0));
    RegionTerrainUpdate {
        water_height: limits.map_or(identity.0.water_height, |limits| limits.0.water_height),
        terrain_raise_limit: limits.map_or(4.0, |limits| limits.0.terrain_raise_limit),
        terrain_lower_limit: limits.map_or(-4.0, |limits| limits.0.terrain_lower_limit),
        use_estate_sun: limits.is_none_or(|limits| limits.0.use_estate_sun),
        fixed_sun: false,
        sun_hour,
        // Nil detail slots render as the standard Linden textures, so show and
        // round-trip those rather than a bare nil id.
        detail_textures: terrain.detail_textures_or_default(),
        start_heights: terrain.start_heights,
        height_ranges: terrain.height_ranges,
    }
}

/// Mark the estate / covenant values dirty when a name cache changes (so a newly
/// resolved owner / manager name lands in place).
/// Mark each window's estate / covenant values dirty when a name cache changes
/// (so a newly resolved owner / manager name lands in place).
fn refresh_on_names(
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut built: Local<NameRevisions>,
    mut windows: Query<&mut AboutRegionDirty>,
) {
    if !built.advance(NameRevisions::read(&avatars, &groups)) {
        return;
    }
    for mut dirty in &mut windows {
        dirty.region_values = true;
        dirty.estate_values = true;
        dirty.covenant_values = true;
    }
}

// ---------------------------------------------------------------------------
// Seed edit fields / combo.
// ---------------------------------------------------------------------------

/// Seed each window's region and terrain edit fields, maturity combo and
/// terrain texture-swatch labels from its drafts.
///
/// [`FieldSeed::All`] on a fresh open, [`FieldSeed::Unedited`] after a record
/// arrived and moved the drafts under the manager. In the second mode a text
/// field is only rewritten if it still reads exactly what was last seeded into
/// it, so a number typed and not yet applied is never overwritten by another
/// manager's save landing mid-edit.
///
/// The combo and the swatches need no such guard: a pick writes straight into
/// the draft ([`apply_combo_edits`], [`apply_texture_edits`]), so the merge sees
/// it and keeps it, and re-seeding from the draft writes the pick back.
fn seed_edit_fields(
    mut windows: Query<(&mut AboutRegionDirty, &AboutRegionUi, &mut AboutRegionState)>,
    mut fields: Query<&mut EditableText>,
    mut combos: Query<&mut ComboSelection>,
    mut swatches: Query<&mut TextureSwatchValue>,
) {
    for (mut dirty, ui, mut state) in &mut windows {
        let mode = dirty.seed_fields;
        if mode == FieldSeed::None {
            continue;
        }
        dirty.seed_fields = FieldSeed::None;
        let wanted = RegionFieldText::from_drafts(&state.draft, &state.terrain_draft);
        // What the previous pass wrote, against which a field that has been
        // typed in no longer reads.
        let shown = mode.previous(state.shown_fields.as_ref()).cloned();
        // What each field is left having been *given*: the value this pass wrote,
        // or the one the previous pass wrote where it declined to write at all.
        let mut left = wanted.clone();
        // Each row carries its own slot in `left`, so there is no index to keep
        // in step with the field order.
        let rows: [(Option<Entity>, &str, Option<&str>, &mut String); 5] = [
            (
                ui.region.agent_limit_field,
                &wanted.agent_limit,
                shown.as_ref().map(|shown| shown.agent_limit.as_str()),
                &mut left.agent_limit,
            ),
            (
                ui.region.object_bonus_field,
                &wanted.object_bonus,
                shown.as_ref().map(|shown| shown.object_bonus.as_str()),
                &mut left.object_bonus,
            ),
            (
                ui.terrain.water_field,
                &wanted.water_height,
                shown.as_ref().map(|shown| shown.water_height.as_str()),
                &mut left.water_height,
            ),
            (
                ui.terrain.raise_field,
                &wanted.raise_limit,
                shown.as_ref().map(|shown| shown.raise_limit.as_str()),
                &mut left.raise_limit,
            ),
            (
                ui.terrain.lower_field,
                &wanted.lower_limit,
                shown.as_ref().map(|shown| shown.lower_limit.as_str()),
                &mut left.lower_limit,
            ),
        ];
        for (field, want, previous, slot) in rows {
            seed_one_field(&mut fields, field, want, previous, slot);
        }
        // The eight per-corner band fields, which are arrays rather than named
        // rows and so are walked by slot.
        seed_band_fields(
            &mut fields,
            &ui.terrain.start_fields,
            &wanted.start_heights,
            shown.as_ref().map(|shown| &shown.start_heights),
            &mut left.start_heights,
        );
        seed_band_fields(
            &mut fields,
            &ui.terrain.range_fields,
            &wanted.height_ranges,
            shown.as_ref().map(|shown| &shown.height_ranges),
            &mut left.height_ranges,
        );
        state.shown_fields = Some(left);
        set_combo(
            &mut combos,
            ui.region.maturity_combo,
            maturity_index(state.draft.maturity),
        );
        for (node, texture) in ui
            .terrain
            .textures
            .iter()
            .zip(state.terrain_draft.detail_textures.iter())
        {
            set_swatch(&mut swatches, *node, *texture);
        }
    }
}

/// Seed one array of four per-corner terrain band fields, slot by slot.
fn seed_band_fields(
    fields: &mut Query<&mut EditableText>,
    slots: &[Option<Entity>; 4],
    wanted: &[String; 4],
    shown: Option<&[String; 4]>,
    left: &mut [String; 4],
) {
    for (index, (slot, want)) in slots.iter().zip(wanted.iter()).enumerate() {
        let previous = shown.and_then(|shown| shown.get(index)).map(String::as_str);
        let Some(left) = left.get_mut(index) else {
            continue;
        };
        seed_one_field(fields, *slot, want, previous, left);
    }
}

/// Set a terrain swatch's texture in place (only on change), so the thumbnail
/// systems re-paint it. Writing on every seed with the same value would refire
/// the `Changed` filter needlessly, so guard on the current value.
fn set_swatch(swatches: &mut Query<&mut TextureSwatchValue>, node: Option<Entity>, texture: Uuid) {
    if let Some(node) = node
        && let Ok(mut swatch) = swatches.get_mut(node)
        && swatch.0 != TextureKey::from(texture)
    {
        swatch.0 = TextureKey::from(texture);
    }
}

// ---------------------------------------------------------------------------
// Control enable.
// ---------------------------------------------------------------------------

/// The controls an enable pass greys, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the write buttons, the
/// edit-gated nodes, which already carry the disabled marker, and the checkboxes
/// whose glyph follows the gate.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct RegionEnableGates<'w, 's> {
    /// The buttons that write to the region.
    write_buttons: Query<'w, 's, Entity, With<WriteButton>>,
    /// The terrain buttons only the region's owner or a god may press.
    owner_only: Query<'w, 's, Entity, With<OwnerOnlyButton>>,
    /// The nodes an edit gate greys.
    gated: Query<'w, 's, Entity, With<EditGate>>,
    /// Which of them already carry the disabled marker.
    disabled: Query<'w, 's, (), With<InteractionDisabled>>,
    /// Which of them only the `DispatchRegionInfo` capability can save.
    needs_dispatch: Query<'w, 's, (), With<NeedsDispatch>>,
    /// Whether the region grants that capability.
    dispatch: Res<'w, RegionDispatchSupport>,
    /// The checkboxes whose tick follows the region's own state.
    checks: Query<'w, 's, (Entity, &'static AboutRegionCheck, Has<Checked>)>,
}

/// The name sources an access row is resolved through, bundled as one plain
/// borrow struct: the avatar mirror, the group roster, and the name revisions
/// that say whether either moved.
#[derive(Clone, Copy)]
struct AccessNames<'a> {
    /// The avatar mirror, for a resident row's name.
    avatars: &'a AvatarState,
    /// The group roster, for a group row's name.
    groups: &'a GroupsModel,
    /// The revisions that say whether either moved since the last build.
    names: NameRevisions,
    /// For the banned-residents list: who banned whom and when, and the word
    /// for a detail the grid did not say.
    bans: Option<(&'a BTreeMap<Uuid, EstateBan>, &'a str)>,
}

/// What an About Region action reads besides its window — the edit fields, the
/// current region and the stores the terrain Apply checks — bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RegionActionInputs<'w, 's> {
    /// The text fields Apply reads.
    fields: Query<'w, 's, &'static EditableText>,
    /// The current region, which an action applies to.
    regions: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// The stores the terrain Apply checks its textures and materials against.
    checks: TerrainChecks<'w>,
}

/// The four pickers and two reports an About Region action opens, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct RegionActionOut<'w> {
    /// The wire, for the estate / region commands.
    sl_commands: MessageWriter<'w, SlCommand>,
    /// The avatar picker (estate managers, the access lists).
    pickers: MessageWriter<'w, OpenAvatarPicker>,
    /// The group picker (the allowed-group list).
    group_pickers: MessageWriter<'w, OpenGroupPicker>,
    /// The experience picker (the allowed / blocked experiences).
    experience_pickers: MessageWriter<'w, OpenExperiencePicker>,
    /// The telehub floater.
    telehubs: MessageWriter<'w, OpenTelehub>,
    /// The top-objects report.
    reports: MessageWriter<'w, OpenTopObjects>,
    /// The notice an Apply raises when it changes the region's rating.
    notifications: MessageWriter<'w, ShowNotification>,
    /// The Terrain tab's checked, confirmed and file-backed actions.
    terrain: MessageWriter<'w, RegionTerrainRequest>,
    /// The actions that prompt first: Reset covenant, Message region.
    prompts: MessageWriter<'w, RegionPromptRequest>,
}

/// Grey each window's write buttons and every editable control to follow the
/// agent's estate rights **in that window's region**, and repaint its checkbox
/// glyphs.
///
/// The controls are found by walking up from each one to the window it lives in
/// ([`host_floater`]): two windows can disagree — one on the region the agent
/// manages and is standing in, one frozen on the region behind them — and a
/// sweep would give both the last window's answer.
///
/// # Greyed, not gone
///
/// A write button used to **hide** where the agent could not manage the
/// estate. That reads as a viewer that does not have the feature rather than as
/// a permission the person lacks — and it hid the difference between "you may
/// not do this here" and "nobody built it yet", which is the question someone
/// looking for an Add button is actually asking. The reference greys the whole
/// Access panel for a non-manager (`setCtrlsEnabled(false)`) and leaves every
/// control where it is; so does this, through the same [`InteractionDisabled`]
/// the gated controls take.
fn update_control_enable(
    mut windows: Query<(Entity, &mut AboutRegionDirty, &AboutRegionState)>,
    gates: RegionEnableGates,
    host: FloaterHost,
    mut commands: Commands,
) {
    let RegionEnableGates {
        write_buttons,
        owner_only,
        gated,
        disabled,
        needs_dispatch,
        dispatch,
        checks,
    } = gates;
    // The windows repainting this frame, and what each one allows: estate
    // management, and the owner-only terrain actions.
    let mut repainting: Vec<(Entity, bool, bool)> = Vec::new();
    for (window, mut dirty, state) in &mut windows {
        if !dirty.controls {
            continue;
        }
        dirty.controls = false;
        repainting.push((window, state.can_manage, state.owner_or_god));
    }
    if repainting.is_empty() {
        return;
    }
    let rights = |entity: Entity| {
        let hosting = host.of(entity)?;
        repainting
            .iter()
            .find_map(|(window, can_manage, owner_or_god)| {
                (*window == hosting).then_some((*can_manage, *owner_or_god))
            })
    };
    let mut set_enabled = |entity: Entity, enabled: bool| {
        let is_disabled = disabled.contains(entity);
        if enabled && is_disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !is_disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    };
    for entity in write_buttons.iter().chain(gated.iter()) {
        let Some((can_manage, _owner_or_god)) = rights(entity) else {
            continue;
        };
        set_enabled(
            entity,
            can_manage && (dispatch.supported || !needs_dispatch.contains(entity)),
        );
    }
    for entity in &owner_only {
        let Some((_can_manage, owner_or_god)) = rights(entity) else {
            continue;
        };
        set_enabled(entity, owner_or_god);
    }
    // The marker above is the whole of it now: `.sk-button:disabled .sk-text`
    // greys the caption, so nothing here walks a button's children to repaint
    // them. (`InteractionDisabled` is advisory — it stops this window's own
    // observer and paints nothing — which is why the colours used to be
    // written beside it.)
    for (entity, check, is_ticked) in &checks {
        let Some(hosting) = host.of(entity) else {
            continue;
        };
        if !repainting.iter().any(|(window, ..)| *window == hosting) {
            continue;
        }
        let Ok((_window, _dirty, state)) = windows.get(hosting) else {
            continue;
        };
        set_check_marker(&mut commands, entity, is_ticked, check.kind.checked(state));
    }
}

// ---------------------------------------------------------------------------
// Value refreshes.
// ---------------------------------------------------------------------------

/// Refresh the Region tab's read-only identity values in place.
/// Refresh each window's Region tab read-only identity values in place, from
/// **its** region snapshot rather than the live one.
fn update_region_tab(
    mut windows: Query<(&mut AboutRegionDirty, &AboutRegionUi, &AboutRegionState)>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut links: Query<&mut NameLink>,
    mut commands: Commands,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.region_values {
            continue;
        }
        dirty.region_values = false;
        let region = state.identity.as_ref();
        // The title carries the region's name (a plain string, not a Fluent
        // key): two windows on two regions are otherwise identical strips.
        if let Some(name) = region
            .and_then(|region| region.sim_name.as_ref())
            .map(RegionName::to_string)
            && let Ok((mut title, _color)) = texts.get_mut(ui.title_text)
        {
            name.clone_into(&mut title.0);
            commands.entity(ui.title_text).remove::<Translated>();
        }
        let handles = &ui.region;
        set_value_node(&mut texts, handles.name, &region_name(region, &translator));
        set_value_node(
            &mut texts,
            handles.region_type,
            &product_text(region.map(|region| region.product), &translator),
        );
        let owner = region.and_then(|region| region.owner()).map(AgentKey::from);
        set_name_link(
            &mut links,
            handles.owner,
            NameTarget::from_option(region.is_some(), owner),
        );
        set_value_node(
            &mut texts,
            handles.grid_position,
            &region.map_or_else(
                || translator.get("about-region-loading"),
                |region| {
                    format!(
                        "{}, {}",
                        region.grid_coordinates.x(),
                        region.grid_coordinates.y()
                    )
                },
            ),
        );
    }
}

/// Refresh the Debug tab's read-only region name in place.
/// Refresh each window's Debug tab read-only region name in place.
fn update_debug_tab(
    mut windows: Query<(&mut AboutRegionDirty, &AboutRegionUi, &AboutRegionState)>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.debug_values {
            continue;
        }
        dirty.debug_values = false;
        let region = state.identity.as_ref();
        set_value_node(&mut texts, ui.debug.name, &region_name(region, &translator));
    }
}

/// Refresh the Terrain tab's region name in place (its fields and swatches are
/// seeded from the terrain draft by [`seed_edit_fields`]).
/// Refresh each window's Terrain tab region name in place (its fields and
/// swatches are seeded from the terrain draft by [`seed_edit_fields`]).
fn update_terrain_tab(
    mut windows: Query<(&mut AboutRegionDirty, &AboutRegionUi, &AboutRegionState)>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.terrain_values {
            continue;
        }
        dirty.terrain_values = false;
        let identity = state.identity.as_ref();
        set_value_node(
            &mut texts,
            ui.terrain.name,
            &region_name(identity, &translator),
        );
    }
}

/// Refresh the Estate tab's read-only values in place.
/// Refresh each window's Estate tab read-only values in place.
fn update_estate_tab(
    mut windows: Query<(&mut AboutRegionDirty, &AboutRegionUi, &AboutRegionState)>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut links: Query<&mut NameLink>,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.estate_values {
            continue;
        }
        dirty.estate_values = false;
        let handles = &ui.estate;
        let loading = translator.get("about-region-loading");
        // The `getinfo` reply ([`EstateInfo`]) needs estate-manager rights, so a
        // plain resident never receives it; fall back to the covenant reply
        // (`EstateCovenantReply`), which carries the estate name and owner too.
        let estate_name = state
            .estate
            .as_ref()
            .map(|estate| estate.estate_name.clone())
            .or_else(|| {
                state
                    .covenant
                    .as_ref()
                    .map(|covenant| covenant.estate_name.clone())
            });
        // A nil owner id (Aditi's covenant reply for some estates) maps to no link.
        let estate_owner = state
            .estate
            .as_ref()
            .map(|estate| estate.estate_owner)
            .or_else(|| {
                state
                    .covenant
                    .as_ref()
                    .map(|covenant| covenant.estate_owner_id)
            })
            .filter(|id| !id.is_nil())
            .map(AgentKey::from);
        set_value_node(
            &mut texts,
            handles.name,
            &estate_name.unwrap_or_else(|| loading.clone()),
        );
        // A known estate (either reply arrived) resolves to the owner or `(none)`;
        // before any reply it is `(loading)`.
        let estate_known = state.estate.is_some() || state.covenant.is_some();
        set_name_link(
            &mut links,
            handles.owner,
            NameTarget::from_option(estate_known, estate_owner),
        );
        // The abuse email only comes from `getinfo`; show `(none)` once we know the
        // estate but got no email, and only `(loading)` before any estate reply.
        let none = translator.get("about-region-none");
        let abuse_email = match &state.estate {
            Some(estate) if !estate.abuse_email.is_empty() => estate.abuse_email.clone(),
            Some(_estate) => none.clone(),
            None if state.covenant.is_some() => none,
            None => loading.clone(),
        };
        set_value_node(&mut texts, handles.abuse_email, &abuse_email);
    }
}

/// Refresh the Covenant tab's read-only values in place.
/// Refresh each window's Covenant tab read-only values in place.
fn update_covenant_tab(
    mut windows: Query<(&mut AboutRegionDirty, &AboutRegionUi, &AboutRegionState)>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut links: Query<&mut NameLink>,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.covenant_values {
            continue;
        }
        dirty.covenant_values = false;
        let handles = &ui.covenant;
        let region = state.identity.as_ref();
        if let Some(covenant) = &state.covenant {
            set_value_node(&mut texts, handles.estate, &covenant.estate_name);
            let owner = (!covenant.estate_owner_id.is_nil())
                .then(|| AgentKey::from(covenant.estate_owner_id));
            set_value_node(
                &mut texts,
                handles.timestamp,
                &format_unix_date(i64::from(covenant.covenant_timestamp)),
            );
            set_name_link(
                &mut links,
                handles.estate_owner,
                NameTarget::from_option(true, owner),
            );
        } else {
            set_name_link::<AgentKey>(&mut links, handles.estate_owner, NameTarget::Loading);
        }
        set_value_node(&mut texts, handles.text, &covenant_body(state, &translator));
        set_value_node(
            &mut texts,
            handles.region,
            &region_name(region, &translator),
        );
        set_value_node(
            &mut texts,
            handles.region_type,
            &product_text(region.map(|region| region.product), &translator),
        );
        set_value_node(
            &mut texts,
            handles.region_rating,
            &maturity_text(region.map(|region| region.maturity), &translator),
        );
        let flags = region.map(RegionIdentity::flags);
        set_value_node(&mut texts, handles.resale, &resale_text(flags, &translator));
        set_value_node(
            &mut texts,
            handles.subdivide,
            &subdivide_text(flags, &translator),
        );
    }
}

// ---------------------------------------------------------------------------
// Access-list views + tables.
// ---------------------------------------------------------------------------

/// Rebuild the estate-managers view when the list or the name cache changes.
/// Rebuild each window's estate-managers view when its list or the name cache changes.
fn sync_managers_view(
    mut windows: Query<(
        &AboutRegionState,
        &mut ManagersView,
        &mut AboutRegionBuilt,
        &AboutRegionUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut lists: Query<&mut VirtualList>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    for (state, mut view, mut built, ui) in &mut windows {
        let Some(rows) = resolved_access_rows(
            AccessList::Managers,
            state.managers_revision,
            &state.managers,
            &view.rows,
            &mut built.managers,
            AccessNames {
                avatars: &avatars,
                groups: &groups,
                names,
                bans: None,
            },
        ) else {
            continue;
        };
        view.rows = rows;
        set_item_count(&mut lists, ui.access.managers_viewport, view.rows.len());
    }
}

/// Rebuild the allowed-residents view.
/// Rebuild each window's allowed-residents view.
fn sync_allowed_view(
    mut windows: Query<(
        &AboutRegionState,
        &mut AllowedView,
        &mut AboutRegionBuilt,
        &AboutRegionUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut lists: Query<&mut VirtualList>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    for (state, mut view, mut built, ui) in &mut windows {
        let Some(rows) = resolved_access_rows(
            AccessList::Allowed,
            state.allowed_revision,
            &state.allowed,
            &view.rows,
            &mut built.allowed,
            AccessNames {
                avatars: &avatars,
                groups: &groups,
                names,
                bans: None,
            },
        ) else {
            continue;
        };
        view.rows = rows;
        set_item_count(&mut lists, ui.access.allowed_viewport, view.rows.len());
    }
}

/// Rebuild each window's allowed-groups view, asking the grid for the name of
/// any listed group the membership cache cannot name.
///
/// Only the three agent lists get their names for free (the avatar name cache
/// resolves anyone). A group the agent is **not a member of** is nameless here
/// until something asks — and the estate's allowed groups are exactly the
/// groups a manager need not have joined, now that the picker can name one by
/// search. Asked only when the *list* moved, not whenever a name lands, so a
/// group the grid will not name cannot turn into a re-request loop.
fn sync_allowed_groups_view(
    mut windows: Query<(
        &AboutRegionState,
        &mut AllowedGroupsView,
        &mut AboutRegionBuilt,
        &AboutRegionUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut lists: Query<&mut VirtualList>,
    mut commands: MessageWriter<SlCommand>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    for (state, mut view, mut built, ui) in &mut windows {
        // Read before the resolve records it: the ask is owed to a moved
        // *list*, and a name landing must not re-ask for the ones the grid has
        // already declined to answer.
        if built.allowed_groups.revision() != state.allowed_groups_revision {
            let unknown: Vec<GroupKey> = state
                .allowed_groups
                .iter()
                .map(|id| GroupKey::from(*id))
                .filter(|group| groups.group_name(*group).is_none())
                .collect();
            if !unknown.is_empty() {
                commands.write(SlCommand(Command::RequestGroupNames(unknown)));
            }
        }
        let Some(rows) = resolved_access_rows(
            AccessList::AllowedGroups,
            state.allowed_groups_revision,
            &state.allowed_groups,
            &view.rows,
            &mut built.allowed_groups,
            AccessNames {
                avatars: &avatars,
                groups: &groups,
                names,
                bans: None,
            },
        ) else {
            continue;
        };
        view.rows = rows;
        set_item_count(
            &mut lists,
            ui.access.allowed_groups_viewport,
            view.rows.len(),
        );
    }
}

/// Rebuild the banned-residents view.
/// Rebuild each window's banned-residents view.
fn sync_banned_view(
    mut windows: Query<(
        &AboutRegionState,
        &mut BannedView,
        &mut AboutRegionBuilt,
        &AboutRegionUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    translator: Translator,
    mut lists: Query<&mut VirtualList>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    let unknown = translator.get("about-region-ban-unknown");
    for (state, mut view, mut built, ui) in &mut windows {
        // The "n/a" a ban's unknown details read is the locale's.
        if translator.changed() {
            built.banned = ViewBuilt::default();
        }
        let Some(rows) = resolved_access_rows(
            AccessList::Banned,
            state.banned_revision,
            &state.banned,
            &view.rows,
            &mut built.banned,
            AccessNames {
                avatars: &avatars,
                groups: &groups,
                names,
                bans: Some((&state.ban_details, &unknown)),
            },
        ) else {
            continue;
        };
        view.rows = rows;
        set_item_count(&mut lists, ui.access.banned_viewport, view.rows.len());
    }
}

/// One access list's rows, resolved — or `None` when the view already shows them.
///
/// Two gates. The name caches' **own revisions** decide whether the names are
/// worth resolving again; `Res<AvatarState>::is_changed()` would not, since an
/// avatar walking past sets it (see [`crate::name_revisions`]). Then the
/// resolved rows are compared with what the view shows, so a name that did
/// resolve re-binds this list only when it belongs to somebody in it — and most
/// names belong to nobody in it.
fn resolved_access_rows(
    list: AccessList,
    revision: u64,
    ids: &[Uuid],
    current: &[AccessRowData],
    built: &mut ViewBuilt,
    sources: AccessNames<'_>,
) -> Option<Vec<AccessRowData>> {
    let AccessNames {
        avatars,
        groups,
        names,
        bans,
    } = sources;
    if !built.due(revision, names) {
        return None;
    }
    let rows: Vec<AccessRowData> = ids
        .iter()
        .map(|id| AccessRowData {
            name: if list.is_group() {
                groups
                    .group_name(GroupKey::from(*id))
                    .map_or_else(|| format!("({id})"), str::to_owned)
            } else {
                avatars.label_text(AgentKey::from(*id))
            },
            id: *id,
            ban: bans.map(|(details, unknown)| ban_row(details.get(id), unknown, avatars)),
        })
        .collect();
    (rows != current).then_some(rows)
}

/// A ban's detail cells: the dates as the grid wrote them, cut to the minute
/// as the reference cuts them (`substr(0, 16)`), the banner by name, and
/// `unknown` for what the grid did not say — every cell of a ban read off a
/// `setaccess` reply, which carries none.
fn ban_row(ban: Option<&EstateBan>, unknown: &str, avatars: &AvatarState) -> BanRow {
    let date = |text: Option<&String>| {
        text.map_or_else(
            || unknown.to_owned(),
            |text| text.chars().take(16).collect(),
        )
    };
    BanRow {
        last_login: date(ban.and_then(|ban| ban.last_login_date.as_ref())),
        ban_date: date(ban.and_then(|ban| ban.ban_date.as_ref())),
        banned_by: ban
            .and_then(|ban| ban.banning_agent)
            .map_or_else(|| unknown.to_owned(), |agent| avatars.label_text(agent)),
    }
}

/// Point a virtual list at a row count.
fn set_item_count(lists: &mut Query<&mut VirtualList>, viewport: Option<Entity>, count: usize) {
    if let Some(viewport) = viewport
        && let Ok(mut list) = lists.get_mut(viewport)
    {
        list.item_count = count;
    }
}

/// Build each newly-pooled access row's cells + Remove button once, in
/// whichever window's list it was pooled into.
fn populate_access_rows(
    mut commands: Commands,
    windows: Query<&AboutRegionUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        let parent = child_of.parent();
        for ui in &windows {
            let access = &ui.access;
            let matched = [
                (
                    access.managers_viewport,
                    access.managers_table,
                    &MANAGERS_TABLE,
                    AccessList::Managers,
                ),
                (
                    access.allowed_viewport,
                    access.allowed_table,
                    &ALLOWED_TABLE,
                    AccessList::Allowed,
                ),
                (
                    access.allowed_groups_viewport,
                    access.allowed_groups_table,
                    &ALLOWED_GROUPS_TABLE,
                    AccessList::AllowedGroups,
                ),
                (
                    access.banned_viewport,
                    access.banned_table,
                    &BANNED_TABLE,
                    AccessList::Banned,
                ),
            ]
            .into_iter()
            .find(|(viewport, _table, _spec, _list)| *viewport == Some(parent));
            let Some((_viewport, Some(table), spec, list)) = matched else {
                continue;
            };
            let cells = spawn_table_row(&mut commands, row_entity, table, spec);
            if let Some(custom) = cells.cell(remove_column(list)) {
                spawn_remove_button(&mut commands, custom, list, row_entity);
            }
            break;
        }
    }
}

/// Every window's four access-list views, state and handles — the row binder's
/// read of the windows, named because the tuple is past the point of reading
/// well inline.
type RegionBindWindows<'world, 'state> = Query<
    'world,
    'state,
    (
        Entity,
        Ref<'static, ManagersView>,
        Ref<'static, AllowedView>,
        Ref<'static, AllowedGroupsView>,
        Ref<'static, BannedView>,
        Ref<'static, AboutRegionState>,
        &'static AboutRegionUi,
    ),
>;

/// Bind each pooled access row to its window's resolved name, and reveal that
/// window's Remove buttons only when the agent may manage its estate.
fn bind_access_rows(
    windows: RegionBindWindows,
    rows: Query<(Ref<VirtualRow>, &ChildOf, &crate::ui_table::TableRowCells)>,
    removes: Query<Entity, With<RemoveAccessButton>>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut visibility: Query<&mut Visibility>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (window, managers, allowed, allowed_groups, banned, state, ui) in &windows {
        let refresh = managers.is_changed()
            || allowed.is_changed()
            || allowed_groups.is_changed()
            || banned.is_changed()
            || state.is_changed();
        let access = &ui.access;
        for (row, child_of, cells) in &rows {
            let parent = child_of.parent();
            let view = if Some(parent) == access.managers_viewport {
                &managers.rows
            } else if Some(parent) == access.allowed_viewport {
                &allowed.rows
            } else if Some(parent) == access.allowed_groups_viewport {
                &allowed_groups.rows
            } else if Some(parent) == access.banned_viewport {
                &banned.rows
            } else {
                continue;
            };
            if !refresh && !row.is_changed() {
                continue;
            }
            let Some(data) = row.index.and_then(|index| view.get(index)) else {
                continue;
            };
            set_cell(&mut texts, cells, 0, &data.name);
            if let Some(ban) = &data.ban {
                set_cell(&mut texts, cells, 1, &ban.last_login);
                set_cell(&mut texts, cells, 2, &ban.ban_date);
                set_cell(&mut texts, cells, 3, &ban.banned_by);
            }
        }
        let want = if state.can_manage {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        for entity in &removes {
            if host_floater(entity, &parents, &floaters) != Some(window) {
                continue;
            }
            if let Ok(mut vis) = visibility.get_mut(entity)
                && *vis != want
            {
                *vis = want;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Estate experiences.
// ---------------------------------------------------------------------------

/// Issue the `RegionExperiences` GET once per window per stay in its region.
///
/// Unlike the estate access lists — which the estate `getinfo` reply brings
/// along — the experience lists are their own capability, and nothing else asks
/// for them. The GET is estate-gated on the region side, so a window that is
/// not managing does not ask: a refusal is not data.
///
/// Nor does a window whose region does not grant the capability — a stock
/// OpenSim has no experiences, and its tab says so instead
/// ([`show_region_experiences_availability`]). One whose region has not sent
/// its capabilities yet waits for them rather than asking into nothing.
fn request_region_experiences(
    mut windows: Query<&mut AboutRegionState>,
    granted: Res<SlGrantedCapabilities>,
    mut commands: MessageWriter<SlCommand>,
) {
    for mut state in &mut windows {
        if state.experiences_requested
            || !state.is_current
            || !state.can_manage
            || !granted.grants(CAP_REGION_EXPERIENCES)
        {
            continue;
        }
        state.experiences_requested = true;
        commands.write(SlCommand(Command::RequestRegionExperiences));
    }
}

/// Show the Experiences tab's lists where the agent's region grants
/// `RegionExperiences`, and a note in their place where it does not — the
/// reference removes the tab outright there (`LLFloaterRegionInfo::postBuild`).
/// Before the region's capabilities arrive nothing is known, and the lists
/// stay.
fn show_region_experiences_availability(
    granted: Res<SlGrantedCapabilities>,
    windows: Query<Ref<AboutRegionUi>>,
    mut nodes: Query<&mut Node>,
) {
    let unavailable = granted.refuses(CAP_REGION_EXPERIENCES);
    for ui in &windows {
        if !granted.is_changed() && !ui.is_added() {
            continue;
        }
        let handles = &ui.experiences;
        for (entity, shown) in [
            (handles.grid, !unavailable),
            (handles.unavailable_note, unavailable),
        ] {
            let display = if shown { Display::Flex } else { Display::None };
            if let Some(entity) = entity
                && let Ok(mut node) = nodes.get_mut(entity)
                && node.display != display
            {
                node.display = display;
            }
        }
    }
}

/// Ask for the metadata of every experience a list names that this window has
/// no record for — the names and ratings its rows show.
fn request_unknown_region_experience_infos(
    mut windows: Query<&mut AboutRegionState>,
    mut commands: MessageWriter<SlCommand>,
) {
    for mut state in &mut windows {
        if !state.is_current {
            continue;
        }
        let mut unknown: Vec<ExperienceKey> = ExperienceList::ALL
            .into_iter()
            .flat_map(|list| state.experiences(list).to_vec())
            .filter(|id| {
                !state.experience_infos.contains_key(id)
                    && !state.experience_infos_asked.contains(id)
            })
            .collect();
        unknown.sort_unstable();
        unknown.dedup();
        if unknown.is_empty() {
            continue;
        }
        state.experience_infos_asked.extend(unknown.iter().copied());
        commands.write(SlCommand(Command::RequestExperienceInfo {
            experience_ids: unknown,
        }));
    }
}

/// Rebuild each window's three experience views when their ids, the metadata
/// cache or the locale moved.
fn sync_experiences_view(
    mut windows: Query<(Ref<AboutRegionState>, &mut ExperiencesView, &AboutRegionUi)>,
    translator: Translator,
    mut lists: Query<&mut VirtualList>,
) {
    let locale_moved = translator.changed();
    for (state, view, ui) in &mut windows {
        let view = view.into_inner();
        for list in ExperienceList::ALL {
            let index = list.index();
            let revision = state
                .experience_revisions
                .get(index)
                .copied()
                .unwrap_or_default();
            let built = view.built.get(index).copied().unwrap_or_default();
            if built == revision && !locale_moved && !state.is_changed() {
                continue;
            }
            if let Some(slot) = view.built.get_mut(index) {
                *slot = revision;
            }
            let rows: Vec<ExperienceRowData> = state
                .experiences(list)
                .iter()
                .map(|id| {
                    let info = state.experience_infos.get(id);
                    ExperienceRowData {
                        name: info
                            .map(|info| info.name.clone())
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| format!("({})", id.uuid())),
                        rating: info.map_or_else(String::new, |info| {
                            translator.get(maturity_key(info.maturity))
                        }),
                        id: *id,
                        sticky: state.experience_is_sticky(list, *id),
                    }
                })
                .collect();
            let count = rows.len();
            if let Some(slot) = view.rows.get_mut(index) {
                *slot = rows;
            }
            if let Some(viewport) = ui.experiences.viewports.get(index).copied().flatten()
                && let Ok(mut virtual_list) = lists.get_mut(viewport)
            {
                virtual_list.item_count = count;
            }
        }
    }
}

/// Build each newly-pooled experience row's cells and its two row buttons.
fn populate_experience_rows(
    mut commands: Commands,
    windows: Query<&AboutRegionUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        let parent = child_of.parent();
        for ui in &windows {
            let Some((list, table)) = ui.experiences.list_of_viewport(parent) else {
                continue;
            };
            let cells = spawn_table_row(&mut commands, row_entity, table, list.spec());
            if let Some(custom) = cells.cell(2) {
                spawn_experience_row_button(
                    &mut commands,
                    custom,
                    list,
                    row_entity,
                    ExperienceRowAction::Profile,
                );
                spawn_experience_row_button(
                    &mut commands,
                    custom,
                    list,
                    row_entity,
                    ExperienceRowAction::Remove,
                );
            }
            break;
        }
    }
}

/// Bind each pooled experience row to its window's resolved name and rating,
/// and reveal that window's Remove buttons only when the agent may manage its
/// estate — and, within a manageable estate, only on rows that are not
/// [sticky](AboutRegionState::experience_is_sticky). Profile stays offered
/// either way — reading an experience's page is not an estate write.
///
/// The reference *greys* Remove for a sticky selection rather than hiding it
/// (`LLPanelExperienceListEditor::checkButtonsEnabled`), because its Remove is
/// one button for the whole list and has to stay put while the selection moves.
/// Ours is a button per row, so hiding it is the same statement made in the
/// place it is about: this row is not one you can take off the list.
fn bind_experience_rows(
    windows: Query<(
        Entity,
        Ref<ExperiencesView>,
        Ref<AboutRegionState>,
        &AboutRegionUi,
    )>,
    rows: Query<(Ref<VirtualRow>, &ChildOf, &crate::ui_table::TableRowCells)>,
    row_buttons: Query<(Entity, &ExperienceRowButton)>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut visibility: Query<&mut Visibility>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (window, view, state, ui) in &windows {
        let refresh = view.is_changed() || state.is_changed();
        for (row, child_of, cells) in &rows {
            let Some((list, _table)) = ui.experiences.list_of_viewport(child_of.parent()) else {
                continue;
            };
            if !refresh && !row.is_changed() {
                continue;
            }
            let data = row.index.and_then(|index| view.rows(list).get(index));
            set_cell(
                &mut texts,
                cells,
                0,
                data.map_or("", |row| row.name.as_str()),
            );
            set_cell(
                &mut texts,
                cells,
                1,
                data.map_or("", |row| row.rating.as_str()),
            );
        }
        for (entity, button) in &row_buttons {
            if button.action != ExperienceRowAction::Remove {
                continue;
            }
            if host_floater(entity, &parents, &floaters) != Some(window) {
                continue;
            }
            let sticky = rows
                .get(button.row)
                .ok()
                .and_then(|(row, _child_of, _cells)| row.index)
                .and_then(|index| view.rows(button.list).get(index))
                .is_some_and(|data| data.sticky);
            let want = if state.can_manage && !sticky {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if let Ok(mut vis) = visibility.get_mut(entity)
                && *vis != want
            {
                *vis = want;
            }
        }
    }
}

/// A per-row estate-experience button in a table's custom cell.
fn spawn_experience_row_button(
    commands: &mut Commands,
    cell: Entity,
    list: ExperienceList,
    row: Entity,
    action: ExperienceRowAction,
) {
    let button = ui_spawn::spawn_button(
        commands,
        cell,
        ButtonSpec::bordered(
            UiLabel::key(action.label_key()),
            format!("about-region-experience-row:{action:?}"),
        )
        .compact()
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(FONT_SIZE),
    )
    .button;
    commands
        .entity(button)
        .insert(ExperienceRowButton { list, row, action })
        .observe(on_experience_row_button);
}

/// Resolve and act on a per-row experience button press, in the window it was
/// pressed in.
fn on_experience_row_button(
    press: On<PointerPress>,
    buttons: Query<&ExperienceRowButton>,
    rows: Query<&VirtualRow>,
    mut windows: Query<(&ExperiencesView, &mut AboutRegionState)>,
    host: FloaterHost,
    mut profiles: MessageWriter<OpenExperienceProfile>,
    mut commands: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(button) = buttons.get(press.entity) else {
        return;
    };
    let Some(window) = host.of(press.entity) else {
        return;
    };
    let Ok((view, mut state)) = windows.get_mut(window) else {
        return;
    };
    let Some(index) = rows.get(button.row).ok().and_then(|row| row.index) else {
        return;
    };
    let Some(id) = view.rows(button.list).get(index).map(|row| row.id) else {
        return;
    };
    match button.action {
        ExperienceRowAction::Profile => {
            profiles.write(OpenExperienceProfile { experience: id });
        }
        ExperienceRowAction::Remove => {
            if !state.can_manage {
                return;
            }
            if state.remove_experience(button.list, id) {
                post_region_experiences(&state, &mut commands);
            }
        }
    }
}

/// Fold an experience pick into the list whose Add opened the picker.
///
/// The pick names the **Add button** that asked, and that one entity answers
/// both questions this needs: which list, from the button's own
/// [`AboutRegionAction`], and which window, from the floater it lives in
/// ([`host_floater`]). With two About Region windows open on two regions, each
/// takes only its own pick — where a tag claim let both take one.
fn apply_experience_picks(
    mut picked: MessageReader<ExperiencePicked>,
    mut windows: Query<&mut AboutRegionState>,
    actions: Query<&AboutRegionAction>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<ExperiencePicked> = picked.read().cloned().collect();
    if frame.is_empty() {
        return;
    }
    for event in &frame {
        let Ok(AboutRegionAction::AddExperience(list)) = actions.get(event.requester) else {
            continue;
        };
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if !state.can_manage {
            continue;
        }
        if state.add_experience(*list, event.experience) {
            post_region_experiences(&state, &mut commands);
        }
    }
}

/// Write the estate's three experience lists back over the `RegionExperiences`
/// capability.
///
/// The cap takes the **whole** set, not a delta, so every add and every remove
/// posts all three lists — which is also what the reference's `sendUpdate`
/// does. The region's reply then replaces them, so an edit it refused reverts.
fn post_region_experiences(state: &AboutRegionState, commands: &mut MessageWriter<SlCommand>) {
    let (allowed, blocked, trusted) = state.experiences_update();
    commands.write(SlCommand(Command::SetRegionExperiences {
        allowed,
        blocked,
        trusted,
    }));
}

// ---------------------------------------------------------------------------
// Edit observers / handlers.
// ---------------------------------------------------------------------------

/// Toggle a checkbox, flipping its backing draft field.
/// Toggle a checkbox, flipping the draft field of the window it was pressed in.
fn on_about_region_check(
    change: On<ValueChange<bool>>,
    checks: Query<&AboutRegionCheck>,
    mut windows: Query<&mut AboutRegionState>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut commands: Commands,
) {
    let entity = change.source;
    let Ok(check) = checks.get(entity) else {
        return;
    };
    let Some(window) = host_floater(entity, &parents, &floaters) else {
        return;
    };
    let Ok(mut state) = windows.get_mut(window) else {
        return;
    };
    // The widget moved its own tick before anyone asked whether the agent may
    // manage this estate, so a refusal has to put it back.
    if !state.can_manage {
        set_check_marker(
            &mut commands,
            entity,
            change.value,
            check.kind.checked(&state),
        );
        return;
    }
    check.kind.toggle(&mut state);
}

/// Dispatch a floater action-button press, in the window it was pressed in.
fn on_about_region_action(
    press: On<PointerPress>,
    actions: Query<&AboutRegionAction>,
    mut windows: Query<(&mut AboutRegionState, &AboutRegionUi)>,
    host: FloaterHost,
    inputs: RegionActionInputs,
    out: RegionActionOut,
) {
    let RegionActionInputs {
        fields,
        regions,
        checks,
    } = inputs;
    let RegionActionOut {
        mut sl_commands,
        mut pickers,
        mut group_pickers,
        mut experience_pickers,
        mut telehubs,
        mut reports,
        mut notifications,
        mut terrain,
        mut prompts,
    } = out;
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(action) = actions.get(press.entity) else {
        return;
    };
    let Some(window) = host.of(press.entity) else {
        return;
    };
    let Ok((mut state, ui)) = windows.get_mut(window) else {
        return;
    };
    // A window whose region the agent has left has no rights: every write here
    // goes out on the current circuit (see the module header).
    let allowed = if action.is_owner_only() {
        state.owner_or_god
    } else {
        state.can_manage
    };
    if !allowed {
        return;
    }
    let read = |entity: Option<Entity>| {
        entity
            .and_then(|field| fields.get(field).ok())
            .map(|field| field.value().to_string())
    };
    match action {
        AboutRegionAction::Apply => {
            if let Some(limit) =
                read(ui.region.agent_limit_field).and_then(|value| value.trim().parse::<i32>().ok())
            {
                state.draft.agent_limit = limit;
            }
            if let Some(bonus) = read(ui.region.object_bonus_field)
                .and_then(|value| value.trim().parse::<f32>().ok())
            {
                state.draft.object_bonus = bonus;
            }
            sl_commands.write(SlCommand(Command::SetRegionInfo(state.draft.clone())));
            sl_commands.write(SlCommand(Command::RequestRegionInfo));
            // The reference's check (`LLPanelRegionGeneralInfo::sendUpdate`):
            // the rating saved against the one the region's handshake states,
            // not the record the combo was seeded from — the two can disagree
            // (Mauve on aditi: the record `Adult`, the handshake `Mature`), and
            // then the notice comes with every Apply, as it does there.
            if regions
                .single()
                .is_ok_and(|region| region.0.maturity != state.draft.maturity)
            {
                notifications.write(ShowNotification::new("RegionMaturityChange"));
            }
        }
        AboutRegionAction::ApplyDebug => {
            sl_commands.write(SlCommand(Command::SetRegionDebug(state.debug_draft)));
            sl_commands.write(SlCommand(Command::RequestRegionInfo));
        }
        // The four terrain actions ask; `region_terrain_actions` carries each
        // through its check, confirmation or file chooser, and sends it only if
        // the agent is still in this window's region by then.
        // Checked first, as the reference's `sendUpdate` does: a texture or
        // material the terrain cannot draw stops the whole Apply.
        AboutRegionAction::ApplyTerrain => {
            read_terrain_fields(&mut state, ui, &read);
            read_transform_fields(&mut state, ui, &read);
            match checks.prepare_apply(&state) {
                Ok((update, overrides)) => {
                    terrain.write(RegionTerrainRequest {
                        region: state.region,
                        request: TerrainRequest::apply(update, overrides),
                    });
                }
                Err(notices) => {
                    for notice in notices {
                        notifications.write(notice);
                    }
                }
            }
        }
        // The reference's estate `Bake Terrain`: make the ground as it stands
        // now the baseline a Revert brush restores to. Region-wide and
        // unconfirmed by the simulator -- there is no reply to wait for -- so
        // nothing is re-requested after it.
        AboutRegionAction::BakeTerrain => {
            terrain.write(RegionTerrainRequest {
                region: state.region,
                request: TerrainRequest::Bake,
            });
        }
        AboutRegionAction::DownloadRawTerrain => {
            terrain.write(RegionTerrainRequest {
                region: state.region,
                request: TerrainRequest::DownloadRaw,
            });
        }
        AboutRegionAction::UploadRawTerrain => {
            terrain.write(RegionTerrainRequest {
                region: state.region,
                request: TerrainRequest::UploadRaw,
            });
        }
        AboutRegionAction::ApplyEstate => {
            let Some(estate) = &state.estate else {
                return;
            };
            // Preserve the estate's other flags; fixed-sun estates are no longer
            // supported (the reference clears the bit on any change).
            let flags = state.estate_draft.with(RegionFlags::SUN_FIXED, false);
            let update = EstateInfoUpdate {
                estate_name: estate.estate_name.clone(),
                flags,
                sun_hour: 0.0,
            };
            sl_commands.write(SlCommand(Command::SetEstateInfo(update)));
        }
        AboutRegionAction::TeleportHomeOne => {
            pickers.write(OpenAvatarPicker::one(press.entity, PICK_TELEPORT));
        }
        AboutRegionAction::TeleportHomeAll => {
            sl_commands.write(SlCommand(Command::TeleportHomeAllUsers));
        }
        AboutRegionAction::Restart => {
            let seconds = read(ui.debug.restart_field)
                .and_then(|value| value.trim().parse::<i32>().ok())
                .unwrap_or(120);
            sl_commands.write(SlCommand(Command::RestartRegion { seconds }));
        }
        AboutRegionAction::CancelRestart => {
            sl_commands.write(SlCommand(Command::RestartRegion { seconds: -1 }));
        }
        AboutRegionAction::SendEstateMessage => {
            if let Some(message) = read(ui.estate.message_field)
                && !message.trim().is_empty()
            {
                sl_commands.write(SlCommand(Command::SendEstateMessage { message }));
            }
        }
        AboutRegionAction::KickEstate => {
            pickers.write(OpenAvatarPicker::one(press.entity, PICK_KICK));
        }
        AboutRegionAction::MessageRegion | AboutRegionAction::ResetCovenant => {
            let prompt = if matches!(action, AboutRegionAction::MessageRegion) {
                RegionPrompt::MessageRegion
            } else {
                RegionPrompt::ResetCovenant
            };
            prompts.write(RegionPromptRequest {
                window,
                region: state.region,
                prompt,
            });
        }
        // The three estate access lists take a multi-pick, as the reference's do
        // ("avatar picker yes multi-select"); a kick or a send-home is about one
        // resident, so those stay single.
        AboutRegionAction::AddManager => {
            pickers.write(OpenAvatarPicker::many(press.entity, PICK_MANAGER));
        }
        AboutRegionAction::AddAllowed => {
            pickers.write(OpenAvatarPicker::many(press.entity, PICK_ALLOWED));
        }
        AboutRegionAction::AddBanned => {
            pickers.write(OpenAvatarPicker::many(press.entity, PICK_BANNED));
        }
        // The allowed-groups list only ever records an id, so it can take a
        // group the manager is not a member of — which the reference cannot,
        // its picker being the agent's own memberships and nothing else. No
        // "none" row: a null group would be a row naming nothing.
        AboutRegionAction::AddAllowedGroup => {
            group_pickers.write(
                OpenGroupPicker::new(press.entity, PICK_ALLOWED_GROUP)
                    .without_none()
                    .searching_the_directory(),
            );
        }
        AboutRegionAction::AddExperience(list) => {
            // A full list refuses rather than opening a picker whose pick it
            // would then drop: the region caps each estate list at
            // `ESTATE_MAX_EXPERIENCE_IDS`.
            if state.experiences(*list).len() >= MAX_ESTATE_EXPERIENCES {
                return;
            }
            experience_pickers.write(OpenExperiencePicker {
                requester: press.entity,
                field: list.pick_tag(),
                filter: list.filter(),
                // The estate's own default is neither something to allow nor
                // something to block, so the two pickers that could offer it do
                // not (`refreshFromRegion` adds a `FilterMatching` for it to
                // each). The Key picker keeps it: that list is where it lives.
                excluded: match list {
                    ExperienceList::Trusted => None,
                    ExperienceList::Allowed | ExperienceList::Blocked => state.default_experience,
                },
            });
        }
        AboutRegionAction::ManageTelehub => {
            telehubs.write(OpenTelehub);
        }
        // The report windows are keyed by region, like this one. The region is
        // read from the *current* one rather than from `state`: both buttons
        // are write buttons, so they are only reachable in a window about the
        // region the agent is in — which is also the only region a report could
        // be asked of.
        AboutRegionAction::TopColliders | AboutRegionAction::TopScripts => {
            let Some(identity) = regions.iter().next().map(|region| region.0.clone()) else {
                return;
            };
            reports.write(OpenTopObjects {
                report: if matches!(action, AboutRegionAction::TopColliders) {
                    LandStatReportType::TopColliders
                } else {
                    LandStatReportType::TopScripts
                },
                region: Box::new(identity),
            });
        }
    }
}

/// One window's four access-list views and its state — the remove observer's
/// read of a window, named because the tuple is past the point of reading well
/// inline.
type RegionRemoveWindows<'world, 'state> = Query<
    'world,
    'state,
    (
        &'static ManagersView,
        &'static AllowedView,
        &'static AllowedGroupsView,
        &'static BannedView,
        &'static mut AboutRegionState,
    ),
>;

/// Resolve and act on a per-row access Remove press, in the window it was
/// pressed in.
fn on_remove_access(
    press: On<PointerPress>,
    buttons: Query<&RemoveAccessButton>,
    rows: Query<&VirtualRow>,
    mut windows: RegionRemoveWindows,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut commands: MessageWriter<SlCommand>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(button) = buttons.get(press.entity) else {
        return;
    };
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok((managers, allowed, allowed_groups, banned, mut state)) = windows.get_mut(window) else {
        return;
    };
    if !state.can_manage {
        return;
    }
    let Ok(row) = rows.get(button.row) else {
        return;
    };
    let Some(index) = row.index else {
        return;
    };
    let view = match button.list {
        AccessList::Managers => &managers.rows,
        AccessList::Allowed => &allowed.rows,
        AccessList::AllowedGroups => &allowed_groups.rows,
        AccessList::Banned => &banned.rows,
    };
    let Some(id) = view.get(index).map(|entry| entry.id) else {
        return;
    };
    commands.write(SlCommand(Command::UpdateEstateAccess {
        delta: button.list.remove_delta(),
        target: button.list.target(id),
    }));
    remove_from_list(&mut state, button.list, id);
}

/// Fold a maturity combo pick into the draft.
/// Fold a maturity combo pick into the draft of the window whose combo it was.
fn apply_combo_edits(
    mut changed: MessageReader<ComboChanged>,
    mut windows: Query<(&AboutRegionUi, &mut AboutRegionState)>,
) {
    let frame: Vec<ComboChanged> = changed.read().copied().collect();
    if frame.is_empty() {
        return;
    }
    for (ui, mut state) in &mut windows {
        for event in &frame {
            if Some(event.combo) == ui.region.maturity_combo {
                state.draft.maturity = maturity_from_index(event.active);
            }
        }
    }
}

/// Fold the avatar picks into the estate action of the window that asked — each
/// chosen resident in turn, since the access lists open a multi-picker.
///
/// Routed exactly like the experience picks: the button that asked names its
/// own action and, through [`host_floater`], its own window. The single
/// `pending_pick` claim this replaces was the worse half of the old shape — a
/// second window's Add overwrote the first window's claim, and the pick the
/// first one had confirmed was dropped on the floor.
fn apply_avatar_picks(
    mut picked: MessageReader<AvatarPicked>,
    mut windows: Query<&mut AboutRegionState>,
    actions: Query<&AboutRegionAction>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<AvatarPicked> = picked.read().cloned().collect();
    if frame.is_empty() {
        return;
    }
    for event in &frame {
        let Ok(action) = actions.get(event.requester) else {
            continue;
        };
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if !state.can_manage {
            continue;
        }
        for chosen in &event.picks {
            let agent = chosen.agent;
            match action {
                AboutRegionAction::TeleportHomeOne => {
                    commands.write(SlCommand(Command::TeleportHomeUser {
                        target: agent,
                        region: None,
                    }));
                }
                AboutRegionAction::KickEstate => {
                    commands.write(SlCommand(Command::KickEstateUser {
                        target: agent,
                        region: None,
                    }));
                }
                AboutRegionAction::AddManager => {
                    add_access_entry(
                        &mut state,
                        AccessList::Managers,
                        agent.uuid(),
                        &mut commands,
                    );
                }
                AboutRegionAction::AddAllowed => {
                    add_access_entry(&mut state, AccessList::Allowed, agent.uuid(), &mut commands);
                }
                AboutRegionAction::AddBanned => {
                    add_access_entry(&mut state, AccessList::Banned, agent.uuid(), &mut commands);
                }
                _other => {}
            }
        }
    }
}

/// Fold a group pick into the allowed-groups list of the window that asked.
///
/// Routed exactly like the avatar and experience picks: the button that asked
/// names its own action and, through [`host_floater`], its own window. The
/// picker answers with one group (never the "none" row — the open refused it),
/// and the list records the bare id, so the same [`add_access_entry`] the three
/// agent lists use commits the delta.
fn apply_group_picks(
    mut picked: MessageReader<GroupPicked>,
    mut windows: Query<&mut AboutRegionState>,
    actions: Query<&AboutRegionAction>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut groups: ResMut<GroupsModel>,
    mut commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<GroupPicked> = picked.read().cloned().collect();
    if frame.is_empty() {
        return;
    }
    for event in &frame {
        let Ok(AboutRegionAction::AddAllowedGroup) = actions.get(event.requester) else {
            continue;
        };
        let Some(group) = event.group else {
            continue;
        };
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if !state.can_manage {
            continue;
        }
        // The picker already knows the name, and for a group the agent is not
        // in that is the only name anything here has: seeding the shared cache
        // spares the row a `UUIDGroupNameRequest` round trip it would spend
        // showing a bare uuid.
        groups.note_resolved_name(group, &event.name);
        add_access_entry(
            &mut state,
            AccessList::AllowedGroups,
            group.uuid(),
            &mut commands,
        );
    }
}

/// Fold a terrain texture pick into the terrain draft slot of the window whose
/// swatch asked for it, and repaint that swatch's thumbnail (via
/// [`TextureSwatchValue`]).
fn apply_texture_edits(
    mut picked: MessageReader<TexturePicked>,
    mut swatches: Query<(&TerrainSwatch, &mut TextureSwatchValue)>,
    mut windows: Query<&mut AboutRegionState>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
) {
    for event in picked.read() {
        if !event.final_pick {
            continue;
        }
        // The pick belongs to the window the pressed swatch lives in — the
        // picker echoes the swatch, and the swatch names its window.
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if !state.can_manage {
            continue;
        }
        let Ok((swatch, mut value)) = swatches.get_mut(event.requester) else {
            continue;
        };
        if let Some(slot) = state.terrain_draft.detail_textures.get_mut(swatch.slot) {
            *slot = event.texture.uuid();
        }
        if value.0 != event.texture {
            value.0 = event.texture;
        }
    }
}

/// Read the terrain edit fields into the terrain draft on Apply.
fn read_terrain_fields(
    state: &mut AboutRegionState,
    ui: &AboutRegionUi,
    read: &dyn Fn(Option<Entity>) -> Option<String>,
) {
    let parse = |value: Option<String>| value.and_then(|value| value.trim().parse::<f32>().ok());
    if let Some(value) = parse(read(ui.terrain.water_field)) {
        state.terrain_draft.water_height = value;
    }
    if let Some(value) = parse(read(ui.terrain.raise_field)) {
        state.terrain_draft.terrain_raise_limit = value;
    }
    if let Some(value) = parse(read(ui.terrain.lower_field)) {
        state.terrain_draft.terrain_lower_limit = value;
    }
    for (slot, field) in ui.terrain.start_fields.iter().enumerate() {
        if let Some(value) = parse(read(*field))
            && let Some(dst) = state.terrain_draft.start_heights.get_mut(slot)
        {
            *dst = value;
        }
    }
    for (slot, field) in ui.terrain.range_fields.iter().enumerate() {
        if let Some(value) = parse(read(*field))
            && let Some(dst) = state.terrain_draft.height_ranges.get_mut(slot)
        {
            *dst = value;
        }
    }
}

/// Append an entry to an estate access list and commit the delta.
///
/// Takes the bare id rather than an [`AgentKey`] because three of the four
/// lists hold agents and the fourth holds groups; [`AccessList::target`] is
/// what re-types it for the wire, so the list itself decides which it is.
fn add_access_entry(
    state: &mut AboutRegionState,
    list: AccessList,
    id: Uuid,
    commands: &mut MessageWriter<SlCommand>,
) {
    {
        let (target, revision) = state.list_mut(list);
        if target.contains(&id) {
            return;
        }
        target.push(id);
        *revision = revision.wrapping_add(1);
    }
    commands.write(SlCommand(Command::UpdateEstateAccess {
        delta: list.add_delta(),
        target: list.target(id),
    }));
}

/// Remove an id from an estate access list (the optimistic local update).
fn remove_from_list(state: &mut AboutRegionState, list: AccessList, id: Uuid) {
    let (target, revision) = state.list_mut(list);
    if let Some(position) = target.iter().position(|entry| *entry == id) {
        target.remove(position);
        *revision = revision.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// Value formatting.
// ---------------------------------------------------------------------------

/// The region name, or a loading placeholder.
fn region_name(region: Option<&sl_client_bevy::RegionIdentity>, translator: &Translator) -> String {
    region
        .and_then(|region| region.sim_name.as_ref())
        .map_or_else(
            || translator.get("about-region-loading"),
            ToString::to_string,
        )
}

/// The product-type label.
fn product_text(product: Option<ProductType>, translator: &Translator) -> String {
    translator.get(product_key(product))
}

/// The Fluent key naming a product type.
const fn product_key(product: Option<ProductType>) -> &'static str {
    match product {
        Some(ProductType::FullRegion) => "about-region-product-full",
        Some(ProductType::Homestead) => "about-region-product-homestead",
        Some(ProductType::Openspace) => "about-region-product-openspace",
        // `Unknown`, `None`, or a future variant.
        _other => "about-region-product-unknown",
    }
}

/// The maturity-rating label.
fn maturity_text(maturity: Option<Maturity>, translator: &Translator) -> String {
    let key = match maturity {
        Some(Maturity::Pg) => "about-region-rating-pg",
        Some(Maturity::Mature) => "about-region-rating-mature",
        Some(Maturity::Adult) => "about-region-rating-adult",
        // `Unknown`, `None`, or a future variant.
        _other => "about-region-rating-unknown",
    };
    translator.get(key)
}

/// The resale-clause text.
fn resale_text(flags: Option<RegionFlags>, translator: &Translator) -> String {
    let key = match flags {
        Some(flags) if flags.contains(RegionFlags::BLOCK_LAND_RESELL) => {
            "about-region-resale-blocked"
        }
        Some(_flags) => "about-region-resale-allowed",
        None => "about-region-loading",
    };
    translator.get(key)
}

/// The subdivide-clause text.
fn subdivide_text(flags: Option<RegionFlags>, translator: &Translator) -> String {
    let key = match flags {
        Some(flags) if flags.contains(RegionFlags::ALLOW_PARCEL_CHANGES) => {
            "about-region-subdivide-allowed"
        }
        Some(_flags) => "about-region-subdivide-blocked",
        None => "about-region-loading",
    };
    translator.get(key)
}

/// The covenant body text, or an appropriate placeholder.
fn covenant_body(state: &AboutRegionState, translator: &Translator) -> String {
    if let Some(text) = &state.covenant_text {
        return text.clone();
    }
    let has_covenant = state
        .covenant
        .as_ref()
        .is_some_and(|covenant| covenant.covenant_id.is_some());
    if has_covenant && state.covenant_unavailable {
        translator.get("about-region-covenant-unavailable")
    } else if has_covenant {
        translator.get("about-region-covenant-loading")
    } else {
        translator.get("about-region-covenant-none")
    }
}

/// The maturity combo index for a rating.
const fn maturity_index(maturity: Maturity) -> usize {
    match maturity {
        Maturity::Mature => 1,
        Maturity::Adult => 2,
        // `Pg`, `Unknown`, or a future variant.
        _other => 0,
    }
}

/// The maturity for a combo index.
const fn maturity_from_index(index: usize) -> Maturity {
    match index {
        1 => Maturity::Mature,
        2 => Maturity::Adult,
        _other => Maturity::Pg,
    }
}

// ---------------------------------------------------------------------------
// The Environment tab.
// ---------------------------------------------------------------------------

/// Keep each window's Environment tab pointed at its region.
///
/// Written every frame and compared rather than driven off the dirty flags:
/// the panel is another crate's and takes a plain value, and the three facts
/// it needs (current, manageable, the estate's override flag) are each kept by
/// a different reply.
fn aim_environment_panel(
    windows: Query<(&AboutRegionState, &AboutRegionUi)>,
    mut panels: Query<&mut LandEnvironmentSubject>,
) {
    for (state, ui) in &windows {
        let Ok(mut subject) = panels.get_mut(ui.environment) else {
            continue;
        };
        let wanted = LandEnvironmentSubject {
            // A region panel publishes to the region, never to a parcel.
            parcel_id: None,
            live: state.is_current,
            editable: state.can_manage,
            allow_override: state
                .estate_draft
                .contains(RegionFlags::ALLOW_ENVIRONMENT_OVERRIDE),
            // A region has no area a minimum-parcel-size test could apply to.
            area: LandArea::ZERO,
        };
        if *subject != wanted {
            *subject = wanted;
        }
    }
}

/// The Environment tab's "Parcel Owners May Override" was confirmed.
///
/// The flag is the **estate's**, not the environment's, so it rides the
/// estate-info write the Estate tab already uses — which is why the panel asks
/// this floater to send it rather than sending anything itself. The fixed-sun
/// bit is cleared with it, exactly as [`AboutRegionAction::ApplyEstate`]
/// clears it: the reference drops fixed-sun estates on any estate change.
fn apply_environment_override(
    mut requests: MessageReader<AllowEnvironmentOverrideRequested>,
    mut windows: Query<(&mut AboutRegionState, &AboutRegionUi)>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    for request in requests.read() {
        for (mut state, ui) in &mut windows {
            if ui.environment != request.panel {
                continue;
            }
            let Some(estate_name) = state
                .estate
                .as_ref()
                .map(|estate| estate.estate_name.clone())
            else {
                continue;
            };
            state.estate_draft = state
                .estate_draft
                .with(RegionFlags::ALLOW_ENVIRONMENT_OVERRIDE, request.allow)
                .with(RegionFlags::SUN_FIXED, false);
            sl_commands.write(SlCommand(Command::SetEstateInfo(EstateInfoUpdate {
                estate_name,
                flags: state.estate_draft,
                sun_hour: 0.0,
            })));
        }
    }
}

// ---------------------------------------------------------------------------
// In-place setters.
// ---------------------------------------------------------------------------

/// Set a retained value node's text in place (only on change).
fn set_value_node(
    texts: &mut Query<(&mut Text, &mut TextColor)>,
    node: Option<Entity>,
    value: &str,
) {
    if let Some(node) = node
        && let Ok((mut text, _color)) = texts.get_mut(node)
    {
        set_text(&mut text, value);
    }
}

/// Set a table cell's text in place.
fn set_cell(
    texts: &mut Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
    cells: &crate::ui_table::TableRowCells,
    column: usize,
    value: &str,
) {
    if let Some(cell) = cells.cell(column) {
        set_table_cell(texts, cell, value, LABEL_COLOR);
    }
}

/// Put a checkbox's tick where the region says it belongs.
///
/// The whole of the repaint now: `Checked` is what `.sk-checkbox:checked`
/// selects on and the greying follows the `InteractionDisabled` the gate
/// maintains, so neither is a colour this window writes. Idempotent — the
/// marker moves only when it disagrees.
fn set_check_marker(commands: &mut Commands, entity: Entity, is_ticked: bool, on: bool) {
    if on && !is_ticked {
        commands.entity(entity).insert(Checked);
    } else if !on && is_ticked {
        commands.entity(entity).remove::<Checked>();
    }
}

// ---------------------------------------------------------------------------
// Spawn helpers.
// ---------------------------------------------------------------------------

/// A plain wrapping row.
fn spawn_row(commands: &mut Commands, parent: Entity) -> Entity {
    commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(8.0))
            },
            ChildOf(parent),
        ))
        .id()
}

/// A wrapping row leading with a translated dim label.
fn spawn_labeled_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_labeled_row(
        commands,
        parent,
        LabeledRowSpec::new(UiLabel::key(label_key))
            .label_color(DIM_LABEL_COLOR)
            .font_size(font_size)
            .gap(Val::Px(8.0))
            .wrap(),
    )
    .row
}

/// A translated section label on its own line.
fn spawn_section_label(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) {
    commands.spawn((
        Text::default(),
        Translated::new(label_key),
        UiFont::Sans.at(font_size),
        text_role(DIM_LABEL_COLOR),
        Pickable::IGNORE,
        ChildOf(parent),
    ));
}

/// A wrapped translated note paragraph.
fn spawn_note(commands: &mut Commands, parent: Entity, key: &'static str, font_size: f32) {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                ..column(Val::Px(0.0))
            },
            ChildOf(parent),
        ))
        .with_child((
            Text::default(),
            Translated::new(key),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            Pickable::IGNORE,
        ));
}

/// An empty value node the caller updates in place.
fn spawn_value_node(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// A wrapped, clipped read-only text value node (covenant body).
fn spawn_value_block(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    let block = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                max_height: Val::Px(180.0),
                overflow: Overflow::clip(),
                ..column(Val::Px(2.0))
            },
            ChildOf(parent),
        ))
        .id();
    commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(block),
        ))
        .id()
}

/// What a single-line / numeric edit field is: its element id, what it
/// accepts, how wide it is, where it sits in the tab order and how much it
/// holds.
#[derive(Debug, Clone, Copy)]
struct EditFieldShape {
    /// The field's element id.
    element: &'static str,
    /// What the field accepts.
    kind: TextInputKind,
    /// Its width, in glyphs.
    width_glyphs: f32,
    /// Its place in the tab order.
    tab_index: i32,
    /// The most characters it holds.
    max_characters: usize,
}

/// A single-line / numeric edit field, gated on estate rights.
fn spawn_edit_field(
    commands: &mut Commands,
    parent: Entity,
    shape: EditFieldShape,
    font_size: f32,
) -> Entity {
    let EditFieldShape {
        element,
        kind,
        width_glyphs,
        tab_index,
        max_characters,
    } = shape;
    let field = spawn_text_input(
        commands,
        parent,
        &TextInputSpec {
            font_size,
            width_glyphs,
            tab_index,
            max_characters: Some(max_characters),
            ..TextInputSpec::new(element, kind)
        },
    );
    commands.entity(field).insert(EditGate);
    field
}

/// An edit field with step arrows, gated on estate rights like
/// [`spawn_edit_field`] — the reference's `LLSpinCtrl` rows. The arrows grey
/// with the field's own gate.
fn spawn_edit_spinner(
    commands: &mut Commands,
    parent: Entity,
    shape: EditFieldShape,
    step: SpinStep,
    font_size: f32,
) -> Entity {
    let EditFieldShape {
        element,
        kind,
        width_glyphs,
        tab_index,
        max_characters,
    } = shape;
    let field = spawn_spinner(
        commands,
        parent,
        &SpinnerSpec {
            input: TextInputSpec {
                font_size,
                width_glyphs,
                tab_index,
                max_characters: Some(max_characters),
                ..TextInputSpec::new(element, kind)
            },
            step,
        },
    )
    .field;
    commands.entity(field).insert(EditGate);
    field
}

/// What one arrow step of the agent limit does — the reference
/// `agent_limit_spin`: one avatar, within 1–100 (the simulator caps a region
/// below its hard limit).
const AGENT_LIMIT_STEP: SpinStep = SpinStep::new(1.0, 1.0, 100.0, 0);

/// What one arrow step of the object bonus does — the reference
/// `object_bonus_spin`: a half, within 1–10, at the two decimals it is shown
/// with.
const OBJECT_BONUS_STEP: SpinStep = SpinStep::new(0.5, 1.0, 10.0, 2);

/// What one arrow step of the restart delay does — the reference
/// `restart_delay`: a second, within 15 s – one hour.
const RESTART_DELAY_STEP: SpinStep = SpinStep::new(1.0, 15.0, 3600.0, 0);

/// What one arrow step of the water height does — the reference
/// `water_height_spin`: a tenth of a metre, within 0–100 m.
const WATER_HEIGHT_STEP: SpinStep = SpinStep::new(0.1, 0.0, 100.0, 2);

/// What one arrow step of the terrain raise limit does — the reference
/// `terrain_raise_spin`: a fifth of a metre, within 0–100 m.
const TERRAIN_RAISE_STEP: SpinStep = SpinStep::new(0.2, 0.0, 100.0, 2);

/// What one arrow step of the terrain lower limit does — the reference
/// `terrain_lower_spin`: a fifth of a metre, within −100–0 m.
const TERRAIN_LOWER_STEP: SpinStep = SpinStep::new(0.2, -100.0, 0.0, 2);

/// What one arrow step of a corner's elevation does — the reference
/// `height_start_spin_*` / `height_range_spin_*`: half a metre, within ±500 m.
const CORNER_HEIGHT_STEP: SpinStep = SpinStep::new(0.5, -500.0, 500.0, 2);

/// A translated action button dispatching `action`. `write` tags it as a write
/// button (hidden when the agent cannot manage the estate).
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: AboutRegionAction,
    tab_index: i32,
    write: bool,
    font_size: f32,
) -> Entity {
    let button = spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("about-region-button:{label_key}"),
        )
        .tab_index(tab_index)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size)
        // Both ends of `.sk-button:disabled .sk-text`, which greys a refused
        // action now that nothing repaints its caption.
        .label_class(TEXT_CLASS),
    )
    .button;
    commands.entity(button).insert(action);
    if write {
        commands.entity(button).insert(WriteButton);
    }
    commands.entity(button).observe(on_about_region_action);
    button
}

/// The shared Apply button for the region-settings tab.
fn spawn_apply_button(commands: &mut Commands, parent: Entity, tab_index: i32, font_size: f32) {
    let row_entity = spawn_row(commands, parent);
    spawn_action_button(
        commands,
        row_entity,
        "about-region-apply",
        AboutRegionAction::Apply,
        tab_index,
        true,
        font_size,
    );
}

/// A write action button on its own row (Apply / Add / …).
fn spawn_row_action_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: AboutRegionAction,
    tab_index: i32,
    font_size: f32,
) {
    let row_entity = spawn_row(commands, parent);
    spawn_action_button(
        commands, row_entity, label_key, action, tab_index, true, font_size,
    );
}

/// A translated label in `color` on `parent`.
fn spawn_key_label(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    color: Color,
    font_size: f32,
) {
    ui_spawn::spawn_label(commands, parent, UiLabel::key(key), color, font_size);
}

/// A small float edit field for a terrain value, gated on estate rights.
fn spawn_terrain_field(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    tab_index: i32,
    step: SpinStep,
    font_size: f32,
) -> Entity {
    spawn_edit_spinner(
        commands,
        parent,
        EditFieldShape {
            element,
            kind: TextInputKind::Float,
            width_glyphs: 6.0,
            tab_index,
            max_characters: 10,
        },
        step,
        font_size,
    )
}

/// A terrain detail-texture swatch: the reusable [`spawn_texture_swatch`] widget
/// (a thumbnail that opens the picker on click and, being `EditGate`-gated, is
/// disabled read-only for non-managers — the shared `open_picker_from_swatch`
/// honours `InteractionDisabled`), tagged [`TerrainSwatch`] so the pick reply
/// routes back to `slot`.
fn spawn_detail_swatch(commands: &mut Commands, parent: Entity, slot: usize) -> Entity {
    let swatch = spawn_texture_swatch(
        commands,
        parent,
        "about-region-terrain-detail",
        5,
        TextureKey::from(Uuid::nil()),
    );
    commands
        .entity(swatch)
        .insert((TerrainSwatch { slot }, EditGate));
    swatch
}

/// A checkbox: the shared widget, gated on estate rights ([`EditGate`]).
///
/// The Fluent key doubles as the widget's element id, so each box is
/// addressable by its own name rather than every one of them sharing a single
/// one.
fn spawn_check(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    kind: CheckKind,
    font_size: f32,
) -> Entity {
    let row_entity = spawn_row(commands, parent);
    let checkbox = spawn_checkbox(
        commands,
        row_entity,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert((AboutRegionCheck { kind }, EditGate))
        .observe(on_about_region_check);
    checkbox.checkbox
}

/// A maturity combo on `parent`, gated on estate rights.
fn spawn_maturity_combo(
    commands: &mut Commands,
    parent: Entity,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let labels: Vec<String> = MATURITY_KEYS.iter().map(|key| (*key).to_owned()).collect();
    let combo = spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element: "about-region-maturity-combo",
            labels: &labels,
            active: 0,
            tab_index,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(combo).insert(EditGate);
    combo
}

/// A per-row access Remove button in a table's custom cell.
fn spawn_remove_button(commands: &mut Commands, cell: Entity, list: AccessList, row: Entity) {
    let button = ui_spawn::spawn_button(
        commands,
        cell,
        ButtonSpec::bordered(
            UiLabel::key("about-region-remove"),
            "about-region-button:remove-access",
        )
        .compact()
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(FONT_SIZE),
    )
    .button;
    commands
        .entity(button)
        .insert(RemoveAccessButton { list, row })
        .observe(on_remove_access);
}

#[cfg(test)]
mod tests {
    use super::{
        AboutRegionState, AccessList, CheckKind, ExperienceList, MAX_ESTATE_EXPERIENCES,
        PICK_ALLOWED, PICK_BANNED, PICK_KICK, PICK_MANAGER, PICK_TELEPORT, RegionBases,
        freshest_region_flags, maturity_from_index, maturity_index,
    };
    use crate::intents::ExperiencePickerFilter;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{
        EstateAccessDelta, ExperienceKey, Maturity, OwnerKey, RegionDebugUpdate, RegionFlags,
        RegionInfoUpdate, RegionTerrainUpdate, Uuid,
    };

    /// The three drafts as the grid last stated them, all at their defaults.
    fn bases() -> RegionBases {
        RegionBases {
            info: RegionInfoUpdate::default(),
            debug: RegionDebugUpdate::default(),
            terrain: RegionTerrainUpdate::default(),
        }
    }

    /// The maturity ↔ combo-index mapping round-trips for every real rating, and
    /// the combo indices agree with the option key order.
    #[test]
    fn maturity_index_round_trips() {
        for maturity in [Maturity::Pg, Maturity::Mature, Maturity::Adult] {
            assert_eq!(maturity_from_index(maturity_index(maturity)), maturity);
        }
        assert_eq!(maturity_index(Maturity::Pg), 0);
        assert_eq!(maturity_index(Maturity::Mature), 1);
        assert_eq!(maturity_index(Maturity::Adult), 2);
        // An unknown rating falls back to the first (General) option.
        assert_eq!(maturity_index(Maturity::Unknown), 0);
        assert_eq!(maturity_from_index(0), Maturity::Pg);
    }

    /// Toggling a region checkbox flips exactly its region-draft field and reads
    /// back the change.
    #[test]
    fn toggle_flips_the_region_draft_field() {
        let mut state = AboutRegionState::default();
        let before = CheckKind::BlockFly.checked(&state);
        CheckKind::BlockFly.toggle(&mut state);
        assert_eq!(CheckKind::BlockFly.checked(&state), !before);
        assert_eq!(state.draft.block_fly, !before);
    }

    /// A debug checkbox is backed by the debug draft (not the live flags).
    #[test]
    fn debug_check_drives_the_debug_draft() {
        let mut state = AboutRegionState::default();
        assert!(!CheckKind::DisableScripts.checked(&state));
        CheckKind::DisableScripts.toggle(&mut state);
        assert!(CheckKind::DisableScripts.checked(&state));
        assert!(state.debug_draft.disable_scripts);
    }

    /// An estate checkbox toggles exactly its estate flag bit, leaving the other
    /// estate bits untouched.
    #[test]
    fn estate_check_toggles_only_its_bit() {
        let mut state = AboutRegionState {
            estate_draft: RegionFlags::DENY_ANONYMOUS,
            ..Default::default()
        };
        assert!(!CheckKind::EstatePublicAccess.checked(&state));
        CheckKind::EstatePublicAccess.toggle(&mut state);
        assert!(CheckKind::EstatePublicAccess.checked(&state));
        assert!(state.estate_draft.contains(RegionFlags::EXTERNALLY_VISIBLE));
        // The pre-existing bit survives.
        assert!(state.estate_draft.contains(RegionFlags::DENY_ANONYMOUS));
    }

    /// `allow_land_resell` is the inverse of the `BLOCK_LAND_RESELL` flag, so a
    /// checked "Allow land resell" is reflected in the draft.
    #[test]
    fn resell_checkbox_reads_the_draft() {
        let state = AboutRegionState {
            draft: RegionInfoUpdate {
                allow_land_resell: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(CheckKind::AllowLandResell.checked(&state));
    }

    /// Each access list maps to the matching add / remove deltas, and only the
    /// groups list targets a group key.
    #[test]
    fn access_list_deltas_and_targets() {
        assert_eq!(
            AccessList::Managers.add_delta(),
            EstateAccessDelta::ManagerAdd
        );
        assert_eq!(
            AccessList::Managers.remove_delta(),
            EstateAccessDelta::ManagerRemove
        );
        assert_eq!(
            AccessList::Allowed.add_delta(),
            EstateAccessDelta::AllowedAgentAdd
        );
        assert_eq!(
            AccessList::AllowedGroups.add_delta(),
            EstateAccessDelta::AllowedGroupAdd
        );
        assert_eq!(
            AccessList::Banned.add_delta(),
            EstateAccessDelta::BannedAgentAdd
        );

        assert!(AccessList::AllowedGroups.is_group());
        assert!(!AccessList::Allowed.is_group());

        let id = Uuid::from_u128(0x1234);
        assert!(matches!(
            AccessList::AllowedGroups.target(id),
            OwnerKey::Group(_)
        ));
        assert!(matches!(AccessList::Banned.target(id), OwnerKey::Agent(_)));
    }

    /// The region form seeds its flag checkboxes from the **`RegionInfo`**, not
    /// from the handshake.
    ///
    /// `SlRegionIdentity` is written only by the `RegionHandshake` that arrives
    /// on entry, so its flags never move again for the life of the visit.
    /// `SlRegionLimits` is written by every `RegionInfo`, including the one a
    /// simulator pushes to the whole region when another estate manager saves.
    /// Reading the frozen copy meant **Apply** — which sends the whole form —
    /// re-asserted flags as they were on arrival and reverted that manager
    /// ([[viewer-floaters-never-reread-after-a-push]]).
    #[test]
    fn the_region_draft_prefers_the_region_info_flags() {
        let handshake = RegionFlags::from_bits(0b0001);
        let pushed = RegionFlags::from_bits(0b1010);
        assert_eq!(
            freshest_region_flags(handshake, Some(pushed)),
            pushed,
            "a RegionInfo's flags are newer than the handshake's and must win"
        );
        // A push that clears every flag is still a push, not an absent one.
        assert_eq!(
            freshest_region_flags(handshake, Some(RegionFlags::default())),
            RegionFlags::default()
        );
        // Before any RegionInfo the handshake is all there is.
        assert_eq!(freshest_region_flags(handshake, None), handshake);
    }

    /// The first record a window reads has no base to merge against, so it seeds
    /// all three drafts outright — which is also what a re-open resets to.
    #[test]
    fn the_first_record_seeds_rather_than_merges() {
        let mut state = AboutRegionState::default();
        let first = RegionBases {
            info: RegionInfoUpdate {
                agent_limit: 77,
                ..RegionInfoUpdate::default()
            },
            debug: RegionDebugUpdate {
                disable_scripts: true,
                ..RegionDebugUpdate::default()
            },
            terrain: RegionTerrainUpdate {
                water_height: 33.0,
                ..RegionTerrainUpdate::default()
            },
        };
        assert!(state.merge_region(first.clone()));
        assert_eq!(state.draft, first.info);
        assert_eq!(state.debug_draft, first.debug);
        assert_eq!(state.terrain_draft, first.terrain);
        assert_eq!(state.seeded, Some(first));
    }

    /// The bug this floater was filed for: a `RegionInfo` the simulator pushes
    /// because another estate manager saved must reach the fields this manager
    /// has not touched, and must leave the ones they have.
    ///
    /// Re-seeding was unconditional, so three ticked boxes and a typed agent
    /// limit vanished the moment anyone in the region pressed Apply — and,
    /// because the world layer *inserts* the region components rather than
    /// mutating them, a `RegionInfo` reporting nothing new wiped the form too.
    #[expect(
        clippy::float_cmp,
        reason = "the merge carries a field's bits across verbatim, so the value asserted \
                  here is the literal the record was built from, exactly"
    )]
    #[test]
    fn a_push_leaves_the_edits_this_manager_has_not_applied() {
        let mut state = AboutRegionState {
            seeded: Some(bases()),
            ..AboutRegionState::default()
        };
        // Ticked, typed, picked — none of it applied.
        state.draft.block_fly = true;
        state.draft.agent_limit = 60;
        state.debug_draft.disable_scripts = true;
        state.terrain_draft.detail_textures = [Uuid::from_u128(9); 4];

        // Another manager raised the object bonus and the water.
        let mut fresh = bases();
        fresh.info.object_bonus = 3.0;
        fresh.terrain.water_height = 25.0;
        assert!(state.merge_region(fresh.clone()));

        assert!(state.draft.block_fly);
        assert_eq!(state.draft.agent_limit, 60);
        assert!(state.debug_draft.disable_scripts);
        assert_eq!(state.terrain_draft.detail_textures, [Uuid::from_u128(9); 4]);
        assert_eq!(
            state.draft.object_bonus, 3.0,
            "an Apply now carries their change forward instead of reverting it"
        );
        assert_eq!(state.terrain_draft.water_height, 25.0);
        assert_eq!(
            state.seeded,
            Some(fresh),
            "the base advances, so the same record twice is one change"
        );
    }

    /// A record identical to the one the drafts were merged from moves nothing —
    /// which is what the read-back after this floater's own **Apply** is, and
    /// what an insert-marked-changed `RegionInfo` carrying no news is.
    #[test]
    fn an_unchanged_record_moves_no_draft() {
        let mut state = AboutRegionState {
            seeded: Some(bases()),
            ..AboutRegionState::default()
        };
        state.draft.agent_limit = 60;
        assert!(!state.merge_region(bases()));
        assert_eq!(state.draft.agent_limit, 60);
    }

    /// Each estate experience list opens its picker with the reference's own
    /// filter, and every list's picker tag resolves back to that list.
    #[test]
    fn each_experience_list_carries_its_reference_filter() {
        assert_eq!(
            ExperienceList::Trusted.filter(),
            ExperiencePickerFilter::Any
        );
        assert_eq!(
            ExperienceList::Allowed.filter(),
            ExperiencePickerFilter::LandScoped
        );
        assert_eq!(
            ExperienceList::Blocked.filter(),
            ExperiencePickerFilter::GridScopedUnprivileged
        );
        // Every list's picker field is its own, and none collides with an
        // avatar picker's: two pickers of one window sharing a field name would
        // be one window they fight over.
        let mut fields: Vec<&str> = ExperienceList::ALL
            .iter()
            .map(|list| list.pick_tag())
            .chain([
                PICK_MANAGER,
                PICK_ALLOWED,
                PICK_BANNED,
                PICK_TELEPORT,
                PICK_KICK,
            ])
            .collect();
        let asked = fields.len();
        fields.sort_unstable();
        fields.dedup();
        assert_eq!(
            fields.len(),
            asked,
            "two of this window's pickers share a field name"
        );
        // The three indices are distinct, which the per-list row / revision
        // arrays depend on.
        let mut indices: Vec<usize> = ExperienceList::ALL.iter().map(|l| l.index()).collect();
        indices.sort_unstable();
        indices.dedup();
        assert_eq!(indices.len(), ExperienceList::ALL.len());
    }

    /// A reply replaces all three lists into their own slots and bumps every
    /// revision, so all three views rebind — and the POST names them back the
    /// way the cap does.
    #[test]
    fn a_reply_fills_each_list_and_the_post_names_them_back() {
        let allowed = ExperienceKey::from(Uuid::from_u128(0xa));
        let blocked = ExperienceKey::from(Uuid::from_u128(0xb));
        let trusted = ExperienceKey::from(Uuid::from_u128(0xc));
        let mut state = AboutRegionState::default();
        let before = state.experience_revisions;

        state.set_experiences(vec![allowed], vec![blocked], vec![trusted]);
        assert_eq!(state.experiences(ExperienceList::Allowed), [allowed]);
        assert_eq!(state.experiences(ExperienceList::Blocked), [blocked]);
        assert_eq!(state.experiences(ExperienceList::Trusted), [trusted]);
        for (index, revision) in state.experience_revisions.iter().enumerate() {
            assert_ne!(Some(revision), before.get(index));
        }

        let (posted_allowed, posted_blocked, posted_trusted) = state.experiences_update();
        assert_eq!(posted_allowed, vec![allowed]);
        assert_eq!(posted_blocked, vec![blocked]);
        assert_eq!(posted_trusted, vec![trusted]);
    }

    /// An add refuses a duplicate and refuses to overrun the region's cap, and
    /// a remove only reports (and only bumps a revision) when it removed
    /// something — the two conditions that decide whether a POST goes out.
    #[test]
    fn an_add_refuses_duplicates_and_a_full_list() {
        let mut state = AboutRegionState::default();
        let list = ExperienceList::Allowed;
        for n in 0..MAX_ESTATE_EXPERIENCES {
            let id = ExperienceKey::from(Uuid::from_u128(u128::try_from(n).unwrap_or(0)));
            assert!(state.add_experience(list, id), "add {n} should be taken");
            assert!(!state.add_experience(list, id), "a duplicate is refused");
        }
        assert_eq!(state.experiences(list).len(), MAX_ESTATE_EXPERIENCES);

        let overflow = ExperienceKey::from(Uuid::from_u128(0xffff));
        assert!(!state.add_experience(list, overflow), "a full list refuses");
        assert_eq!(state.experiences(list).len(), MAX_ESTATE_EXPERIENCES);

        let first = ExperienceKey::from(Uuid::from_u128(0));
        let revision_before = state.experience_revisions.get(list.index()).copied();
        assert!(state.remove_experience(list, first));
        assert!(!state.remove_experience(list, first), "already gone");
        assert_ne!(
            state.experience_revisions.get(list.index()).copied(),
            revision_before
        );
        // The other two lists were never touched by any of it.
        assert!(state.experiences(ExperienceList::Trusted).is_empty());
        assert!(state.experiences(ExperienceList::Blocked).is_empty());
    }

    /// The estate's default experience is pinned into the Key list, refuses to
    /// be removed there, and rides back out in the POST — the reference's
    /// `processResponse` appends it to `trusted` and `sendUpdate` then posts
    /// the list it is showing.
    #[test]
    fn the_estate_default_is_a_key_row_that_will_not_leave() {
        let trusted = ExperienceKey::from(Uuid::from_u128(0xc));
        let default = ExperienceKey::from(Uuid::from_u128(0xd));
        let mut state = AboutRegionState {
            default_experience: Some(default),
            ..AboutRegionState::default()
        };

        // The reply's trusted array does not name it; the Key list still shows
        // it, after the ids the grid did send.
        state.set_experiences(Vec::new(), Vec::new(), vec![trusted]);
        assert_eq!(
            state.experiences(ExperienceList::Trusted),
            [trusted, default]
        );

        assert!(state.experience_is_sticky(ExperienceList::Trusted, default));
        assert!(
            !state.remove_experience(ExperienceList::Trusted, default),
            "the estate's default must not come off the Key list"
        );
        assert_eq!(
            state.experiences(ExperienceList::Trusted),
            [trusted, default]
        );
        // Only the Key list is sticky: the reference sets the sticky function
        // on the trusted panel alone.
        assert!(!state.experience_is_sticky(ExperienceList::Allowed, default));

        // The write carries it, which is why the next reply's trusted array
        // does name it — and the append must not then double it.
        let (_allowed, _blocked, posted_trusted) = state.experiences_update();
        assert_eq!(posted_trusted, vec![trusted, default]);
        state.set_experiences(Vec::new(), Vec::new(), posted_trusted);
        assert_eq!(
            state.experiences(ExperienceList::Trusted),
            [trusted, default]
        );

        // With no default known, the Key list is only what the grid sent.
        let mut plain = AboutRegionState::default();
        plain.set_experiences(Vec::new(), Vec::new(), vec![trusted]);
        assert_eq!(plain.experiences(ExperienceList::Trusted), [trusted]);
        assert!(plain.remove_experience(ExperienceList::Trusted, trusted));
    }

    /// **One window per region** (`viewer-keyed-floater-audit`), and the freeze
    /// a window keeps once the agent has left its region.
    mod instances {
        use super::super::{
            AboutRegionAction, AboutRegionPlugin, AboutRegionState, AboutRegionUi, OpenAboutRegion,
            OwnerOnlyButton, WriteButton, region_key,
        };
        use crate::floater::{Floater, FloaterCommand, FloaterOp, FloaterPlugin};
        use crate::intents::GroupPicked;
        use crate::social::GroupsModel;
        use crate::ui::UiRoot;
        use crate::world_api::AvatarState;
        use bevy::prelude::*;
        use bevy::text::EditableText;
        use bevy::ui::InteractionDisabled;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::AgentKey;
        use sl_client_bevy::{
            CAP_REGION_EXPERIENCES, Command, EstateAccessDelta, GridCoordinates, GroupKey,
            Maturity, OwnerKey, ProductType, RegionHandle, RegionIdentity, RegionName,
            RegionTerrainComposition, SlCommand, SlCurrentRegion, SlEvent, SlGrantedCapabilities,
            SlRegionIdentity, Uuid,
        };
        use sl_viewer_social::AgentGodLevel;

        /// A boxed error so tests use `?` rather than the disallowed
        /// `unwrap` / `expect`.
        type TestError = Box<dyn core::error::Error>;

        /// A region record the agent may manage, named and identified by `id`.
        fn region(id: u128, name: &str) -> RegionIdentity {
            RegionIdentity {
                sim_name: RegionName::try_new(name).ok(),
                region_id: Uuid::from_u128(id),
                region_handle: RegionHandle::new(0),
                grid_coordinates: GridCoordinates::new(1000, 1000),
                region_flags: sl_client_bevy::RegionFlags::default(),
                region_flags_extended: None,
                region_protocols: 0,
                maturity: Maturity::Pg,
                product: ProductType::Unknown,
                product_sku: String::new(),
                product_name: String::new(),
                colo_name: String::new(),
                cpu_class_id: 0,
                cpu_ratio: 0,
                sim_owner: Uuid::nil(),
                is_estate_manager: true,
                water_height: 20.0,
                billable_factor: 1.0,
                terrain: RegionTerrainComposition {
                    detail_textures: [Uuid::nil(); 4],
                    start_heights: [0.0; 4],
                    height_ranges: [0.0; 4],
                },
            }
        }

        /// An app with the floater manager, this module's plugin, and the world
        /// facts its systems read — no grid, no window.
        fn region_app() -> App {
            let mut app = App::new();
            app.add_message::<SlCommand>()
                .add_message::<SlEvent>()
                .add_message::<crate::ui_combo::ComboChanged>()
                .add_message::<crate::intents::OpenTexturePicker>()
                .add_message::<crate::intents::TexturePicked>()
                .add_message::<crate::intents::OpenAvatarPicker>()
                .add_message::<crate::intents::AvatarPicked>()
                .add_message::<crate::intents::OpenExperiencePicker>()
                .add_message::<crate::intents::ExperiencePicked>()
                .add_message::<crate::intents::OpenGroupPicker>()
                .add_message::<crate::intents::GroupPicked>()
                .add_message::<sl_viewer_notices::experience_profile::OpenExperienceProfile>()
                .init_resource::<AvatarState>()
                .init_resource::<GroupsModel>()
                .init_resource::<UiScale>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<bevy::input_focus::InputFocus>()
                .add_plugins((FloaterPlugin, AboutRegionPlugin));
            crate::i18n::install_untranslated(&mut app);
            let root = app.world_mut().spawn(Node::default()).id();
            app.insert_resource(UiRoot(root));
            app.update();
            app
        }

        /// Make `identity` the region the agent is in, replacing whichever was.
        fn stand_in(app: &mut App, identity: &RegionIdentity) {
            let live: Vec<Entity> = app
                .world_mut()
                .query_filtered::<Entity, With<SlCurrentRegion>>()
                .iter(app.world())
                .collect();
            for entity in live {
                app.world_mut().entity_mut(entity).despawn();
            }
            app.world_mut()
                .spawn((SlCurrentRegion, SlRegionIdentity(identity.clone())));
            app.update();
        }

        /// Ask for Region / Estate, the way the World menu does.
        fn open(app: &mut App) {
            app.world_mut().write_message(OpenAboutRegion);
            app.update();
        }

        /// Every live Region / Estate window, with the region it is about.
        fn windows(app: &mut App) -> Vec<(Entity, Uuid, bool)> {
            app.world_mut()
                .query::<(Entity, &AboutRegionState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.region, state.is_current))
                .collect()
        }

        /// How many `RegionExperiences` GETs the last two frames sent.
        fn region_experience_asks(app: &App) -> usize {
            let sent = app.world().resource::<Messages<SlCommand>>();
            sent.get_cursor()
                .read(sent)
                .filter(|command| matches!(command.0, Command::RequestRegionExperiences))
                .count()
        }

        /// Whether the open window's Experiences tab shows its lists and its
        /// unavailable note, in that order.
        fn experiences_tab_shows(app: &mut App) -> Result<(bool, bool), TestError> {
            let handles: Vec<(Option<Entity>, Option<Entity>)> = app
                .world_mut()
                .query::<&AboutRegionUi>()
                .iter(app.world())
                .map(|ui| (ui.experiences.grid, ui.experiences.unavailable_note))
                .collect();
            let [(Some(grid), Some(note))] = handles.as_slice() else {
                return Err(format!("expected one window's tab, got {handles:?}").into());
            };
            let shown = |entity: Entity| {
                app.world()
                    .get::<Node>(entity)
                    .is_some_and(|node| node.display != Display::None)
            };
            Ok((shown(*grid), shown(*note)))
        }

        /// A managing window asks for the estate's experience lists only once
        /// the region is known to grant `RegionExperiences`, and shows them.
        #[test]
        fn region_experiences_wait_for_the_capability() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            stand_in(&mut app, &here);
            open(&mut app);
            app.update();
            assert_eq!(
                region_experience_asks(&app),
                0,
                "asked before the caps came"
            );
            assert_eq!(experiences_tab_shows(&mut app)?, (true, false));

            app.insert_resource(SlGrantedCapabilities::from_names([CAP_REGION_EXPERIENCES]));
            app.update();
            assert_eq!(region_experience_asks(&app), 1);
            assert_eq!(experiences_tab_shows(&mut app)?, (true, false));
            Ok(())
        }

        /// On a region that grants no `RegionExperiences` (a stock OpenSim)
        /// nothing is asked for, and the tab says experiences are not available
        /// in place of three lists that would wait for ever.
        #[test]
        fn a_region_without_experiences_says_so() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            app.insert_resource(SlGrantedCapabilities::from_names(["EventQueueGet"]));
            stand_in(&mut app, &here);
            open(&mut app);
            app.update();
            assert_eq!(region_experience_asks(&app), 0);
            assert_eq!(experiences_tab_shows(&mut app)?, (false, true));
            Ok(())
        }

        /// Two regions are two windows, each keyed by its own region.
        #[test]
        fn two_regions_open_two_windows() -> Result<(), TestError> {
            let (first, second) = (region(0xA1, "Alpha"), region(0xB2, "Beta"));
            let mut app = region_app();
            stand_in(&mut app, &first);
            open(&mut app);
            stand_in(&mut app, &second);
            open(&mut app);

            let open_windows = windows(&mut app);
            assert_eq!(
                open_windows.len(),
                2,
                "the second region reused the first window"
            );
            let world = app.world();
            let keys: Vec<Option<&crate::floater::FloaterKey>> = open_windows
                .iter()
                .map(|(window, _region, _current)| {
                    world.get::<Floater>(*window).and_then(Floater::key)
                })
                .collect();
            assert!(keys.contains(&Some(&region_key(&first))));
            assert!(keys.contains(&Some(&region_key(&second))));
            Ok(())
        }

        /// A number this manager typed and has not applied survives a
        /// `RegionInfo` push, while every field they left alone takes the
        /// pushed value.
        ///
        /// The text half of [[viewer-region-push-discards-pending-edits]]: the
        /// three drafts are merged, but a text field is not mirrored into a
        /// draft until **Apply** reads it, so the merge cannot see typing in
        /// flight. The widget is compared against what it was last *given*
        /// instead.
        #[test]
        fn typing_survives_a_region_push() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            stand_in(&mut app, &here);
            open(&mut app);
            let window = windows(&mut app)
                .into_iter()
                .find_map(|(window, id, _current)| (id == here.region_id).then_some(window))
                .ok_or("the region has no window")?;
            let (water, start) = {
                let ui = app
                    .world()
                    .get::<AboutRegionUi>(window)
                    .ok_or("the window has no content")?;
                (
                    ui.terrain.water_field.ok_or("no water field")?,
                    *ui.terrain.start_fields.first().ok_or("no start field")?,
                )
            };
            let start = start.ok_or("no start field")?;
            assert_eq!(field_text(&app, water)?, "20.00");
            assert_eq!(field_text(&app, start)?, "0.00");

            // The manager retypes the water height and has not pressed Apply.
            type_into(&mut app, water, "99.00")?;

            // Another manager saves: the region record arrives again, moved.
            let mut pushed = here.clone();
            pushed.water_height = 25.0;
            pushed.terrain.start_heights = [1.0; 4];
            stand_in(&mut app, &pushed);

            assert_eq!(
                field_text(&app, water)?,
                "99.00",
                "the push ate a number this manager had typed"
            );
            assert_eq!(
                field_text(&app, start)?,
                "1.00",
                "a field nobody touched must take the pushed value"
            );
            // And the typed field is now what the *next* push compares against,
            // so it is not read as having changed back to the grid's value.
            let mut again = pushed.clone();
            again.terrain.start_heights = [2.0; 4];
            stand_in(&mut app, &again);
            assert_eq!(field_text(&app, water)?, "99.00");
            assert_eq!(field_text(&app, start)?, "2.00");
            Ok(())
        }

        /// Re-opening **is** the way to throw a half-finished form away: it
        /// re-asks the grid, and the answer seeds every field afresh.
        #[test]
        fn reopening_discards_the_typing_it_re_asks_for() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            stand_in(&mut app, &here);
            open(&mut app);
            let window = windows(&mut app)
                .into_iter()
                .find_map(|(window, id, _current)| (id == here.region_id).then_some(window))
                .ok_or("the region has no window")?;
            let water = app
                .world()
                .get::<AboutRegionUi>(window)
                .and_then(|ui| ui.terrain.water_field)
                .ok_or("no water field")?;
            type_into(&mut app, water, "99.00")?;

            open(&mut app);
            // The re-open drops the merge base; the next record seeds outright.
            stand_in(&mut app, &here);
            assert_eq!(field_text(&app, water)?, "20.00");
            Ok(())
        }

        /// One edit field's current text.
        fn field_text(app: &App, field: Entity) -> Result<String, TestError> {
            Ok(app
                .world()
                .get::<EditableText>(field)
                .ok_or("that entity is not an edit field")?
                .value()
                .to_string())
        }

        /// Type into an edit field, the way a resident does, and let the frame
        /// that follows see it.
        fn type_into(app: &mut App, field: Entity, text: &str) -> Result<(), TestError> {
            app.world_mut()
                .get_mut::<EditableText>(field)
                .ok_or("that entity is not an edit field")?
                .editor_mut()
                .set_text(text);
            app.update();
            Ok(())
        }

        /// Re-opening in the same region raises its window instead of making a
        /// second.
        #[test]
        fn reopening_in_one_region_reuses_its_window() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            stand_in(&mut app, &here);
            open(&mut app);
            open(&mut app);
            assert_eq!(windows(&mut app).len(), 1);
            Ok(())
        }

        /// **A window the agent has walked out of is frozen and read-only.**
        /// Every reply it reads is about the current region and every write goes
        /// out on the current circuit, so it keeps its snapshot and offers
        /// nothing to press. Walking back wakes it.
        #[test]
        fn leaving_a_region_freezes_its_window() -> Result<(), TestError> {
            let (first, second) = (region(0xA1, "Alpha"), region(0xB2, "Beta"));
            let mut app = region_app();
            stand_in(&mut app, &first);
            open(&mut app);
            let window = windows(&mut app)
                .into_iter()
                .find_map(|(window, id, _current)| (id == first.region_id).then_some(window))
                .ok_or("the first region has no window")?;
            assert!(
                app.world()
                    .get::<AboutRegionState>(window)
                    .is_some_and(|state| state.can_manage),
                "an estate manager standing in the region cannot manage it"
            );

            stand_in(&mut app, &second);
            let left = app
                .world()
                .get::<AboutRegionState>(window)
                .ok_or("the window vanished")?;
            assert!(!left.is_current, "the window followed the agent out");
            assert!(!left.can_manage, "a left-behind window still offers writes");
            assert!(
                left.identity
                    .as_ref()
                    .is_some_and(|identity| identity.region_id == first.region_id),
                "the window lost the region it was about"
            );

            stand_in(&mut app, &first);
            assert!(
                app.world()
                    .get::<AboutRegionState>(window)
                    .is_some_and(|state| state.is_current && state.can_manage),
                "coming back did not wake the window"
            );
            Ok(())
        }

        /// Closing one region's window leaves the other open.
        #[test]
        fn closing_one_region_leaves_the_other() -> Result<(), TestError> {
            let (first, second) = (region(0xA1, "Alpha"), region(0xB2, "Beta"));
            let mut app = region_app();
            stand_in(&mut app, &first);
            open(&mut app);
            stand_in(&mut app, &second);
            open(&mut app);
            let target = windows(&mut app)
                .into_iter()
                .find_map(|(window, id, _current)| (id == first.region_id).then_some(window))
                .ok_or("the first region has no window")?;

            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: target,
                    op: FloaterOp::Close,
                });
            app.update();

            let live = windows(&mut app);
            assert_eq!(live.len(), 1);
            assert_eq!(
                live.first().map(|(_window, id, _current)| *id),
                Some(second.region_id)
            );
            Ok(())
        }

        /// Whether each owner-only terrain button (RAW download / upload, Bake)
        /// is greyed, in action order.
        fn owner_buttons_greyed(app: &mut App) -> Vec<(AboutRegionAction, bool)> {
            let mut buttons: Vec<(AboutRegionAction, bool)> = app
                .world_mut()
                .query_filtered::<(&AboutRegionAction, Has<InteractionDisabled>), With<OwnerOnlyButton>>()
                .iter(app.world())
                .map(|(action, greyed)| (*action, greyed))
                .collect();
            buttons.sort_by_key(|(action, _greyed)| format!("{action:?}"));
            buttons
        }

        /// The terrain RAW transfers and Bake are the region **owner's** (or a
        /// god's): an estate manager sees them greyed while every other write
        /// button is live, as the reference's `owner_or_god` has it.
        #[test]
        fn terrain_owner_actions_grey_for_a_manager() -> Result<(), TestError> {
            let agent = Uuid::from_u128(0xA9E7);
            let mut here = region(0xA1, "Alpha");
            here.sim_owner = Uuid::from_u128(0x0E1E);
            let mut app = region_app();
            app.insert_resource(sl_client_bevy::SlIdentity {
                agent_id: Some(AgentKey::from(agent)),
                ..Default::default()
            });
            app.init_resource::<AgentGodLevel>();
            stand_in(&mut app, &here);
            open(&mut app);
            app.update();

            let manager = owner_buttons_greyed(&mut app);
            assert_eq!(manager.len(), 3, "three owner buttons: {manager:?}");
            assert!(
                manager.iter().all(|(_action, greyed)| *greyed),
                "a manager who does not own the region may not press them: {manager:?}"
            );
            let live_write = app
                .world_mut()
                .query_filtered::<Has<InteractionDisabled>, With<WriteButton>>()
                .iter(app.world())
                .filter(|greyed| !greyed)
                .count();
            assert!(live_write > 0, "while the manager's own buttons stay live");

            // A god grant opens them without any new region record.
            app.insert_resource(AgentGodLevel(200));
            app.update();
            assert!(
                owner_buttons_greyed(&mut app)
                    .iter()
                    .all(|(_action, greyed)| !greyed),
                "a god may press them"
            );

            // And so may the owner, god or not.
            app.insert_resource(AgentGodLevel(0));
            here.sim_owner = agent;
            stand_in(&mut app, &here);
            app.update();
            assert!(
                owner_buttons_greyed(&mut app)
                    .iter()
                    .all(|(_action, greyed)| !greyed),
                "the owner may press them"
            );
            Ok(())
        }

        /// **Every access list has an Add**, the allowed-groups one included
        /// ([[viewer-region-estate-group-picker]]) — and a manager who cannot
        /// manage *this* region still sees all four, greyed. They used to
        /// vanish, which reads as a viewer that does not have the feature
        /// rather than as a permission you lack; the reference greys them
        /// (`setCtrlsEnabled(false)` over the whole Access panel).
        #[test]
        fn the_four_access_adds_exist_and_grey_rather_than_vanish() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            stand_in(&mut app, &here);
            open(&mut app);

            let adds: Vec<AboutRegionAction> = app
                .world_mut()
                .query::<(&AboutRegionAction, &WriteButton)>()
                .iter(app.world())
                .map(|(action, _write)| *action)
                .collect();
            for wanted in [
                AboutRegionAction::AddManager,
                AboutRegionAction::AddAllowed,
                AboutRegionAction::AddAllowedGroup,
                AboutRegionAction::AddBanned,
            ] {
                assert!(
                    adds.iter().any(|action| {
                        core::mem::discriminant(action) == core::mem::discriminant(&wanted)
                    }),
                    "{wanted:?} has no button: {adds:?}"
                );
            }

            // Walk out of the region: the window keeps every control, greyed.
            stand_in(&mut app, &region(0xB2, "Beta"));
            app.update();
            let (shown, disabled) = app
                .world_mut()
                .query_filtered::<(Entity, &Visibility), With<WriteButton>>()
                .iter(app.world())
                .fold((0_usize, 0_usize), |(shown, disabled), (entity, seen)| {
                    (
                        shown.saturating_add(usize::from(*seen != Visibility::Hidden)),
                        disabled.saturating_add(usize::from(
                            app.world().get::<InteractionDisabled>(entity).is_some(),
                        )),
                    )
                });
            assert!(
                shown > 0,
                "every write button hid itself instead of greying"
            );
            assert_eq!(
                shown, disabled,
                "a write button a left-behind window still shows must refuse input"
            );
            Ok(())
        }

        /// A group pick lands on the allowed-groups list of the window whose
        /// Add asked, and goes out as an `AllowedGroupAdd` delta.
        #[test]
        fn a_group_pick_adds_to_the_allowed_groups_list() -> Result<(), TestError> {
            let here = region(0xA1, "Alpha");
            let mut app = region_app();
            stand_in(&mut app, &here);
            open(&mut app);

            let add = app
                .world_mut()
                .query::<(Entity, &AboutRegionAction)>()
                .iter(app.world())
                .find_map(|(entity, action)| {
                    matches!(action, AboutRegionAction::AddAllowedGroup).then_some(entity)
                })
                .ok_or("the allowed-groups list has no Add button")?;

            let chosen = GroupKey::from(Uuid::from_u128(0x00C0_FFEE));
            app.world_mut().write_message(GroupPicked {
                requester: add,
                group: Some(chosen),
                name: "Cartographers".to_owned(),
            });
            app.update();
            app.update();

            let posted: Vec<SlCommand> = app
                .world_mut()
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .collect();
            assert!(
                posted.iter().any(|command| matches!(
                    &command.0,
                    Command::UpdateEstateAccess {
                        delta: EstateAccessDelta::AllowedGroupAdd,
                        target: OwnerKey::Group(group),
                    } if *group == chosen
                )),
                "the pick posted no allowed-group add: {posted:?}"
            );
            let listed = app
                .world_mut()
                .query::<&AboutRegionState>()
                .iter(app.world())
                .any(|state| state.allowed_groups.contains(&chosen.uuid()));
            assert!(listed, "the pick never reached the window's own list");
            // The picker already knew the name, so the row does not have to
            // wait on a `UUIDGroupNameRequest` to stop reading as a uuid.
            assert_eq!(
                app.world().resource::<GroupsModel>().group_name(chosen),
                Some("Cartographers")
            );
            Ok(())
        }
    }
}
