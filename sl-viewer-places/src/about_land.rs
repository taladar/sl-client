//! The **About Land** floater (`viewer-parcel-options-general` +
//! `viewer-parcel-options-access-media`): the parcel information surface, all
//! nine reference tabs — **General**, **Covenant**, **Objects**, **Options**,
//! **Media**, **Sound**, **Access**, **Experiences**, **Environment**.
//!
//! # One window per parcel
//!
//! The floater opens on a **particular parcel** ([`OpenAboutLand`]) — the parcel
//! the top-bar location read-out was clicked on (the agent's current parcel), or
//! the parcel a land-pie right-click landed on — and each parcel gets **its own
//! window**, keyed by [`ScopedParcelId`] (the circuit and the region-local id,
//! so the same local id in two regions is two subjects). Everything the window
//! knows lives on its root entity as components, and closing it ends that
//! instance.
//!
//! The reference keeps `LLFloaterLand` a singleton, because it only ever opens
//! on the parcel the agent is standing in. This viewer opens About Land on a
//! parcel it is *not* standing in — a land-pie click across the road, and in
//! time a search hit or a place profile — so comparing two parcels is a real
//! thing to want. That divergence is a deliberate decision, recorded in
//! `viewer-keyed-floater-audit`.
//!
//! A subject-keyed window persists no geometry (the scaffold's rule: a window
//! per subject has no stable identity to remember one under), so unlike the
//! singleton this replaced it needs no persistence exemption.
//!
//! A land-pie open names a **point**, not a parcel, so its window starts under a
//! provisional key and is re-keyed when the simulator says which parcel that
//! point is in — and folds into the parcel's existing window if there already is
//! one.
//!
//! # Build once, update in place (no despawn)
//!
//! Every tab's structure is spawned **once**, when the window opens, and never
//! torn down while it lives.
//! Replies update values *in place*: value labels via `set_value_node`,
//! checkbox ticks by moving the `Checked` the skin selects on, combos by
//! writing their
//! [`ComboSelection`](crate::ui_combo), edit fields by seeding
//! `EditableText::editor_mut().set_text` on a fresh subject, and the three
//! variable lists (object owners, allow, ban) through the **table widget**
//! ([`crate::ui_table`]) — a bounded, scrolling viewport that pools and binds its
//! rows, never despawning them. This is the group-profile floater's discipline:
//! churn is the root cause of the profile despawn panics (`never-hide-errors`).
//!
//! # Editing and disabled controls
//!
//! Editable controls mutate a single [`ParcelUpdate`] draft, seeded at open; the
//! **Apply** button commits it with [`Command::UpdateParcel`], and the access
//! **Add** / **Remove** buttons rewrite a list with
//! [`Command::UpdateParcelAccessList`]. When the agent does not own the parcel
//! (or the floater is the read-only "place profile" view) every editable control
//! carries [`bevy::ui::InteractionDisabled`] — the widgets grey out and refuse
//! input — and the write buttons hide. Controls with no protocol write path
//! (per-parcel media type / size / loop, the avatar-sound toggles, per-parcel
//! experiences, environment editing) are shown as **permanently disabled**
//! controls reflecting the grid's value, not as prose notes.
//!
//! Reference (Firestorm, read-only): `llfloaterland`, `llpanelland*`; the
//! `ParcelPropertiesUpdate`, `ParcelAccessListUpdate` messages.

use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_core::skin::{TEXT_CLASS, text_role};

use crate::skin_palette::SkinPalette;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::ValueChange;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AgentKey, Asset, AssetKey, AssetType, CircuitId, Command, EstateCovenant, LandArea,
    LindenAmount, Maturity, OwnerKey, ParcelAccessEntry, ParcelAccessFlags, ParcelAccessScope,
    ParcelCategory, ParcelFlags, ParcelInfo, ParcelMediaUpdateInfo, ParcelObjectOwner,
    ParcelObjectOwnersPart, ParcelReturnType, ParcelStatus, ParcelUpdate, ProductType,
    RegionCoordinates, RegionFlags, RegionLocalParcelId, ScopedParcelId, SlAgentParcel, SlCommand,
    SlCurrentRegion, SlEvent, SlIdentity, SlParcel, SlRegionIdentity, SlSessionEvent, TextureKey,
    Uuid, Vector, group_powers,
};
use sl_viewer_ui_core::double_click::DoubleClickWindow;

use crate::edit_fields::{FieldSeed, seed_field_deferred, seed_one_field, set_combo};
use crate::floater::{
    Floater, FloaterCaps, FloaterCommand, FloaterHost, FloaterKey, FloaterOp, FloaterSpec,
    FloaterSystems, KeyedFloaterOpen, KeyedFloaters, host_floater,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::{AvatarPicked, OpenAvatarPicker};
use crate::intents::{BeginTeleportFlow, TeleportTarget, issue_teleport};
use crate::intents::{GroupPicked, OpenGroupPicker};
use crate::intents::{OpenAvatarProfile, OpenGroupProfile};
use crate::intents::{OpenTexturePicker, PickerKind, TexturePicked};
use crate::inventory_properties::format_unix_date;
use crate::land_environment::{
    LandEnvironmentPlugin, LandEnvironmentSubject, LandPanelKind, show_sample_land_environment,
    spawn_land_environment_panel,
};
use crate::name_revisions::{NameRevisions, ViewBuilt};
use crate::notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use crate::social::GroupsModel;
use crate::ui::{column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use crate::ui_font::UiFont;
use crate::ui_name_link::{NameLink, NameLinkSpec, NameTarget, set_name_link, spawn_name_link};
use crate::ui_spawn::{self, ButtonSpec, LabeledRowSpec, UiLabel, spawn_button};
use crate::ui_spinner::{FieldCommits, SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_tab::{
    DEFAULT_ELLIPSIS, TabContainerHandle, TabPlacement, TabSpec, fill_tab_container,
    spawn_tab_container,
};
use crate::ui_table::{
    TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableSelectionMode, TableSpec,
    TableState, set_table_cell, spawn_table, spawn_table_row,
};
use crate::ui_text::set_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use crate::world_api::AgentRegionPosition;
use crate::world_api::AvatarState;
use crate::world_api::SelectionSet;
use crate::world_api::rlv::{RlvDisplayRules, RlvParcelAccess};
use crate::world_api::rlv_gate::RlvGate;
use sl_viewer_social::AgentGodLevel;

mod transactions;

pub use transactions::{KnownParcels, PassBans, pass_offered};

/// A leased parcel of the test agent's, for the tests of the windows About
/// Land opens.
#[cfg(test)]
pub(crate) fn test_parcel() -> ParcelInfo {
    tests::instances::own_parcel(0)
}

/// The floater's body font size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// A read value's text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dim label / secondary text colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A refused control's text — the disabled role, which this spelled out
/// longhand.
const DISABLED_COLOR: Color = SkinPalette::FALLBACK.text_disabled;

/// An action button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);

/// An action button's border.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// The bounded height of each list (object owners, allow, ban), in logical
/// pixels — the widget scrolls beyond it rather than growing the tab.
const LIST_HEIGHT: f32 = 150.0;

/// One list row's height, in logical pixels.
const ROW_HEIGHT: f32 = 22.0;

/// The focus stop the Environment tab's land panel starts its run of tab
/// indices at, clear of the other tabs' controls.
const ENV_TAB_INDEX: i32 = 30;

/// The avatar-picker **field** name for the allow list's Add — which of this
/// window's pickers it is (see `OpenAvatarPicker::field`); the window it was
/// pressed in is the other half of that picker's identity.
const PICK_ALLOW: &str = "about-land-allow";

/// The avatar-picker field name for the ban list's Add.
const PICK_BAN: &str = "about-land-ban";

/// The **group**-picker field name for the General tab's group Set… (see
/// `OpenGroupPicker::field`).
const PICK_GROUP: &str = "about-land-group";

/// The confirmation before returning the objects of one owner — the parcel
/// owner's (another resident's), or the resident picked from the owner list.
const RETURN_OWNED_BY_USER: TemplateRef<OkCancel> = TemplateRef::new("ReturnObjectsOwnedByUser");

/// The confirmation before returning this resident's own objects from their own
/// parcel.
const RETURN_OWNED_BY_SELF: TemplateRef<OkCancel> = TemplateRef::new("ReturnObjectsOwnedBySelf");

/// The confirmation before returning the objects set to (or deeded to) a group.
const RETURN_DEEDED_TO_GROUP: TemplateRef<OkCancel> =
    TemplateRef::new("ReturnObjectsDeededToGroup");

/// The confirmation before returning everyone else's objects from this
/// resident's own parcel.
const RETURN_NOT_OWNED_BY_SELF: TemplateRef<OkCancel> =
    TemplateRef::new("ReturnObjectsNotOwnedBySelf");

/// The confirmation before returning everyone else's objects from another
/// resident's parcel.
const RETURN_NOT_OWNED_BY_USER: TemplateRef<OkCancel> =
    TemplateRef::new("ReturnObjectsNotOwnedByUser");

/// The confirmation before returning the objects not set to the group from a
/// group-owned parcel.
const RETURN_NOT_OWNED_BY_GROUP: TemplateRef<OkCancel> =
    TemplateRef::new("ReturnObjectsNotOwnedByGroup");

/// The Access tab's "Sell passes to" choices, in combo order: anyone, or only
/// the parcel's group.
const PASS_TO_KEYS: &[&str] = &["about-land-pass-to-anyone", "about-land-pass-to-group"];

/// The object-owners table: type, name, object count, most recent rez.
const OWNERS_TABLE: TableSpec = TableSpec {
    element: "about-land-owners",
    // One owner at a time, as the reference's list: the pick is highlighted
    // and is what Return objects… returns.
    selection: TableSelectionMode::Single,
    columns: &[
        TableColumn {
            header_key: "about-land-owners-type",
            token: "type",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 80.0 },
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "about-land-owners-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: false,
        },
        TableColumn {
            header_key: "about-land-owners-count",
            token: "count",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 60.0 },
            align: TableAlign::End,
            sortable: false,
        },
        TableColumn {
            header_key: "about-land-owners-most-recent",
            token: "most-recent",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 115.0 },
            align: TableAlign::Start,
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
};

/// The allow-list table.
const ALLOW_TABLE: TableSpec = access_table("about-land-allow");

/// The ban-list table (same shape).
const BAN_TABLE: TableSpec = access_table("about-land-ban");

/// The shared column layout of the allow / ban tables, parameterised by element.
const fn access_table(element: &'static str) -> TableSpec {
    TableSpec {
        element,
        selection: TableSelectionMode::None,
        columns: &[
            TableColumn {
                header_key: "about-land-access-name",
                token: "name",
                kind: TableColumnKind::Text,
                width: TableColumnWidth::Flex(1.0),
                align: TableAlign::Start,
                sortable: false,
            },
            TableColumn {
                header_key: "about-land-access-expiry",
                token: "expiry",
                kind: TableColumnKind::Text,
                width: TableColumnWidth::Fixed { default: 90.0 },
                align: TableAlign::Start,
                sortable: false,
            },
            TableColumn {
                header_key: "about-land-access-remove",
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

// ---------------------------------------------------------------------------
// Open request.
// ---------------------------------------------------------------------------

/// The open request and its subject live in the shared intents crate: the Land
/// tool asks for this window too, and a crate that only *asks* must not have to
/// depend on the one that answers.
pub use crate::intents::{AboutLandSubject, OpenAboutLand};

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The floater's data model — **one per window** (see the module header), on
/// the window's root entity.
#[derive(Component, Debug, Default)]
struct AboutLandState {
    /// The parcel currently bound, or `None` before the first open.
    target: Option<RegionLocalParcelId>,
    /// Whether the floater is in read-only "place profile" mode.
    read_only: bool,
    /// Whether the agent may edit the bound parcel. Fixed at open.
    can_edit: bool,
    /// The circuit the subject was bound on. A window whose circuit is no
    /// longer the agent's is showing a parcel in a region that has been left:
    /// the same region-local id on the new circuit is a *different* parcel, so
    /// nothing may be published from it (see the Environment tab).
    bound_circuit: Option<CircuitId>,
    /// The bound parcel's properties, or `None` until they resolve.
    parcel: Option<ParcelInfo>,
    /// The parcel's dwell (traffic), or `None` until the reply arrives.
    dwell: Option<f32>,
    /// The parcel's media settings (type / desc / size / loop), or `None` until a
    /// `ParcelMediaUpdate` arrives.
    media: Option<ParcelMediaUpdateInfo>,
    /// The estate covenant summary.
    covenant: Option<EstateCovenant>,
    /// The decoded covenant notecard text.
    covenant_text: Option<String>,
    /// The covenant notecard asset id awaited.
    covenant_pending: Option<Uuid>,
    /// The per-owner object tallies — accumulated, since a tally answered by
    /// packet may arrive in several.
    owners: Vec<ParcelObjectOwner>,
    /// Where the tally request stands.
    tally: TallyStatus,
    /// The status line last written, as `(status, owners listed)` — so the
    /// line is rewritten only when what it says changes.
    shown_tally: Option<(TallyStatus, bool)>,
    /// The parcel's allow list.
    access_allow: Vec<ParcelAccessEntry>,
    /// The parcel's ban list.
    access_ban: Vec<ParcelAccessEntry>,
    /// The pending edit draft, seeded at open; **Apply** commits it.
    draft: ParcelUpdate,
    /// The record [`draft`](Self::draft) was last seeded or merged from — the
    /// **base** of the three-way merge, and `None` until the subject resolves
    /// (which is also what "the draft is not seeded yet" means).
    ///
    /// A draft field that still equals its base is one this resident has not
    /// edited, so an arriving record owns it; a field that has moved away is a
    /// pending edit and is kept. See [`ParcelUpdate::merge_unedited`].
    seeded: Option<ParcelUpdate>,
    /// What the six text fields were last written with, or `None` before the
    /// first write.
    ///
    /// The text fields are not mirrored into [`draft`](Self::draft) until
    /// **Apply** reads them, so the draft's merge cannot see typing in flight
    /// and this is what does. A widget still reading exactly what it was last
    /// given is one nobody has typed in; anything else is the resident's.
    /// Compared against the *widget*, so it must be what the widget was given
    /// and not the merge's base, which has already advanced by then.
    shown_fields: Option<FieldText>,
    /// Bumped when the object-owner tally changes, to rebuild its table view.
    owners_revision: u64,
    /// The owner picked in the object-owners table, whose objects are
    /// highlighted and whom **Return objects…** returns — the reference's
    /// `mSelectedOwners`, cleared with the list.
    selected_owner: Option<OwnerKey>,
    /// The owners table's selection revision this window last read.
    owners_selection_read: u64,
    /// The owner row pressed last and when, for the double-click that opens
    /// the owner's profile (rows are pooled, so the owner is the identity).
    owner_click: Option<(OwnerKey, f64)>,
    /// The Access tab's "Sell passes to" choice: `true` for the group. Only the
    /// window keeps it — the reference's combo is a view of the flags, not a
    /// flag of its own: choosing the group clears `USE_ACCESS_GROUP`.
    pass_to_group: bool,
    /// What the autoreturn field was last given, or `None` before the first
    /// write — so a record arriving mid-typing does not overwrite the typing
    /// (see [`seed_one_field`]).
    shown_autoreturn: Option<String>,
    /// Bumped when the allow list changes.
    allow_revision: u64,
    /// Bumped when the ban list changes.
    ban_revision: u64,
    /// The `ParcelPropertiesRequest` sequence id awaited when opening on a point
    /// (a land-pie click): the reply with this echoed `sequence_id` binds the
    /// subject. `None` once bound, or when opened on a known parcel.
    pending_sequence: Option<i32>,
}

/// A monotonic source of `ParcelPropertiesRequest` sequence ids, shared by every
/// About Land window.
///
/// Per-window counters would hand two windows the same id, and the id is the
/// only thing that says which window's question a `ParcelProperties` reply
/// answers.
///
/// The ids count **down** from [`ABOUT_LAND_SEQ_ID`]. Second Life numbers the
/// parcel pushes it sends the agent unasked 0, 1, 2, … for the session
/// (measured by `parcel-crossing`, `book/src/gridspec/land.md`), so an About
/// Land counter running up from 1 met them, and a parcel crossing could answer
/// a window's question with the wrong parcel. The reference viewer keeps its
/// own requests negative for the same reason.
#[derive(Resource, Debug)]
struct LandSequence(i32);

impl Default for LandSequence {
    fn default() -> Self {
        Self(ABOUT_LAND_SEQ_ID)
    }
}

impl LandSequence {
    /// The next sequence id — never repeated while the session lives.
    const fn next(&mut self) -> i32 {
        let id = self.0;
        self.0 = self.0.wrapping_sub(1);
        id
    }
}

/// The first About Land `ParcelPropertiesRequest` sequence id: below the land
/// tool's range (which counts down from -10000) and the reference viewer's
/// own constants (down to -50000), and clear of the grid's unsolicited pushes
/// (0 and up).
const ABOUT_LAND_SEQ_ID: i32 = -100_000;

/// How long a window's object-owner tally may stay unanswered before the next
/// window's request goes out, in seconds.
const OWNER_TALLY_TIMEOUT_SECONDS: f64 = 8.0;

/// The windows waiting for an object-owner tally, oldest first, and the one
/// question outstanding on each circuit.
///
/// `ParcelObjectOwnersReply` carries **nothing but the owners** — not the
/// parcel, not a sequence id (see the wire template) — so the only thing that
/// says whose question a reply answers is the circuit it arrived on. One request
/// is outstanding per circuit; every reply on that circuit while it is belongs
/// to the window that asked. Two windows on parcels of one region therefore
/// still take turns, which the Objects tab says rather than showing an empty
/// table (`TallyStatus::Waiting`). Filed as
/// `viewer-parcel-object-owners-uncorrelated`.
///
/// A turn ends when the reply says it is whole (the event-queue form, one
/// document), when the window closes, or at the deadline. A packet reply cannot
/// end it early: a simulator may split a long tally over several packets and
/// mark none of them the last, and a lost one is resent seconds later — ending
/// the turn on a quiet gap would hand that packet to the next window.
#[derive(Resource, Debug, Default)]
struct OwnerTallyQueue {
    /// The windows still to ask for, with the parcel each is about.
    waiting: std::collections::VecDeque<(Entity, ScopedParcelId)>,
    /// The question outstanding on each circuit.
    asking: std::collections::HashMap<CircuitId, AskingTally>,
}

/// The object-owner question outstanding on one circuit.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AskingTally {
    /// The window that asked, and so owns every reply on the circuit.
    window: Entity,
    /// When the turn ends even if the reply never said it was whole.
    deadline: f64,
}

impl OwnerTallyQueue {
    /// Queue `window`'s tally request for `parcel`, replacing any request of
    /// its own it has not been answered yet.
    fn ask(&mut self, window: Entity, parcel: ScopedParcelId) {
        self.waiting.retain(|(waiting, _parcel)| *waiting != window);
        self.waiting.push_back((window, parcel));
    }

    /// Whether `window` owns the tally replies arriving on `circuit` now.
    fn owns_reply(&self, window: Entity, circuit: CircuitId) -> bool {
        self.asking
            .get(&circuit)
            .is_some_and(|asking| asking.window == window)
    }

    /// End the turn on `circuit`: its reply said it was whole.
    fn finish(&mut self, circuit: CircuitId) {
        self.asking.remove(&circuit);
    }

    /// Forget `window` — it closed, or its subject changed.
    fn forget(&mut self, window: Entity) {
        self.waiting.retain(|(waiting, _parcel)| *waiting != window);
        self.asking
            .retain(|_circuit, asking| asking.window != window);
    }
}

/// Where one window's object-owner tally stands — what the Objects tab says
/// beside the owners table, so a tally that has not arrived never reads as a
/// parcel with no objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum TallyStatus {
    /// Nothing asked yet: the window's parcel has not resolved.
    #[default]
    NotAsked,
    /// Queued behind another request on the same region, whose reply could not
    /// be told apart from this one's.
    Waiting,
    /// Asked, and nothing back yet.
    Searching,
    /// The tally (or the first part of it) arrived.
    Answered,
    /// The turn ran out with no reply — the region refused or ignored it.
    Unanswered,
}

impl TallyStatus {
    /// The status line's Fluent key, or `None` for no line: nothing asked, or a
    /// tally the table itself shows.
    const fn message_key(self, owners_listed: bool) -> Option<&'static str> {
        match self {
            Self::NotAsked => None,
            Self::Waiting => Some("about-land-owners-waiting"),
            Self::Searching => Some("about-land-owners-searching"),
            Self::Answered if owners_listed => None,
            Self::Answered => Some("about-land-owners-empty"),
            Self::Unanswered => Some("about-land-owners-unanswered"),
        }
    }
}

/// The three classes of object the Objects tab counts, shows and returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectClass {
    /// The parcel owner's own objects.
    Owner,
    /// The objects set to the parcel's group.
    Group,
    /// Everybody else's.
    Other,
}

impl ObjectClass {
    /// The class's `ReturnType` on the wire — the reference's `RT_OWNER`,
    /// `RT_GROUP` and `RT_OTHER`.
    const fn return_type(self) -> ParcelReturnType {
        match self {
            Self::Owner => ParcelReturnType::OWNER,
            Self::Group => ParcelReturnType::GROUP,
            Self::Other => ParcelReturnType::OTHER,
        }
    }

    /// How many of the parcel's objects are of this class.
    const fn count(self, parcel: &ParcelInfo) -> i32 {
        match self {
            Self::Owner => parcel.owner_prims,
            Self::Group => parcel.group_prims,
            Self::Other => parcel.other_prims,
        }
    }

    /// The tag in the class's buttons' test ids.
    const fn token(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Group => "group",
            Self::Other => "other",
        }
    }
}

/// Which classes of object the agent may show and return on a window's parcel
/// — the reference's `LLViewerParcelMgr::isParcelModifiableByAgent` with each
/// class's group power: the owner of a leased parcel may return every class,
/// and on a group-owned parcel each class takes its own power in the owning
/// group; a god may return every class anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ReturnRights {
    /// The parcel owner's objects (`GP_LAND_RETURN_GROUP_OWNED`).
    owner: bool,
    /// The objects set to the group (`GP_LAND_RETURN_GROUP_SET`).
    group: bool,
    /// Everybody else's (`GP_LAND_RETURN_NON_GROUP`).
    other: bool,
}

impl ReturnRights {
    /// The agent's rights on `state`'s parcel: none before the parcel resolves
    /// and none in the read-only place-profile mode.
    fn of(state: &AboutLandState, agent: Option<AgentKey>, standing: AgentStanding<'_>) -> Self {
        let (Some(parcel), Some(agent)) = (&state.parcel, agent) else {
            return Self::default();
        };
        if state.read_only {
            return Self::default();
        }
        let groups = standing.groups;
        // A god may return anything, leased or not
        // (`LLViewerParcelMgr::isParcelOwnedByAgent`).
        let may = |power: u64| {
            standing.god
                || match parcel.owner {
                    // An agent-owned parcel is the owner's only while leased, as the
                    // reference's check adds.
                    OwnerKey::Agent(owner) => {
                        owner == agent && parcel.status == ParcelStatus::Leased
                    }
                    OwnerKey::Group(group) => groups.has_power(group, power),
                }
        };
        Self {
            owner: may(group_powers::LAND_RETURN_GROUP_OWNED),
            group: may(group_powers::LAND_RETURN_GROUP_SET),
            other: may(group_powers::LAND_RETURN_NON_GROUP),
        }
    }

    /// Whether the agent may show and return `class`.
    const fn allows(self, class: ObjectClass) -> bool {
        match class {
            ObjectClass::Owner => self.owner,
            ObjectClass::Group => self.group,
            ObjectClass::Other => self.other,
        }
    }

    /// Whether the agent may return anything here — what opens the autoreturn
    /// field and the owner list's return.
    const fn any(self) -> bool {
        self.owner || self.group || self.other
    }
}

/// What the agent's rights over land rest on besides the parcel: its groups'
/// powers and whether it is a god.
#[derive(Clone, Copy)]
struct AgentStanding<'a> {
    /// The agent's group memberships and powers.
    groups: &'a GroupsModel,
    /// Whether the simulator has granted the agent god powers.
    god: bool,
}

impl<'a> AgentStanding<'a> {
    /// The standing read from the roster and the god level — no god in a host
    /// without the notices, which keeps no level.
    fn of(groups: &'a GroupsModel, god: Option<&AgentGodLevel>) -> Self {
        Self {
            groups,
            god: god.is_some_and(|level| level.is_god()),
        }
    }
}

/// A return waiting on its confirmation: what goes out on **OK**.
#[derive(Debug, Clone)]
struct PendingReturn {
    /// The window that asked.
    window: Entity,
    /// The confirmation raised for it.
    confirm: TemplateRef<OkCancel>,
    /// The return to send.
    command: Command,
    /// The notice that says it was sent, as the reference posts it.
    notice: ShowNotification,
}

/// The return confirmation in flight, if any.
///
/// One slot for the whole viewer, as Top Objects keeps: the confirmations are
/// modal alerts, and a [`NotificationResponse`] names the template rather than
/// the window that raised it.
#[derive(Resource, Debug, Default)]
struct AboutLandConfirm(Option<PendingReturn>);

impl AboutLandState {
    /// Clear the model for a fresh open (subject not yet bound).
    fn reset(&mut self, read_only: bool) {
        self.target = None;
        self.read_only = read_only;
        self.can_edit = false;
        self.bound_circuit = None;
        self.parcel = None;
        self.dwell = None;
        self.media = None;
        self.covenant = None;
        self.covenant_text = None;
        self.covenant_pending = None;
        self.owners = Vec::new();
        self.tally = TallyStatus::NotAsked;
        self.clear_access_lists();
        self.draft = ParcelUpdate::default();
        self.seeded = None;
        self.shown_fields = None;
        self.pending_sequence = None;
        self.owners_revision = self.owners_revision.wrapping_add(1);
        self.selected_owner = None;
        self.owner_click = None;
        self.pass_to_group = false;
        self.shown_autoreturn = None;
    }

    /// Empty both access lists and bump their revisions.
    ///
    /// A reply to `RequestParcelAccessList` arrives as **one or more** packets
    /// that [`merge_access_reply`] *unions* into the list, so the accumulator
    /// has to be emptied when the list is requested — not when a packet lands.
    fn clear_access_lists(&mut self) {
        self.access_allow = Vec::new();
        self.access_ban = Vec::new();
        self.allow_revision = self.allow_revision.wrapping_add(1);
        self.ban_revision = self.ban_revision.wrapping_add(1);
    }

    /// Bind the resolved parcel as the subject (from a known id, or a point
    /// reply), computing the edit rights.
    fn bind(&mut self, parcel: ParcelInfo, identity: &SlIdentity) {
        self.rebind_rights(&parcel, identity);
        self.bound_circuit = identity.circuit_id;
        self.target = Some(parcel.local_id);
        self.pending_sequence = None;
        self.parcel = Some(parcel);
        self.seed_draft();
    }

    /// Recompute whether the agent may edit the bound parcel — at bind, and
    /// again when a re-open changes the window's mode.
    fn rebind_rights(&mut self, parcel: &ParcelInfo, identity: &SlIdentity) {
        self.can_edit = !self.read_only
            && identity.agent_id.is_some_and(|agent| match parcel.owner {
                OwnerKey::Agent(owner) => owner == agent,
                OwnerKey::Group(_group) => false,
            });
    }

    /// Seed the edit [`draft`](Self::draft) from the parcel, once per open.
    fn seed_draft(&mut self) {
        if self.seeded.is_some() {
            return;
        }
        if let Some(parcel) = &self.parcel {
            self.draft = parcel.to_update();
            self.seeded = Some(self.draft.clone());
        }
    }

    /// Fold a freshly arrived record into the draft, keeping this resident's
    /// pending edits and taking the grid's word for everything else.
    ///
    /// Returns whether any draft field moved, so the caller can re-seed the
    /// text fields that follow it.
    ///
    /// Every `ParcelProperties` for the bound parcel comes through here, not
    /// only the sequence-zero pushes another resident's save produces. Three
    /// things arrive on this path and the merge is the right answer to all of
    /// them, which is why none of them is special-cased: a foreign push (carry
    /// their change), the echo of this floater's own **Apply** (agrees with
    /// the draft, so nothing moves), and an ordinary refresh. Telling them
    /// apart is not possible anyway — the echo the update's `flags` ask for
    /// comes back with `sequence_id: 0`, the very value that marks an
    /// unsolicited push.
    fn merge_parcel(&mut self, parcel: &ParcelInfo) -> bool {
        self.merge_update(parcel.to_update())
    }

    /// The half of [`merge_parcel`](Self::merge_parcel) that does not need a
    /// whole [`ParcelInfo`] to exercise.
    fn merge_update(&mut self, fresh: ParcelUpdate) -> bool {
        let Some(base) = self.seeded.as_ref() else {
            // Not seeded yet: there is no base to merge against, and
            // `seed_draft` is what establishes one.
            return false;
        };
        let moved = self.draft.merge_unedited(base, &fresh);
        self.seeded = Some(fresh);
        moved
    }

    /// The scoped id for the bound parcel, given the current circuit.
    fn scoped(&self, identity: &SlIdentity) -> Option<ScopedParcelId> {
        Some(ScopedParcelId::new(identity.circuit_id?, self.target?))
    }

    /// Whether the window's parcel is in the region the agent is in — false
    /// for a window a teleport left behind, whose parcel id now names another
    /// region's parcel.
    fn is_on_agent_region(&self, identity: &SlIdentity) -> bool {
        self.bound_circuit.is_some() && self.bound_circuit == identity.circuit_id
    }
}

/// The six About Land text fields, rendered.
///
/// Both what a pass is about to write and what the previous pass wrote, so the
/// two can be compared field by field — see
/// [`AboutLandState::shown_fields`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct FieldText {
    /// The parcel name.
    name: String,
    /// The parcel description.
    description: String,
    /// The streaming media URL, empty for none.
    media_url: String,
    /// The streaming music URL, empty for none.
    music_url: String,
    /// The parcel pass price in L$.
    pass_price: String,
    /// The parcel pass duration in hours.
    pass_hours: String,
}

impl FieldText {
    /// Render a draft's six editable text values.
    fn from_draft(draft: &ParcelUpdate) -> Self {
        Self {
            name: draft.name.clone(),
            description: draft.description.clone(),
            media_url: url_text(draft.media_url.as_ref()),
            music_url: url_text(draft.music_url.as_ref()),
            pass_price: draft.pass_price.0.to_string(),
            pass_hours: format!("{:.2}", draft.pass_hours),
        }
    }
}

/// Which sub-panels need an in-place value refresh this frame, for one window.
#[derive(Component, Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one independent dirty flag per in-place refresh pass"
)]
struct AboutLandDirty {
    /// How much of the edit fields' text to seed from the draft.
    seed_fields: FieldSeed,
    /// The write controls' enable state / visibility (a rights change).
    controls: bool,
    /// The General tab's read-only values.
    general_values: bool,
    /// The Options / Media / Sound editable + read-only controls.
    editable_values: bool,
    /// The Covenant tab's values.
    covenant_values: bool,
    /// The Objects tab's counts.
    objects_values: bool,
    /// The Environment tab's read-only summary.
    environment_values: bool,
}

impl AboutLandDirty {
    /// Mark every sub-panel dirty (on a fresh open).
    const fn mark_all(&mut self) {
        self.seed_fields = FieldSeed::All;
        self.controls = true;
        self.general_values = true;
        self.editable_values = true;
        self.covenant_values = true;
        self.objects_values = true;
        self.environment_values = true;
    }
}

// ---------------------------------------------------------------------------
// Table view models.
// ---------------------------------------------------------------------------

/// A resolved object-owner row.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct OwnerRowData {
    /// The owner-kind label (Resident / Group).
    kind: String,
    /// The resolved owner name.
    name: String,
    /// The object count.
    count: String,
    /// When the owner's most recent object here was rezzed — empty where the
    /// grid did not say (a reply by packet never does).
    most_recent: String,
}

/// The object-owners table view (rebuilt when the tally or names change), for
/// one window.
#[derive(Component, Debug, Default)]
struct OwnersView {
    /// The rows in display order.
    rows: Vec<OwnerRowData>,
}

/// A resolved access-list row.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct AccessRowData {
    /// The resident agent id (for removal).
    id: Uuid,
    /// The resolved resident name.
    name: String,
    /// The pass-expiry display.
    expiry: String,
}

/// The allow-list table view, for one window.
#[derive(Component, Debug, Default)]
struct AllowView {
    /// The rows in display order.
    rows: Vec<AccessRowData>,
}

/// The ban-list table view, for one window.
#[derive(Component, Debug, Default)]
struct BanView {
    /// The rows in display order.
    rows: Vec<AccessRowData>,
}

/// What each of one window's three name-resolving views was last built from.
///
/// Beside the views, not inside them — see [`ViewBuilt`].
#[derive(Component, Debug, Default)]
struct AboutLandBuilt {
    /// The object-owners table.
    owners: ViewBuilt,
    /// The allow list.
    allow: ViewBuilt,
    /// The ban list.
    ban: ViewBuilt,
}

// ---------------------------------------------------------------------------
// Handles.
// ---------------------------------------------------------------------------

/// The retained handles of the General tab.
#[derive(Debug, Default)]
struct GeneralHandles {
    /// The parcel-name edit field.
    name_field: Option<Entity>,
    /// The description edit field.
    desc_field: Option<Entity>,
    /// The parcel-id value node.
    parcel_id: Option<Entity>,
    /// The land-type value node.
    land_type: Option<Entity>,
    /// The content-rating value node.
    rating: Option<Entity>,
    /// The owner-name value node (inside a clickable link button).
    owner: Option<Entity>,
    /// The group-name value node (inside a clickable link button).
    group: Option<Entity>,
    /// The area value node.
    area: Option<Entity>,
    /// The claim-date value node.
    claimed: Option<Entity>,
    /// The dwell / traffic value node.
    traffic: Option<Entity>,
    /// The sale-state value node.
    for_sale: Option<Entity>,
    /// The sale, deed, buy and release controls.
    transactions: transactions::TransactionHandles,
}

/// The retained handles of the Covenant tab.
#[derive(Debug, Default)]
struct CovenantHandles {
    /// The estate-name value node.
    estate: Option<Entity>,
    /// The estate-owner value node.
    estate_owner: Option<Entity>,
    /// The covenant-text value node.
    text: Option<Entity>,
    /// The covenant last-modified value node.
    timestamp: Option<Entity>,
    /// The region-name value node.
    region: Option<Entity>,
    /// The region-type value node.
    region_type: Option<Entity>,
    /// The region content-rating value node.
    region_rating: Option<Entity>,
    /// The resale-clause value node.
    resale: Option<Entity>,
    /// The subdivide-clause value node.
    subdivide: Option<Entity>,
}

/// The retained handles of the Objects tab.
#[derive(Debug, Default)]
struct ObjectHandles {
    /// The region-capacity value node.
    region_capacity: Option<Entity>,
    /// The parcel-capacity value node.
    parcel_capacity: Option<Entity>,
    /// The parcel land-impact value node.
    parcel_impact: Option<Entity>,
    /// The owner-object-count value node.
    owner_objects: Option<Entity>,
    /// The group-object-count value node.
    group_objects: Option<Entity>,
    /// The other-object-count value node.
    other_objects: Option<Entity>,
    /// The selected-object-count value node.
    selected_objects: Option<Entity>,
    /// The auto-return-time field, in minutes.
    autoreturn: Option<Entity>,
    /// The owner row's Show button.
    show_owner: Option<Entity>,
    /// The group row's Show button.
    show_group: Option<Entity>,
    /// The other row's Show button.
    show_other: Option<Entity>,
    /// The owner row's Return… button.
    return_owner: Option<Entity>,
    /// The group row's Return… button.
    return_group: Option<Entity>,
    /// The other row's Return… button.
    return_other: Option<Entity>,
    /// The owner list's **Return objects…** button.
    return_listed: Option<Entity>,
    /// The object-owners table's virtual-list viewport.
    owners_viewport: Option<Entity>,
    /// The object-owners table root.
    owners_table: Option<Entity>,
    /// The tally status line beside the Refresh button.
    owners_status: Option<Entity>,
}

/// The retained handles of the Options tab.
#[derive(Debug, Default)]
struct OptionsHandles {
    /// The search-category combo anchor.
    category_combo: Option<Entity>,
    /// The teleport-routing combo anchor.
    landing_combo: Option<Entity>,
    /// The snapshot-texture id value node.
    snapshot_value: Option<Entity>,
    /// The landing-point coordinate value node.
    landing_point: Option<Entity>,
    /// The Teleport button beside the landing point (Firestorm's FIRE-10043).
    teleport: Option<Entity>,
}

/// The retained handles of the Media tab.
#[derive(Debug, Default)]
struct MediaHandles {
    /// The media-URL edit field.
    url_field: Option<Entity>,
    /// The replace-texture id value node.
    texture_value: Option<Entity>,
    /// The read-only media-type value node.
    media_type: Option<Entity>,
    /// The read-only media-size value node.
    media_size: Option<Entity>,
}

/// The retained handles of the Sound tab.
#[derive(Debug, Default)]
struct SoundHandles {
    /// The music-URL edit field.
    music_field: Option<Entity>,
}

/// The retained handles of the Access tab.
#[derive(Debug, Default)]
struct AccessHandles {
    /// The "Sell passes to" combo anchor.
    pass_combo: Option<Entity>,
    /// The pass-price edit field.
    pass_price_field: Option<Entity>,
    /// The pass-hours edit field.
    pass_hours_field: Option<Entity>,
    /// The allow-list table's virtual-list viewport.
    allow_viewport: Option<Entity>,
    /// The allow-list table root.
    allow_table: Option<Entity>,
    /// The ban-list table's virtual-list viewport.
    ban_viewport: Option<Entity>,
    /// The ban-list table root.
    ban_table: Option<Entity>,
}

/// The retained nodes of the Environment tab: the two facts the *parcel*
/// record carries, above the shared land-environment panel that does the
/// editing.
#[derive(Debug, Default)]
struct EnvironmentHandles {
    /// The "parcel overrides allowed" value node.
    override_allowed: Option<Entity>,
    /// The parcel environment-version value node.
    version: Option<Entity>,
    /// The shared land-environment panel, scoped to this window's parcel.
    panel: Option<Entity>,
}

/// What an editable / read-only checkbox reflects.
#[derive(Debug, Clone, Copy)]
enum CheckKind {
    /// Editable: checked ⇒ the flag bit is set in the draft.
    Flag(ParcelFlags),
    /// Editable, inverted: checked ⇒ the flag bit is clear.
    FlagInverted(ParcelFlags),
    /// Editable: the draft's `media_auto_scale` bool.
    MediaAutoScale,
    /// Read-only: whether anyone's avatar sounds play (`any_av_sounds`).
    AnyAvSounds,
    /// Read-only: whether group avatar sounds play (`group_av_sounds`).
    GroupAvSounds,
    /// Read-only: whether the parcel media loops.
    MediaLoop,
}

impl CheckKind {
    /// Whether this control reads as checked for the current `state`.
    fn checked(self, state: &AboutLandState) -> bool {
        let draft = &state.draft;
        match self {
            Self::Flag(flag) => draft.parcel_flags.contains(flag),
            Self::FlagInverted(flag) => !draft.parcel_flags.contains(flag),
            Self::MediaAutoScale => draft.media_auto_scale,
            Self::AnyAvSounds => state
                .parcel
                .as_ref()
                .is_some_and(|p| p.any_av_sounds.unwrap_or(true)),
            Self::GroupAvSounds => state
                .parcel
                .as_ref()
                .is_some_and(|p| p.group_av_sounds.unwrap_or(true)),
            Self::MediaLoop => state.media.as_ref().is_some_and(|m| m.media_loop),
        }
    }

    /// Toggle this control's backing draft value (a no-op for read-only kinds).
    const fn toggle(self, draft: &mut ParcelUpdate) {
        match self {
            Self::Flag(flag) | Self::FlagInverted(flag) => {
                draft.parcel_flags =
                    ParcelFlags::from_bits(draft.parcel_flags.bits() ^ flag.bits());
            }
            Self::MediaAutoScale => draft.media_auto_scale = !draft.media_auto_scale,
            Self::AnyAvSounds | Self::GroupAvSounds | Self::MediaLoop => {}
        }
    }

    /// Whether the control is editable (has a protocol write path).
    const fn editable(self) -> bool {
        matches!(
            self,
            Self::Flag(_) | Self::FlagInverted(_) | Self::MediaAutoScale
        )
    }
}

/// A checkbox on an editable / read-only tab.
///
/// It names the parcel fact the box reflects and nothing else: the box, the
/// tick and the caption are [`spawn_checkbox`]'s, and every one of their looks
/// is the skin's — `:checked` for the tick, `:disabled` for the greying — so
/// there are no text nodes here to hold on to.
#[derive(Component, Debug, Clone, Copy)]
struct AboutLandCheck {
    /// What the checkbox reflects.
    kind: CheckKind,
}

/// A control whose interactivity follows the agent's edit rights: `Owner` is
/// enabled only when the agent owns the parcel; `Never` is always disabled (a
/// read-only reflection of grid data).
#[derive(Component, Debug, Clone, Copy)]
enum EditGate {
    /// Enabled only when the agent owns the parcel and may edit.
    Owner,
    /// Always disabled (no protocol write path).
    Never,
}

/// A marker on every write button (Apply / Add / Set), so their visibility
/// follows the agent's edit rights in one pass.
#[derive(Component, Debug, Clone, Copy)]
struct WriteButton;

/// A per-row access Remove button: which list it targets and the pooled table
/// row it sits in (so a press resolves the current entry via the table view).
#[derive(Component, Debug, Clone, Copy)]
struct RemoveAccessButton {
    /// Which list the row belongs to.
    scope: AccessScope,
    /// The pooled [`VirtualRow`] this button sits in.
    row: Entity,
}

/// Which access list a control targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessScope {
    /// The allow list.
    Allow,
    /// The ban list.
    Ban,
}

impl AccessScope {
    /// The wire scope.
    const fn wire(self) -> ParcelAccessScope {
        match self {
            Self::Allow => ParcelAccessScope::Access,
            Self::Ban => ParcelAccessScope::Ban,
        }
    }
}

/// One window's live entity handles.
#[derive(Component, Debug)]
struct AboutLandUi {
    /// The floater's title text node — rewritten with the parcel's name, so two
    /// windows are tellable apart in the title bar and the window list.
    title_text: Entity,
    /// The General tab's handles.
    general_handles: GeneralHandles,
    /// The Covenant tab's handles.
    covenant_handles: CovenantHandles,
    /// The Objects tab's handles.
    object_handles: ObjectHandles,
    /// The Options tab's handles.
    options_handles: OptionsHandles,
    /// The Media tab's handles.
    media_handles: MediaHandles,
    /// The Sound tab's handles.
    sound_handles: SoundHandles,
    /// The Access tab's handles.
    access_handles: AccessHandles,
    /// The Environment tab's handles.
    environment_handles: EnvironmentHandles,
}

/// A press-dispatch tag on the floater's buttons.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum AboutLandAction {
    /// Commit the edit draft via [`Command::UpdateParcel`].
    Apply,
    /// Re-request the parcel's object-owner tallies.
    RefreshOwners,
    /// Open the texture picker for the snapshot texture.
    PickSnapshot,
    /// Open the texture picker for the media replace-texture.
    PickMediaTexture,
    /// Set the landing point to the agent's current position.
    SetLandingPoint,
    /// Clear the landing point.
    ClearLandingPoint,
    /// Open the group picker to set (or clear) the parcel's group.
    SetGroup,
    /// Open the avatar picker to add to the allow list.
    AddAllowed,
    /// Open the avatar picker to add to the ban list.
    AddBanned,
    /// Highlight one class of the parcel's objects.
    ShowObjects(ObjectClass),
    /// Return one class of the parcel's objects, once confirmed.
    ReturnObjects(ObjectClass),
    /// Return the objects of the owner picked in the owner list, once
    /// confirmed.
    ReturnListedOwner,
    /// Teleport to the parcel's landing point.
    TeleportToLanding,
}

impl AboutLandAction {
    /// Whether the press only reads — allowed in any window, whatever the
    /// agent's rights. The object actions are judged by their own rights
    /// ([`ReturnRights`]) rather than by `can_edit`, which is ownership.
    const fn needs_ownership(self) -> bool {
        !matches!(
            self,
            Self::RefreshOwners
                | Self::ShowObjects(_)
                | Self::ReturnObjects(_)
                | Self::ReturnListedOwner
                | Self::TeleportToLanding
        )
    }
}

/// A marker carrying which pick a texture swatch button opens.
#[derive(Component, Debug, Clone, Copy)]
struct SwatchTexture {
    /// The pick action this swatch triggers.
    action: AboutLandAction,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The plugin wiring the About Land floater into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct AboutLandPlugin;

impl Plugin for AboutLandPlugin {
    fn build(&self, app: &mut App) {
        // The Environment tab is the shared land-environment panel, which the
        // Region / Estate floater hosts too — whichever plugin is built first
        // brings its systems.
        if !app.is_plugin_added::<LandEnvironmentPlugin>() {
            app.add_plugins(LandEnvironmentPlugin);
        }
        // The General tab's Sell Land… opens this window, so it comes with
        // the button.
        if !app.is_plugin_added::<crate::sell_land::SellLandPlugin>() {
            app.add_plugins(crate::sell_land::SellLandPlugin);
        }
        transactions::build(app);
        app.init_resource::<LandSequence>()
            .init_resource::<OwnerTallyQueue>()
            .init_resource::<AboutLandConfirm>()
            // The highlight Show draws, kept with the edit selection; the edit
            // plugin owns it, and a host without one (a test) still answers.
            .init_resource::<SelectionSet>()
            .add_message::<OpenAboutLand>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<BeginTeleportFlow>()
            .add_message::<OpenAvatarProfile>()
            .add_message::<OpenGroupProfile>()
            .add_message::<crate::ui_spinner::SpinnerStepped>()
            .add_systems(
                Update,
                // After the manager's command pass — see `FloaterSystems`: the
                // land pie that opens a parcel also raises whatever it was
                // clicked through, and the later raise wins.
                open_about_land
                    .after(FloaterSystems::Commands)
                    .before(layout_virtual_lists),
            )
            .add_systems(
                Update,
                (
                    (
                        ingest_about_land_events,
                        drive_owner_tallies,
                        update_owner_tally_status,
                        refresh_on_names,
                        seed_edit_fields,
                        update_control_enable,
                        update_general_tab,
                        update_editable_tab,
                        update_covenant_tab,
                        update_objects_tab,
                        update_object_actions,
                        commit_autoreturn,
                    )
                        .chain(),
                    (
                        update_environment_tab,
                        aim_environment_panel,
                        sync_owners_view,
                        follow_owner_selection,
                        sync_allow_view,
                        sync_ban_view,
                        apply_combo_edits,
                        apply_texture_edits,
                        apply_avatar_picks,
                        apply_group_picks,
                    )
                        .chain(),
                )
                    .chain()
                    .after(open_about_land)
                    .before(layout_virtual_lists)
                    .run_if(any_with_component::<AboutLandState>),
            )
            // Not gated on an open window: the answer to a return's
            // confirmation may come after its window closed (the return still
            // goes out, as the reference's callback still sends it), and the
            // highlight is dropped once the last window has gone.
            .add_systems(
                Update,
                (answer_return_confirmations, unhighlight_on_close).after(open_about_land),
            )
            .add_systems(Update, close_land_under_showloc.after(open_about_land))
            .add_systems(
                Update,
                (
                    populate_owner_rows,
                    bind_owner_rows,
                    populate_access_rows,
                    bind_access_rows,
                )
                    .chain()
                    .after(layout_virtual_lists)
                    .run_if(any_with_component::<AboutLandState>),
            );
    }
}

// ---------------------------------------------------------------------------
// Spawn.
// ---------------------------------------------------------------------------

/// The About Land floater's stable [`crate::floater::Floater::id`], the key
/// [`open_about_land`] looks the panel up by.
const ABOUT_LAND_FLOATER_ID: &str = "about-land";

/// The about land floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn about_land_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: ABOUT_LAND_FLOATER_ID,
        title: "About Land".to_owned(),
        position: Vec2::new(360.0, 80.0),
        // Wide enough that the whole nine-tab strip shows rather than
        // scrolling, and tall enough for the tallest tabs (Options, Access)
        // without a scrollbar — at the default font, in English; both still
        // fit a 1280x800 screen from `position`.
        default_size: Some(Vec2::new(890.0, 630.0)),
        min_size: Some(Vec2::new(420.0, 320.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Every tab's retained handles, as [`build_land_content`] returns them — the
/// window's [`AboutLandUi`] less its title, which the content does not own.
#[derive(Debug)]
struct LandTabs {
    /// The General tab's handles.
    general: GeneralHandles,
    /// The Covenant tab's handles.
    covenant: CovenantHandles,
    /// The Objects tab's handles.
    objects: ObjectHandles,
    /// The Options tab's handles.
    options: OptionsHandles,
    /// The Media tab's handles.
    media: MediaHandles,
    /// The Sound tab's handles.
    sound: SoundHandles,
    /// The Access tab's handles.
    access: AccessHandles,
    /// The Environment tab's handles.
    environment: EnvironmentHandles,
}

impl AboutLandUi {
    /// A window's handles: its title text node and the tabs built into it.
    const fn new(title_text: Entity, tabs: LandTabs) -> Self {
        let LandTabs {
            general: general_handles,
            covenant: covenant_handles,
            objects: object_handles,
            options: options_handles,
            media: media_handles,
            sound: sound_handles,
            access: access_handles,
            environment: environment_handles,
        } = tabs;
        Self {
            title_text,
            general_handles,
            covenant_handles,
            object_handles,
            options_handles,
            media_handles,
            sound_handles,
            access_handles,
            environment_handles,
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
fn build_land_content(commands: &mut Commands, content: Entity, font_size: f32) -> LandTabs {
    let labels: Vec<String> = [
        "about-land-tab-general",
        "about-land-tab-covenant",
        "about-land-tab-objects",
        "about-land-tab-options",
        "about-land-tab-media",
        "about-land-tab-sound",
        "about-land-tab-access",
        "about-land-tab-experiences",
        "about-land-tab-environment",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let tabs: TabContainerHandle = spawn_tab_container(
        commands,
        content,
        &TabSpec {
            element: "about-land-tabs",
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

    let general_handles = build_general_tab(commands, panel(0), font_size);
    let covenant_handles = build_covenant_tab(commands, panel(1), font_size);
    let object_handles = build_objects_tab(commands, panel(2), font_size);
    let options_handles = build_options_tab(commands, panel(3), font_size);
    let media_handles = build_media_tab(commands, panel(4), font_size);
    let sound_handles = build_sound_tab(commands, panel(5), font_size);
    let access_handles = build_access_tab(commands, panel(6), font_size);
    build_experiences_tab(commands, panel(7), font_size);
    let environment_handles = build_environment_tab(commands, panel(8), font_size);

    LandTabs {
        general: general_handles,
        covenant: covenant_handles,
        objects: object_handles,
        options: options_handles,
        media: media_handles,
        sound: sound_handles,
        access: access_handles,
        environment: environment_handles,
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The About Land window's gallery / `ui_test` specimen: the live content,
/// built by the same `build_land_content` the viewer's window is (every tab,
/// as the live window builds them all), with the General tab — the one it
/// opens on — showing a parcel the agent may edit. Its fields are seeded as
/// `seed_edit_fields` seeds them, and its values are the live
/// `product_key`, `maturity_key`, [`format_unix_date`] and
/// `format_dwell` renderings of the sample. The Environment tab, which the
/// shared land-environment panel's own plugin composes, is drawn by that
/// panel's systems (`show_sample_environment_tab`).
pub fn spawn_about_land_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    // The buttons' live press observer names these; a host without the plugin
    // (the gallery) would fail its parameter validation on a click. With them
    // present the press finds no window state and does nothing, which is what
    // a specimen's button should do.
    commands.init_resource::<SlIdentity>();
    commands.init_resource::<AgentRegionPosition>();
    commands.init_resource::<OwnerTallyQueue>();
    commands.init_resource::<AboutLandConfirm>();
    commands.init_resource::<SelectionSet>();
    commands.init_resource::<GroupsModel>();
    commands.init_resource::<AvatarState>();
    commands.init_resource::<Messages<OpenAvatarPicker>>();
    commands.init_resource::<Messages<OpenGroupPicker>>();
    commands.init_resource::<Messages<OpenTexturePicker>>();
    commands.init_resource::<Messages<ShowNotification>>();
    commands.init_resource::<Messages<BeginTeleportFlow>>();
    commands.init_resource::<Messages<OpenAvatarProfile>>();
    commands.init_resource::<Messages<OpenGroupProfile>>();

    let tabs = build_land_content(commands, parent, cx.font_size);
    let general = &tabs.general;
    seed_field_deferred(commands, general.name_field, cx.text("Test Parcel"));
    seed_field_deferred(
        commands,
        general.desc_field,
        cx.text("A quiet beach parcel with a public sandbox by the water."),
    );
    let values = [
        (general.parcel_id, 42.to_string()),
        (general.area, 4096.to_string()),
        (general.claimed, format_unix_date(1_700_000_000)),
        (general.traffic, format_dwell(152.5)),
        // The name links resolve through the name caches a specimen host does
        // not run, so the sample names are written where they would land.
        (general.owner, cx.text("Sample Resident")),
        (general.group, cx.text("Example Group")),
    ];
    for (node, value) in values {
        if let Some(node) = node {
            commands.entity(node).insert(Text::new(value));
        }
    }
    let keys = [
        (
            general.land_type,
            product_key(Some(ProductType::FullRegion)),
        ),
        (general.rating, maturity_key(Some(Maturity::Mature))),
        (general.for_sale, "about-land-not-for-sale"),
    ];
    for (node, key) in keys {
        if let Some(node) = node {
            commands.entity(node).insert(Translated::new(key));
        }
    }
    show_sample_environment_tab(commands, &tabs.environment);
    parent
}

/// The specimen's Environment tab: the parcel record's two facts as
/// `update_environment_tab` renders them, and the shared land-environment
/// panel aimed at the sample parcel as `aim_environment_panel` aims it and
/// drawn by that panel's own systems
/// ([`show_sample_land_environment`]) — its plugin composes the panel into
/// this window live, and no specimen host adds it.
fn show_sample_environment_tab(commands: &mut Commands, handles: &EnvironmentHandles) {
    if let Some(node) = handles.override_allowed {
        commands
            .entity(node)
            .insert(Translated::new("about-land-yes"));
    }
    if let Some(node) = handles.version {
        commands.entity(node).insert(Text::new(3.to_string()));
    }
    let Some(panel) = handles.panel else {
        return;
    };
    let subject = LandEnvironmentSubject {
        parcel_id: Some(42),
        live: true,
        editable: true,
        allow_override: true,
        area: LandArea(4096),
    };
    commands.queue(move |world: &mut World| {
        let mut settings = sl_client_bevy::EnvironmentSettings::legacy_windlight_default();
        settings.parcel_id = 42;
        show_sample_land_environment(world, panel, subject, &settings);
    });
}

// ---------------------------------------------------------------------------
// Structure builders.
// ---------------------------------------------------------------------------

/// Build the General tab.
fn build_general_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> GeneralHandles {
    let mut handles = GeneralHandles::default();
    let name_row = spawn_labeled_row(commands, panel, "about-land-name", font_size);
    handles.name_field = Some(spawn_edit_field(
        commands,
        name_row,
        EditFieldShape {
            element: "about-land-name-field",
            kind: TextInputKind::Line,
            width_glyphs: 30.0,
            tab_index: 2,
            max_characters: 63,
        },
        font_size,
    ));
    let id_row = spawn_labeled_row(commands, panel, "about-land-parcel-id", font_size);
    handles.parcel_id = Some(spawn_value_node(commands, id_row, font_size));
    let desc_label = spawn_section_label(commands, panel, "about-land-description", font_size);
    let desc_field = spawn_multiline_field(
        commands,
        panel,
        "about-land-desc-field",
        3.0,
        3,
        255,
        font_size,
    );
    // The section caption above the field is its label.
    commands.entity(desc_field).insert(LabelledBy(desc_label));
    handles.desc_field = Some(desc_field);
    let type_row = spawn_labeled_row(commands, panel, "about-land-type", font_size);
    handles.land_type = Some(spawn_value_node(commands, type_row, font_size));
    let rating_row = spawn_labeled_row(commands, panel, "about-land-rating", font_size);
    handles.rating = Some(spawn_value_node(commands, rating_row, font_size));
    let owner_row = spawn_labeled_row(commands, panel, "about-land-owner", font_size);
    handles.owner = Some(spawn_name_link(
        commands,
        owner_row,
        NameLinkSpec::new("about-land-loading", "about-land-none")
            .with_font_size(font_size)
            .with_group_suffix("about-land-group-owned"),
    ));
    let group_row = spawn_labeled_row(commands, panel, "about-land-group", font_size);
    handles.group = Some(spawn_name_link(
        commands,
        group_row,
        NameLinkSpec::new("about-land-loading", "about-land-none").with_font_size(font_size),
    ));
    // The reference's "Set…" beside the group name. Only the agent's own groups
    // are offered: the simulator refuses a parcel group the owner is not in.
    spawn_action_button(
        commands,
        group_row,
        "about-land-set-group",
        AboutLandAction::SetGroup,
        4,
        true,
        font_size,
    );
    let area_row = spawn_labeled_row(commands, panel, "about-land-area", font_size);
    handles.area = Some(spawn_value_node(commands, area_row, font_size));
    let claimed_row = spawn_labeled_row(commands, panel, "about-land-claimed", font_size);
    handles.claimed = Some(spawn_value_node(commands, claimed_row, font_size));
    let traffic_row = spawn_labeled_row(commands, panel, "about-land-traffic", font_size);
    handles.traffic = Some(spawn_value_node(commands, traffic_row, font_size));
    let sale_row = spawn_labeled_row(commands, panel, "about-land-for-sale", font_size);
    handles.for_sale = Some(spawn_value_node(commands, sale_row, font_size));
    handles.transactions =
        transactions::build_transaction_rows(commands, panel, sale_row, font_size);
    spawn_apply_button(commands, panel, 5, font_size);
    handles
}

/// Build the Covenant tab (read-only).
fn build_covenant_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> CovenantHandles {
    let mut handles = CovenantHandles::default();
    let estate_row = spawn_labeled_row(commands, panel, "about-land-estate", font_size);
    handles.estate = Some(spawn_value_node(commands, estate_row, font_size));
    let owner_row = spawn_labeled_row(commands, panel, "about-land-estate-owner", font_size);
    handles.estate_owner = Some(spawn_value_node(commands, owner_row, font_size));
    handles.text = Some(spawn_value_block(commands, panel, font_size));
    let timestamp_row = spawn_labeled_row(commands, panel, "about-land-last-modified", font_size);
    handles.timestamp = Some(spawn_value_node(commands, timestamp_row, font_size));
    let region_row = spawn_labeled_row(commands, panel, "about-land-region", font_size);
    handles.region = Some(spawn_value_node(commands, region_row, font_size));
    let type_row = spawn_labeled_row(commands, panel, "about-land-region-type", font_size);
    handles.region_type = Some(spawn_value_node(commands, type_row, font_size));
    let rating_row = spawn_labeled_row(commands, panel, "about-land-region-rating", font_size);
    handles.region_rating = Some(spawn_value_node(commands, rating_row, font_size));
    let resale_row = spawn_labeled_row(commands, panel, "about-land-resale", font_size);
    handles.resale = Some(spawn_value_node(commands, resale_row, font_size));
    let subdivide_row = spawn_labeled_row(commands, panel, "about-land-subdivide", font_size);
    handles.subdivide = Some(spawn_value_node(commands, subdivide_row, font_size));
    handles
}

/// Build the Objects tab: the prim counts and the object-owners table.
fn build_objects_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> ObjectHandles {
    let mut handles = ObjectHandles::default();
    let capacity_row = spawn_labeled_row(commands, panel, "about-land-region-capacity", font_size);
    handles.region_capacity = Some(spawn_value_node(commands, capacity_row, font_size));
    let parcel_capacity_row =
        spawn_labeled_row(commands, panel, "about-land-parcel-capacity", font_size);
    handles.parcel_capacity = Some(spawn_value_node(commands, parcel_capacity_row, font_size));
    let impact_row = spawn_labeled_row(commands, panel, "about-land-parcel-impact", font_size);
    handles.parcel_impact = Some(spawn_value_node(commands, impact_row, font_size));
    // Each class's count, then its Show and Return… — the reference's rows.
    let classes = [
        (
            ObjectClass::Owner,
            "about-land-owner-objects",
            &mut handles.owner_objects,
            &mut handles.show_owner,
            &mut handles.return_owner,
        ),
        (
            ObjectClass::Group,
            "about-land-group-objects",
            &mut handles.group_objects,
            &mut handles.show_group,
            &mut handles.return_group,
        ),
        (
            ObjectClass::Other,
            "about-land-other-objects",
            &mut handles.other_objects,
            &mut handles.show_other,
            &mut handles.return_other,
        ),
    ];
    for (class, label_key, count, show, give_back) in classes {
        let class_row = spawn_labeled_row(commands, panel, label_key, font_size);
        *count = Some(spawn_value_node(commands, class_row, font_size));
        *show = Some(spawn_object_button(
            commands,
            class_row,
            "about-land-show",
            &format!("show-{}", class.token()),
            AboutLandAction::ShowObjects(class),
            font_size,
        ));
        *give_back = Some(spawn_object_button(
            commands,
            class_row,
            "about-land-return",
            &format!("return-{}", class.token()),
            AboutLandAction::ReturnObjects(class),
            font_size,
        ));
    }
    let selected_row = spawn_labeled_row(commands, panel, "about-land-selected-objects", font_size);
    handles.selected_objects = Some(spawn_value_node(commands, selected_row, font_size));
    let autoreturn_row = spawn_labeled_row(commands, panel, "about-land-autoreturn", font_size);
    // Gated by the return rights (`update_object_actions`), not by ownership:
    // a group officer with a return power sets it too.
    handles.autoreturn = Some(spawn_text_input(
        commands,
        autoreturn_row,
        &TextInputSpec {
            font_size,
            width_glyphs: 6.0,
            tab_index: 3,
            max_characters: Some(6),
            ..TextInputSpec::new(
                "about-land-autoreturn-field",
                TextInputKind::NonNegativeInteger,
            )
        },
    ));

    let header = spawn_row(commands, panel);
    spawn_key_label(
        commands,
        header,
        "about-land-object-owners",
        DIM_LABEL_COLOR,
        font_size,
    );
    spawn_action_button(
        commands,
        header,
        "about-land-refresh",
        AboutLandAction::RefreshOwners,
        3,
        false,
        font_size,
    );
    handles.return_listed = Some(spawn_object_button(
        commands,
        header,
        "about-land-return-listed",
        "return-listed",
        AboutLandAction::ReturnListedOwner,
        font_size,
    ));
    handles.owners_status = Some(spawn_disabled_value(commands, header, font_size));
    let table = spawn_bounded_table(commands, panel, &OWNERS_TABLE, font_size);
    handles.owners_viewport = Some(table.viewport);
    handles.owners_table = Some(table.root);
    handles
}

/// Build the Options tab.
fn build_options_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> OptionsHandles {
    let mut handles = OptionsHandles::default();
    spawn_section_label(commands, panel, "about-land-options-allow", font_size);
    spawn_check(
        commands,
        panel,
        "about-land-opt-terraform",
        CheckKind::Flag(ParcelFlags::ALLOW_TERRAFORM),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-fly",
        CheckKind::Flag(ParcelFlags::ALLOW_FLY),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-build",
        CheckKind::Flag(ParcelFlags::CREATE_OBJECTS),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-build-group",
        CheckKind::Flag(ParcelFlags::CREATE_GROUP_OBJECTS),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-entry",
        CheckKind::Flag(ParcelFlags::ALLOW_ALL_OBJECT_ENTRY),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-entry-group",
        CheckKind::Flag(ParcelFlags::ALLOW_GROUP_OBJECT_ENTRY),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-scripts",
        CheckKind::Flag(ParcelFlags::ALLOW_OTHER_SCRIPTS),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-scripts-group",
        CheckKind::Flag(ParcelFlags::ALLOW_GROUP_SCRIPTS),
        font_size,
    );
    spawn_section_label(commands, panel, "about-land-options-land", font_size);
    spawn_check(
        commands,
        panel,
        "about-land-opt-safe",
        CheckKind::FlagInverted(ParcelFlags::ALLOW_DAMAGE),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-no-push",
        CheckKind::Flag(ParcelFlags::RESTRICT_PUSHOBJECT),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-search",
        CheckKind::Flag(ParcelFlags::SHOW_DIRECTORY),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-opt-mature",
        CheckKind::Flag(ParcelFlags::MATURE_PUBLISH),
        font_size,
    );
    let category_row = spawn_labeled_row(commands, panel, "about-land-category", font_size);
    handles.category_combo = Some(spawn_options_combo(
        commands,
        category_row,
        "about-land-category-combo",
        CATEGORY_KEYS,
        5,
        font_size,
    ));
    let snapshot_row = spawn_labeled_row(commands, panel, "about-land-snapshot", font_size);
    handles.snapshot_value = Some(spawn_texture_button(
        commands,
        snapshot_row,
        AboutLandAction::PickSnapshot,
        6,
        font_size,
    ));
    let landing_row = spawn_labeled_row(commands, panel, "about-land-landing-point", font_size);
    handles.landing_point = Some(spawn_value_node(commands, landing_row, font_size));
    let landing_buttons = spawn_row(commands, panel);
    spawn_action_button(
        commands,
        landing_buttons,
        "about-land-landing-set",
        AboutLandAction::SetLandingPoint,
        7,
        true,
        font_size,
    );
    spawn_action_button(
        commands,
        landing_buttons,
        "about-land-landing-clear",
        AboutLandAction::ClearLandingPoint,
        8,
        true,
        font_size,
    );
    handles.teleport = Some(spawn_object_button(
        commands,
        landing_buttons,
        "about-land-landing-teleport",
        "landing-teleport",
        AboutLandAction::TeleportToLanding,
        font_size,
    ));
    let routing_row = spawn_labeled_row(commands, panel, "about-land-teleport-routing", font_size);
    handles.landing_combo = Some(spawn_options_combo(
        commands,
        routing_row,
        "about-land-routing-combo",
        ROUTING_KEYS,
        9,
        font_size,
    ));
    spawn_apply_button(commands, panel, 10, font_size);
    handles
}

/// Build the Media tab.
fn build_media_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> MediaHandles {
    let mut handles = MediaHandles::default();
    let url_row = spawn_labeled_row(commands, panel, "about-land-media-url", font_size);
    handles.url_field = Some(spawn_edit_field(
        commands,
        url_row,
        EditFieldShape {
            element: "about-land-media-url-field",
            kind: TextInputKind::Line,
            width_glyphs: 28.0,
            tab_index: 2,
            max_characters: 255,
        },
        font_size,
    ));
    let texture_row = spawn_labeled_row(commands, panel, "about-land-media-texture", font_size);
    handles.texture_value = Some(spawn_texture_button(
        commands,
        texture_row,
        AboutLandAction::PickMediaTexture,
        3,
        font_size,
    ));
    spawn_check(
        commands,
        panel,
        "about-land-media-autoscale",
        CheckKind::MediaAutoScale,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-media-loop",
        CheckKind::MediaLoop,
        font_size,
    );
    let type_row = spawn_labeled_row(commands, panel, "about-land-media-type", font_size);
    handles.media_type = Some(spawn_disabled_value(commands, type_row, font_size));
    let size_row = spawn_labeled_row(commands, panel, "about-land-media-size", font_size);
    handles.media_size = Some(spawn_disabled_value(commands, size_row, font_size));
    spawn_apply_button(commands, panel, 4, font_size);
    handles
}

/// Build the Sound tab.
fn build_sound_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> SoundHandles {
    let mut handles = SoundHandles::default();
    let music_row = spawn_labeled_row(commands, panel, "about-land-music-url", font_size);
    handles.music_field = Some(spawn_edit_field(
        commands,
        music_row,
        EditFieldShape {
            element: "about-land-music-url-field",
            kind: TextInputKind::Line,
            width_glyphs: 28.0,
            tab_index: 2,
            max_characters: 255,
        },
        font_size,
    ));
    spawn_check(
        commands,
        panel,
        "about-land-sound-local",
        CheckKind::Flag(ParcelFlags::SOUND_LOCAL),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-voice-enable",
        CheckKind::Flag(ParcelFlags::ALLOW_VOICE),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-voice-local",
        CheckKind::FlagInverted(ParcelFlags::USE_ESTATE_VOICE_CHAN),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-av-sounds",
        CheckKind::AnyAvSounds,
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-av-sounds-group",
        CheckKind::GroupAvSounds,
        font_size,
    );
    spawn_apply_button(commands, panel, 3, font_size);
    handles
}

/// Build the Access tab.
fn build_access_tab(commands: &mut Commands, panel: Entity, font_size: f32) -> AccessHandles {
    let mut handles = AccessHandles::default();
    spawn_check(
        commands,
        panel,
        "about-land-access-public",
        CheckKind::FlagInverted(ParcelFlags::USE_ACCESS_LIST),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-access-payment",
        CheckKind::Flag(ParcelFlags::DENY_ANONYMOUS),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-access-age",
        CheckKind::Flag(ParcelFlags::DENY_AGEUNVERIFIED),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-access-group",
        CheckKind::Flag(ParcelFlags::USE_ACCESS_GROUP),
        font_size,
    );
    spawn_check(
        commands,
        panel,
        "about-land-access-passes",
        CheckKind::Flag(ParcelFlags::USE_PASS_LIST),
        font_size,
    );
    let pass_to_row = spawn_labeled_row(commands, panel, "about-land-pass-to", font_size);
    let pass_labels: Vec<String> = PASS_TO_KEYS.iter().map(|key| (*key).to_owned()).collect();
    // Not edit-gated like the other combos: it opens only while passes are
    // sold on a list-limited parcel (`update_object_actions`).
    let pass_combo = spawn_combo(
        commands,
        pass_to_row,
        &ComboSpec {
            element: "about-land-pass-to-combo",
            labels: &pass_labels,
            active: 0,
            tab_index: 2,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(pass_combo).insert(InteractionDisabled);
    handles.pass_combo = Some(pass_combo);
    let price_row = spawn_labeled_row(commands, panel, "about-land-pass-price", font_size);
    handles.pass_price_field = Some(spawn_edit_spinner(
        commands,
        price_row,
        EditFieldShape {
            element: "about-land-pass-price-field",
            kind: TextInputKind::NonNegativeInteger,
            width_glyphs: 8.0,
            tab_index: 2,
            max_characters: 8,
        },
        PASS_PRICE_STEP,
        font_size,
    ));
    let hours_row = spawn_labeled_row(commands, panel, "about-land-pass-hours", font_size);
    handles.pass_hours_field = Some(spawn_edit_spinner(
        commands,
        hours_row,
        EditFieldShape {
            element: "about-land-pass-hours-field",
            kind: TextInputKind::Float,
            width_glyphs: 8.0,
            tab_index: 3,
            max_characters: 8,
        },
        PASS_HOURS_STEP,
        font_size,
    ));

    let allow_header = spawn_row(commands, panel);
    spawn_key_label(
        commands,
        allow_header,
        "about-land-allowed",
        DIM_LABEL_COLOR,
        font_size,
    );
    spawn_action_button(
        commands,
        allow_header,
        "about-land-add",
        AboutLandAction::AddAllowed,
        4,
        true,
        font_size,
    );
    let allow = spawn_bounded_table(commands, panel, &ALLOW_TABLE, font_size);
    handles.allow_viewport = Some(allow.viewport);
    handles.allow_table = Some(allow.root);

    let ban_header = spawn_row(commands, panel);
    spawn_key_label(
        commands,
        ban_header,
        "about-land-banned",
        DIM_LABEL_COLOR,
        font_size,
    );
    spawn_action_button(
        commands,
        ban_header,
        "about-land-add",
        AboutLandAction::AddBanned,
        5,
        true,
        font_size,
    );
    let ban = spawn_bounded_table(commands, panel, &BAN_TABLE, font_size);
    handles.ban_viewport = Some(ban.viewport);
    handles.ban_table = Some(ban.root);
    handles
}

/// Build the Experiences tab (a note — no per-parcel experience protocol).
fn build_experiences_tab(commands: &mut Commands, panel: Entity, font_size: f32) {
    spawn_note(
        commands,
        panel,
        "about-land-experiences-unavailable",
        font_size,
    );
}

/// Build the Environment tab: the parcel record's two read-only facts, then
/// the shared land-environment panel that publishes to this parcel.
fn build_environment_tab(
    commands: &mut Commands,
    panel: Entity,
    font_size: f32,
) -> EnvironmentHandles {
    let mut handles = EnvironmentHandles::default();
    let override_row = spawn_labeled_row(commands, panel, "about-land-env-override", font_size);
    handles.override_allowed = Some(spawn_value_node(commands, override_row, font_size));
    let version_row = spawn_labeled_row(commands, panel, "about-land-env-version", font_size);
    handles.version = Some(spawn_value_node(commands, version_row, font_size));
    handles.panel = Some(spawn_land_environment_panel(
        commands,
        panel,
        LandPanelKind::Parcel,
        ENV_TAB_INDEX,
        font_size,
    ));
    handles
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

/// The [`FloaterKey`] of the window showing `parcel`: the circuit and the
/// region-local id, so the same local id on two circuits is two windows.
fn parcel_key(parcel: ScopedParcelId) -> FloaterKey {
    FloaterKey::subject(&format!("{}/{}", parcel.circuit(), parcel.id().0))
}

/// The provisional [`FloaterKey`] of a window opened on a **point** — a land-pie
/// click — before the simulator says which parcel that point is in.
///
/// Re-keyed to [`parcel_key`] on the binding reply (see
/// [`bind_point_window`]); two clicks in one parcel therefore start as two
/// windows and fold into one.
fn point_key(x: f32, y: f32) -> FloaterKey {
    FloaterKey::subject(&format!("point/{x:.1}/{y:.1}"))
}

/// The world an About Land window is opened against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent, the parcels
/// the bound one is found among, the current region's children they hang under,
/// and the parcel we are standing in.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandWorld<'w, 's> {
    /// Our own agent, which decides what is editable.
    identity: Res<'w, SlIdentity>,
    /// The parcels the request's bound one is looked up among.
    parcels: Query<'w, 's, &'static SlParcel>,
    /// The current region's children, which those parcels hang under.
    regions: Query<'w, 's, &'static Children, With<SlCurrentRegion>>,
    /// The parcel we are standing in, the default subject.
    agent_parcel: Res<'w, SlAgentParcel>,
}

/// What an About Land open records, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the request sequence a reply
/// is matched against, and the owner tallies it queues.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandOpenState<'w> {
    /// The per-window request sequence a `ParcelProperties` reply is matched to.
    sequence: ResMut<'w, LandSequence>,
    /// The owner tallies an open queues.
    tallies: ResMut<'w, OwnerTallyQueue>,
}

/// What one land open writes, borrowed as one struct so [`start_land_open`]
/// takes the request rather than its pieces.
struct LandOpenSinks<'a, 'w> {
    /// The per-window request sequence a reply is matched to.
    sequence: &'a mut LandSequence,
    /// The owner tallies the open queues.
    tallies: &'a mut OwnerTallyQueue,
    /// The wire the property / tally requests go out on.
    commands: &'a mut MessageWriter<'w, SlCommand>,
}

/// The facts an About Land event fold is judged against, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent, the parcel we
/// stand in, and the group roster a deeded parcel's name comes from.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandFacts<'w> {
    /// Our own agent, which decides what is editable.
    identity: Res<'w, SlIdentity>,
    /// The parcel we are standing in.
    agent_parcel: Res<'w, SlAgentParcel>,
    /// The group roster, for a deeded parcel's owner line.
    groups: Res<'w, GroupsModel>,
}

/// The controls an enable pass greys, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the write buttons, the
/// edit-gated nodes, and which of them already carry the disabled marker.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct EnableGates<'w, 's> {
    /// The buttons that write to the parcel.
    write_buttons: Query<'w, 's, Entity, With<WriteButton>>,
    /// The nodes an edit gate greys, and which gate each is on.
    gated: Query<'w, 's, (Entity, &'static EditGate)>,
    /// Which of them already carry the disabled marker.
    disabled: Query<'w, 's, (), With<InteractionDisabled>>,
}

/// What an About Land action reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent, where we are
/// standing, the fields a commit reads, and the owner tallies a report queues.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct LandActionFacts<'w, 's> {
    /// Our own agent, which decides what is permitted.
    identity: Res<'w, SlIdentity>,
    /// Where we are standing, for the parcel-relative actions.
    agent_position: Res<'w, AgentRegionPosition>,
    /// The window's edit fields, read on commit.
    fields: Query<'w, 's, &'static EditableText>,
    /// The owner tallies a report queues.
    tallies: ResMut<'w, OwnerTallyQueue>,
}

/// What an access-list edit needs to commit, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent (for the
/// parcel's scoped id), the shared request ids (for the parcel read-back) and
/// the command stream.
#[derive(bevy::ecs::system::SystemParam)]
struct AccessListWriter<'w> {
    /// Our own agent, whose circuit scopes the parcel id.
    identity: Res<'w, SlIdentity>,
    /// The shared About Land request ids.
    sequence: ResMut<'w, LandSequence>,
    /// The session command stream.
    commands: MessageWriter<'w, SlCommand>,
}

impl<'w> AccessListWriter<'w> {
    /// The sinks a list save writes to.
    fn sinks(&mut self) -> AccessListSinks<'_, 'w, '_> {
        AccessListSinks {
            sequence: &mut self.sequence,
            commands: &mut self.commands,
        }
    }
}

/// The three pickers an About Land action opens, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct LandPickers<'w> {
    /// The avatar picker (Set owner, add to a list).
    pickers: MessageWriter<'w, OpenAvatarPicker>,
    /// The group picker (Set group, deed).
    group_pickers: MessageWriter<'w, OpenGroupPicker>,
    /// The texture picker (the ground textures, the media texture).
    texture_pickers: MessageWriter<'w, OpenTexturePicker>,
}

/// What RLV's `@showloc` sees of the user's standing on `parcel`
/// (`RlvUIEnabler::canViewParcelProperties`): their own land, or a group's
/// they may return objects on, stays open to them. Unlike
/// [`ReturnRights`], an agent-owned parcel need not be leased and a god is
/// no exception.
fn rlv_parcel_access(
    parcel: &ParcelInfo,
    agent: Option<AgentKey>,
    groups: Option<&GroupsModel>,
) -> RlvParcelAccess {
    match parcel.owner {
        OwnerKey::Agent(owner) if Some(owner) == agent => RlvParcelAccess::Owned,
        OwnerKey::Agent(_) => RlvParcelAccess::Foreign,
        OwnerKey::Group(group) => match groups {
            Some(groups) if groups.is_member(group) => RlvParcelAccess::GroupOwned {
                can_return: groups.has_power(
                    group,
                    group_powers::LAND_RETURN_GROUP_OWNED
                        | group_powers::LAND_RETURN_GROUP_SET
                        | group_powers::LAND_RETURN_NON_GROUP,
                ),
            },
            _ => RlvParcelAccess::Foreign,
        },
    }
}

/// Close About Land under RLV's `@showloc`: every window the moment the
/// restriction arrives (`RlvUIEnabler::onToggleShowLoc`), and, while it holds,
/// a window on a parcel the user may not manage as soon as its parcel
/// resolves — the reference refuses that one at the open
/// (`filterFloaterShowLoc`), where this viewer does not know the parcel yet.
fn close_land_under_showloc(
    rules: Option<Res<RlvDisplayRules>>,
    identity: Res<SlIdentity>,
    groups: Option<Res<GroupsModel>>,
    windows: Query<(Entity, &AboutLandState)>,
    mut closes: MessageWriter<FloaterCommand>,
) {
    let Some(rules) = rules else {
        return;
    };
    if rules.can_show_location() {
        return;
    }
    let arrived = rules.is_changed();
    for (window, state) in &windows {
        let refused = match &state.parcel {
            Some(parcel) => !rules.can_view_parcel_properties(rlv_parcel_access(
                parcel,
                identity.agent_id,
                groups.as_deref(),
            )),
            None => false,
        };
        if arrived || refused {
            closes.write(FloaterCommand {
                floater: window,
                op: FloaterOp::CloseNow,
            });
        }
    }
}

/// Open a window on the requested parcel — this parcel's window if it is
/// already up — and request its tab data.
fn open_about_land(
    mut requests: MessageReader<OpenAboutLand>,
    mut windows: KeyedFloaters,
    mut lands: Query<(&mut AboutLandState, &mut AboutLandDirty)>,
    open_state: LandOpenState,
    world: LandWorld,
    mut spawner: Commands,
    mut commands: MessageWriter<SlCommand>,
) {
    let LandOpenState {
        mut sequence,
        mut tallies,
    } = open_state;
    let LandWorld {
        identity,
        parcels,
        regions,
        agent_parcel,
    } = world;
    for request in requests.read().copied().collect::<Vec<_>>() {
        // What the window will show, and what it is keyed by. A point open
        // knows neither yet — it opens under a provisional key and is re-keyed
        // when the reply says which parcel the click landed in.
        let bound = match request.subject {
            AboutLandSubject::CurrentParcel(local_id) => find_parcel(&parcels, &regions, local_id)
                .cloned()
                .or_else(|| {
                    agent_parcel
                        .current
                        .as_ref()
                        .filter(|parcel| parcel.local_id == local_id)
                        .cloned()
                }),
            AboutLandSubject::AtPoint { .. } => None,
        };
        let key = match request.subject {
            AboutLandSubject::CurrentParcel(local_id) => identity
                .circuit_id
                .map(|circuit| parcel_key(ScopedParcelId::new(circuit, local_id))),
            AboutLandSubject::AtPoint { x, y } => Some(point_key(x, y)),
        };
        let Some(key) = key else {
            // No circuit: nothing this window could ask about a parcel would
            // reach a simulator.
            continue;
        };
        let opened = windows.open(about_land_floater_spec(), key);
        let window = opened.root();
        if let KeyedFloaterOpen::Spawned(handle) = opened {
            let ui = AboutLandUi::new(
                handle.title_text,
                build_land_content(&mut spawner, handle.content, FONT_SIZE),
            );
            spawner
                .entity(handle.title_text)
                .insert(Translated::new("about-land-title"));
            // Seeded here rather than after the insert: the components only
            // reach the world when this frame's commands flush, so a window
            // spawned now is not queryable yet.
            let mut state = AboutLandState::default();
            let mut dirty = AboutLandDirty::default();
            start_land_open(
                window,
                &mut state,
                &mut dirty,
                request,
                bound,
                &identity,
                LandOpenSinks {
                    sequence: &mut sequence,
                    tallies: &mut tallies,
                    commands: &mut commands,
                },
            );
            spawner.entity(handle.root).insert((
                state,
                dirty,
                OwnersView::default(),
                AllowView::default(),
                BanView::default(),
                AboutLandBuilt::default(),
                ui,
            ));
            continue;
        }
        let Ok((mut state, mut dirty)) = lands.get_mut(window) else {
            continue;
        };
        start_land_open(
            window,
            &mut state,
            &mut dirty,
            request,
            bound,
            &identity,
            LandOpenSinks {
                sequence: &mut sequence,
                tallies: &mut tallies,
                commands: &mut commands,
            },
        );
    }
}

/// Bind (or re-bind) one window to an open request and fire its fetches.
///
/// A window already showing this parcel keeps everything it has — the only
/// thing an open changes is the **mode**: asking for the editable view of a
/// parcel whose read-only window is up (or the other way round) re-gates its
/// controls rather than leaving the resident in a window that will not let them
/// do what they asked for.
fn start_land_open(
    window: Entity,
    state: &mut AboutLandState,
    dirty: &mut AboutLandDirty,
    request: OpenAboutLand,
    bound: Option<ParcelInfo>,
    identity: &SlIdentity,
    sinks: LandOpenSinks<'_, '_>,
) {
    let LandOpenSinks {
        sequence,
        tallies,
        commands,
    } = sinks;
    let already = state.target.is_some() && state.target == bound.as_ref().map(|p| p.local_id);
    if already {
        // The same parcel's window, re-opened: keep its data and its pending
        // edits, and only re-gate for the requested mode.
        if state.read_only != request.read_only {
            state.read_only = request.read_only;
            if let Some(parcel) = state.parcel.clone() {
                state.rebind_rights(&parcel, identity);
            }
            dirty.controls = true;
            dirty.editable_values = true;
        }
        return;
    }
    state.reset(request.read_only);
    match request.subject {
        AboutLandSubject::CurrentParcel(local_id) => {
            if let Some(parcel) = bound {
                // The agent's copy fills the window at once, but it is as old
                // as its last push, and a grid pushes no record for a rez or a
                // return: the Objects tab's counts would be the ones at login.
                // So the parcel is asked for again, as the reference asks on
                // every open (`LLViewerParcelMgr::selectParcelAt`), and the
                // answer merges in like any later record for it.
                let refresh_at = parcel.point_inside();
                state.bind(parcel, identity);
                if let Some(scoped) = state.scoped(identity) {
                    request_tab_data(state, window, scoped, tallies, commands);
                }
                if let Some((x, y)) = refresh_at {
                    commands.write(SlCommand(Command::RequestParcelProperties {
                        west: x,
                        south: y,
                        east: x,
                        north: y,
                        sequence_id: sequence.next(),
                        snap_selection: false,
                    }));
                }
            } else {
                // No local copy — ask the sim for it by id and bind on the reply.
                state.target = Some(local_id);
                if let Some(scoped) = state.scoped(identity) {
                    let sequence_id = sequence.next();
                    state.pending_sequence = Some(sequence_id);
                    commands.write(SlCommand(Command::RequestParcelPropertiesById {
                        local_id: scoped,
                        sequence_id,
                    }));
                }
            }
        }
        AboutLandSubject::AtPoint { x, y } => {
            // Ask the sim which parcel contains the clicked point; bind on the
            // reply (matched by the echoed sequence id).
            let sequence_id = sequence.next();
            state.pending_sequence = Some(sequence_id);
            commands.write(SlCommand(Command::RequestParcelProperties {
                west: x,
                south: y,
                east: x,
                north: y,
                sequence_id,
                // Snap: About Land is about a whole parcel, never a drawn
                // rectangle — the reference's `selectParcelAt` sends the same.
                snap_selection: true,
            }));
        }
    }
    // The estate covenant is region-scoped (needs no parcel), so request it now.
    commands.write(SlCommand(Command::RequestEstateCovenant));
    dirty.mark_all();
}

/// Request a bound parcel's per-parcel tab data (owners, dwell, access lists).
///
/// Empties the access lists first: their replies are accumulated by
/// [`merge_access_reply`], so each fresh request has to start from nothing or
/// entries the grid has since dropped would survive.
fn request_tab_data(
    state: &mut AboutLandState,
    window: Entity,
    scoped: ScopedParcelId,
    tallies: &mut OwnerTallyQueue,
    commands: &mut MessageWriter<SlCommand>,
) {
    state.clear_access_lists();
    // The object-owner tally is asked for through the queue: its reply names no
    // parcel, so only one window per region may have one outstanding
    // (`OwnerTallyQueue`).
    tallies.ask(window, scoped);
    state.tally = TallyStatus::Waiting;
    commands.write(SlCommand(Command::RequestParcelDwell { local_id: scoped }));
    commands.write(SlCommand(Command::RequestParcelAccessList {
        local_id: scoped,
        scope: ParcelAccessScope::Access,
    }));
    commands.write(SlCommand(Command::RequestParcelAccessList {
        local_id: scoped,
        scope: ParcelAccessScope::Ban,
    }));
}

/// The parcel matching `local_id` among the current region's parcel children.
fn find_parcel<'a>(
    parcels: &'a Query<&SlParcel>,
    regions: &Query<&Children, With<SlCurrentRegion>>,
    local_id: RegionLocalParcelId,
) -> Option<&'a ParcelInfo> {
    for children in regions {
        for child in children {
            if let Ok(parcel) = parcels.get(*child)
                && parcel.0.local_id == local_id
            {
                return Some(&parcel.0);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Ingest.
// ---------------------------------------------------------------------------

/// Fold parcel / covenant / dwell / owner / access / media replies into every
/// window's model.
///
/// A frame's events are collected once and replayed per window: a
/// [`MessageReader`] is consumed by the first pass over it, so with two windows
/// open the second would see nothing.
fn ingest_about_land_events(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(Entity, &mut AboutLandState, &mut AboutLandDirty)>,
    mut floaters: Query<&mut Floater>,
    mut tallies: ResMut<OwnerTallyQueue>,
    facts: LandFacts,
    mut closes: MessageWriter<FloaterCommand>,
    mut commands: MessageWriter<SlCommand>,
) {
    let LandFacts {
        identity,
        agent_parcel,
        groups,
    } = facts;
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    // Which parcels already have a window, so a point open that lands on one of
    // them folds into it instead of becoming a second window on one parcel.
    let bound: Vec<(Entity, RegionLocalParcelId)> = windows
        .iter()
        .filter_map(|(window, state, _dirty)| Some((window, state.target?)))
        .collect();
    for (window, mut state, mut dirty) in &mut windows {
        // Process while a subject is bound, or a point-open is awaiting its reply.
        if state.target.is_none() && state.pending_sequence.is_none() {
            continue;
        }
        for event in &frame {
            match &event.0 {
                SlSessionEvent::ParcelProperties(parcel)
                    if state.pending_sequence == Some(parcel.sequence_id) =>
                {
                    // The awaited point / id resolve: bind this parcel as the
                    // subject and fetch the rest of its tab data.
                    state.bind((**parcel).clone(), &identity);
                    let folded = bind_point_window(
                        window,
                        parcel.local_id,
                        &bound,
                        &identity,
                        &mut floaters,
                        &mut closes,
                    );
                    if folded {
                        // This click's parcel already has a window; that one
                        // keeps the subject and this one is closing.
                        tallies.forget(window);
                        break;
                    }
                    if let Some(scoped) = state.scoped(&identity) {
                        request_tab_data(&mut state, window, scoped, &mut tallies, &mut commands);
                    }
                    dirty.mark_all();
                }
                SlSessionEvent::ParcelProperties(parcel)
                    if Some(parcel.local_id) == state.target =>
                {
                    state.parcel = Some((**parcel).clone());
                    // Seeds on the first record for this subject, merges on every
                    // one after it. Without the merge the draft stayed as it was at
                    // open and **Apply** re-asserted all eighteen fields, reverting
                    // whatever another resident changed in between
                    // ([[viewer-floaters-never-reread-after-a-push]]).
                    state.seed_draft();
                    if state.merge_parcel(parcel) {
                        dirty.seed_fields = FieldSeed::Unedited;
                    }
                    dirty.general_values = true;
                    dirty.objects_values = true;
                    dirty.editable_values = true;
                    dirty.environment_values = true;
                }
                SlSessionEvent::ParcelDwell {
                    local_id, dwell, ..
                } if Some(local_id.id()) == state.target => {
                    state.dwell = Some(*dwell);
                    dirty.general_values = true;
                }
                // The tally names no parcel, so it belongs to the window whose
                // request is outstanding on the circuit it came in on
                // (`OwnerTallyQueue`). Folded in, not swapped: a packet may be
                // one slice of the tally, and the list was emptied when the
                // request went out (`drive_owner_tallies`).
                SlSessionEvent::ParcelObjectOwners {
                    circuit,
                    part,
                    owners,
                } if tallies.owns_reply(window, *circuit) => {
                    merge_owner_reply(&mut state.owners, owners);
                    state.tally = TallyStatus::Answered;
                    request_names_for_owners(owners, &groups, &mut commands);
                    state.owners_revision = state.owners_revision.wrapping_add(1);
                    dirty.objects_values = true;
                    if *part == ParcelObjectOwnersPart::Complete {
                        tallies.finish(*circuit);
                    }
                }
                SlSessionEvent::ParcelAccessList {
                    local_id,
                    scope,
                    entries,
                } if Some(local_id.id()) == state.target => {
                    // One request is answered by **one or more** packets, each
                    // carrying a slice of the list — so a packet is folded in, not
                    // swapped for the list. The accumulator was emptied when the
                    // list was requested (`request_tab_data`).
                    let changed = {
                        // Deref the `Mut` once: borrowing two fields through it
                        // separately would be two whole-component borrows.
                        let land = &mut *state;
                        let (list, revision) = match scope {
                            ParcelAccessScope::Access => {
                                (&mut land.access_allow, &mut land.allow_revision)
                            }
                            ParcelAccessScope::Ban => {
                                (&mut land.access_ban, &mut land.ban_revision)
                            }
                        };
                        if merge_access_reply(list, entries) {
                            *revision = revision.wrapping_add(1);
                            true
                        } else {
                            false
                        }
                    };
                    if changed {
                        request_names_for_access(&state, &mut commands);
                    }
                }
                // A media push names no parcel either, but it is always about
                // the parcel the agent is standing in — so only that parcel's
                // window takes it, rather than every window showing the
                // neighbours' media.
                SlSessionEvent::ParcelMediaUpdate(media)
                    if agent_parcel
                        .current
                        .as_ref()
                        .is_some_and(|parcel| Some(parcel.local_id) == state.target) =>
                {
                    state.media = Some(media.clone());
                    dirty.editable_values = true;
                }
                // The covenant is estate-scoped, so every window in the estate
                // shows the same one.
                SlSessionEvent::EstateCovenant(covenant) => {
                    if let Some(id) = covenant.covenant_id {
                        state.covenant_pending = Some(id);
                        commands.write(SlCommand(Command::FetchAsset {
                            asset_id: AssetKey::from(id),
                            asset_type: AssetType::Notecard,
                            byte_range: None,
                        }));
                    } else {
                        state.covenant_text = None;
                        state.covenant_pending = None;
                    }
                    if let Some(agent) = estate_owner_agent(covenant) {
                        request_name(agent, &mut commands);
                    }
                    state.covenant = Some(covenant.clone());
                    dirty.covenant_values = true;
                }
                SlSessionEvent::AssetReceived(asset)
                    if state.covenant_pending == Some(asset.id) =>
                {
                    state.covenant_pending = None;
                    state.covenant_text = Some(decode_covenant(asset));
                    dirty.covenant_values = true;
                }
                _other => {}
            }
        }
    }
}

/// Fold one reply's owner rows into a window's tally.
///
/// A tally answered by packet can arrive in several, so rows are added rather
/// than the list replaced; an owner already listed takes the newer row in place
/// — the reference's name-list keys rows by owner — so a packet delivered twice
/// cannot count one owner's objects twice.
fn merge_owner_reply(tally: &mut Vec<ParcelObjectOwner>, rows: &[ParcelObjectOwner]) {
    for row in rows {
        match tally.iter_mut().find(|held| held.owner == row.owner) {
            Some(held) => *held = *row,
            None => tally.push(*row),
        }
    }
}

/// Settle a point-opened window onto the parcel its click landed in: fold it
/// into that parcel's existing window if there is one, and otherwise re-key it
/// from its provisional [`point_key`] to the parcel's own.
///
/// Returns whether this window folded (and is therefore closing).
fn bind_point_window(
    window: Entity,
    local_id: RegionLocalParcelId,
    bound: &[(Entity, RegionLocalParcelId)],
    identity: &SlIdentity,
    floaters: &mut Query<&mut Floater>,
    closes: &mut MessageWriter<FloaterCommand>,
) -> bool {
    let Some(circuit) = identity.circuit_id else {
        return false;
    };
    let key = parcel_key(ScopedParcelId::new(circuit, local_id));
    let Ok(mut floater) = floaters.get_mut(window) else {
        return false;
    };
    if floater.key() == Some(&key) {
        // Opened on a known parcel: it was keyed by it from the start.
        return false;
    }
    if let Some((existing, _parcel)) = bound
        .iter()
        .find(|(other, parcel)| *other != window && *parcel == local_id)
    {
        // Two clicks in one parcel: the first window keeps it.
        closes.write(FloaterCommand {
            floater: *existing,
            op: FloaterOp::BringToFront,
        });
        closes.write(FloaterCommand {
            floater: window,
            op: FloaterOp::Close,
        });
        return true;
    }
    floater.rekey(key);
    false
}

/// Send the waiting object-owner tally requests, one outstanding per circuit.
///
/// The reply names no parcel (`OwnerTallyQueue`), so a second request in flight
/// on one circuit would make it ambiguous; a turn nobody ended releases at
/// [`OWNER_TALLY_TIMEOUT_SECONDS`], and a window that heard nothing by then says
/// so ([`TallyStatus::Unanswered`]).
fn drive_owner_tallies(
    mut tallies: ResMut<OwnerTallyQueue>,
    mut windows: Query<&mut AboutLandState>,
    time: Res<Time>,
    mut commands: MessageWriter<SlCommand>,
) {
    let now = time.elapsed_secs_f64();
    tallies.asking.retain(|_circuit, asking| {
        let Ok(mut state) = windows.get_mut(asking.window) else {
            return false;
        };
        if now < asking.deadline {
            return true;
        }
        if state.tally == TallyStatus::Searching {
            state.tally = TallyStatus::Unanswered;
        }
        false
    });
    let queued = core::mem::take(&mut tallies.waiting);
    for (window, parcel) in queued {
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if tallies.asking.contains_key(&parcel.circuit()) {
            // This region is still answering somebody; wait for that turn.
            tallies.waiting.push_back((window, parcel));
            continue;
        }
        commands.write(SlCommand(Command::RequestParcelObjectOwners {
            local_id: parcel,
        }));
        let _previous = tallies.asking.insert(
            parcel.circuit(),
            AskingTally {
                window,
                deadline: now + OWNER_TALLY_TIMEOUT_SECONDS,
            },
        );
        // A fresh tally starts from nothing: its replies are folded in.
        state.owners.clear();
        state.owners_revision = state.owners_revision.wrapping_add(1);
        state.tally = TallyStatus::Searching;
    }
}

/// Say where each window's object-owner tally stands, beside its Refresh
/// button — rewritten only when what it says changes.
fn update_owner_tally_status(
    mut windows: Query<(&mut AboutLandState, &AboutLandUi)>,
    mut commands: Commands,
) {
    for (mut state, ui) in &mut windows {
        let shown = (state.tally, !state.owners.is_empty());
        if state.shown_tally == Some(shown) {
            continue;
        }
        let Some(node) = ui.object_handles.owners_status else {
            continue;
        };
        state.shown_tally = Some(shown);
        match state.tally.message_key(shown.1) {
            Some(key) => {
                commands.entity(node).insert(Translated::new(key));
            }
            None => {
                commands
                    .entity(node)
                    .remove::<Translated>()
                    .insert(Text::new(String::new()));
            }
        }
    }
}

/// Re-run the name-dependent value updates when the avatar / group name caches
/// change, so an owner / resident shown as a UUID resolves to a name once its
/// reply lands (the tables re-sync themselves on the same signal).
fn refresh_on_names(
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    mut built: Local<NameRevisions>,
    mut windows: Query<&mut AboutLandDirty>,
) {
    if !built.advance(NameRevisions::read(&avatars, &groups)) {
        return;
    }
    for mut dirty in &mut windows {
        dirty.general_values = true;
    }
}

/// The estate owner as an [`AgentKey`], or `None` when nil.
fn estate_owner_agent(covenant: &EstateCovenant) -> Option<AgentKey> {
    (!covenant.estate_owner_id.is_nil()).then(|| AgentKey::from(covenant.estate_owner_id))
}

/// Decode the covenant notecard asset (empty on error).
fn decode_covenant(asset: &Asset) -> String {
    match sl_notecard::Notecard::decode(&asset.data) {
        Ok(notecard) => notecard.text,
        Err(error) => {
            warn!("failed to decode covenant notecard {}: {error}", asset.id);
            String::new()
        }
    }
}

/// Request display names for every agent owner in the object-owner tally.
fn request_names_for_owners(
    owners: &[ParcelObjectOwner],
    groups: &GroupsModel,
    commands: &mut MessageWriter<SlCommand>,
) {
    let agents: Vec<AgentKey> = owners
        .iter()
        .filter_map(|owner| match owner.owner {
            OwnerKey::Agent(agent) => Some(agent),
            OwnerKey::Group(_group) => None,
        })
        .collect();
    if !agents.is_empty() {
        commands.write(SlCommand(Command::RequestAvatarNames(agents)));
    }
    // A group-owned row would otherwise show its bare id for good: nothing else
    // asks for the name of a group the resident is not in.
    for owner in owners {
        if let OwnerKey::Group(group) = owner.owner {
            groups.request_name(group, commands);
        }
    }
}

/// Request display names for every agent in the allow / ban lists.
fn request_names_for_access(state: &AboutLandState, commands: &mut MessageWriter<SlCommand>) {
    let agents: Vec<AgentKey> = state
        .access_allow
        .iter()
        .chain(state.access_ban.iter())
        .map(|entry| AgentKey::from(entry.id))
        .collect();
    if !agents.is_empty() {
        commands.write(SlCommand(Command::RequestAvatarNames(agents)));
    }
}

/// Request a single agent's display name.
fn request_name(agent: AgentKey, commands: &mut MessageWriter<SlCommand>) {
    commands.write(SlCommand(Command::RequestAvatarNames(vec![agent])));
}

// ---------------------------------------------------------------------------
// In-place value updates.
// ---------------------------------------------------------------------------

/// Seed the edit fields' text from the draft.
///
/// [`FieldSeed::All`] on a fresh subject, [`FieldSeed::Unedited`] after a record
/// arrived and moved the draft under the resident. In the second mode a field is
/// only rewritten if its text still equals what was last seeded into it, so
/// typing that has not been applied yet is never overwritten by somebody else's
/// save landing mid-sentence.
/// Seed one window's edit fields' text from its draft.
///
/// [`FieldSeed::All`] on a fresh subject, [`FieldSeed::Unedited`] after a record
/// arrived and moved the draft under the resident. In the second mode a field is
/// only rewritten if its text still equals what was last seeded into it, so
/// typing that has not been applied yet is never overwritten by somebody else's
/// save landing mid-sentence.
fn seed_edit_fields(
    mut windows: Query<(&mut AboutLandDirty, &AboutLandUi, &mut AboutLandState)>,
    mut fields: Query<&mut EditableText>,
) {
    for (mut dirty, ui, mut state) in &mut windows {
        let mode = dirty.seed_fields;
        if mode == FieldSeed::None {
            continue;
        }
        dirty.seed_fields = FieldSeed::None;
        let wanted = FieldText::from_draft(&state.draft);
        // What the previous pass wrote. In `Unedited` mode a field that no longer
        // reads as it was written has been typed in, and is left alone; in `All`
        // mode the subject itself changed, so the old text means nothing.
        let shown = mode.previous(state.shown_fields.as_ref()).cloned();
        // What each field is left having been *given*: the value this pass wrote,
        // or the one the previous pass wrote where it declined to write at all.
        let mut left = wanted.clone();
        // Each row carries its own slot in `left`, so there is no index to keep in
        // step with the field order.
        let rows: [(Option<Entity>, &str, Option<&str>, &mut String); 6] = [
            (
                ui.general_handles.name_field,
                &wanted.name,
                shown.as_ref().map(|shown| shown.name.as_str()),
                &mut left.name,
            ),
            (
                ui.general_handles.desc_field,
                &wanted.description,
                shown.as_ref().map(|shown| shown.description.as_str()),
                &mut left.description,
            ),
            (
                ui.media_handles.url_field,
                &wanted.media_url,
                shown.as_ref().map(|shown| shown.media_url.as_str()),
                &mut left.media_url,
            ),
            (
                ui.sound_handles.music_field,
                &wanted.music_url,
                shown.as_ref().map(|shown| shown.music_url.as_str()),
                &mut left.music_url,
            ),
            (
                ui.access_handles.pass_price_field,
                &wanted.pass_price,
                shown.as_ref().map(|shown| shown.pass_price.as_str()),
                &mut left.pass_price,
            ),
            (
                ui.access_handles.pass_hours_field,
                &wanted.pass_hours,
                shown.as_ref().map(|shown| shown.pass_hours.as_str()),
                &mut left.pass_hours,
            ),
        ];
        for (field, want, previous, slot) in rows {
            seed_one_field(&mut fields, field, want, previous, slot);
        }
        state.shown_fields = Some(left);
    }
}

/// Grey each window's write buttons and every editable control to follow the
/// agent's rights **in that window**.
///
/// The controls are found by walking up from each one to the window it lives in
/// ([`host_floater`]), rather than by sweeping every control in the viewer: two
/// About Land windows can disagree about `can_edit` — one on a parcel this
/// resident owns, one on a neighbour's — and a sweep would give both the last
/// window's answer.
///
/// # Greyed, not gone
///
/// A write button used to **hide** on a parcel this resident cannot edit. That
/// reads as a viewer missing the feature rather than as a permission the person
/// lacks — someone looking for the group **Set…** cannot tell "not yours" from
/// "not built". The reference greys them instead
/// (`LLPanelLandGeneral::refresh` walks its buttons with `setEnabled`), and so
/// does this.
fn update_control_enable(
    mut windows: Query<(Entity, &mut AboutLandDirty, &AboutLandState)>,
    gates: EnableGates,
    host: FloaterHost,
    mut commands: Commands,
) {
    let EnableGates {
        write_buttons,
        gated,
        disabled,
    } = gates;
    // The windows repainting this frame, and what each one allows.
    let mut repainting: Vec<(Entity, bool)> = Vec::new();
    for (window, mut dirty, state) in &mut windows {
        if !dirty.controls {
            continue;
        }
        dirty.controls = false;
        repainting.push((window, state.can_edit));
    }
    if repainting.is_empty() {
        return;
    }
    let can_edit = |entity: Entity| {
        let hosting = host.of(entity)?;
        repainting
            .iter()
            .find_map(|(window, can_edit)| (*window == hosting).then_some(*can_edit))
    };
    for entity in &write_buttons {
        let Some(can_edit) = can_edit(entity) else {
            continue;
        };
        let is_disabled = disabled.contains(entity);
        if can_edit && is_disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !can_edit && !is_disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
        // The marker above is the whole of it now: `.sk-button:disabled
        // .sk-text` greys the caption. (`InteractionDisabled` is advisory — it
        // stops this window's own observer and paints nothing — which is why
        // the colours used to be written beside it.)
    }
    for (entity, gate) in &gated {
        let Some(can_edit) = can_edit(entity) else {
            continue;
        };
        let enabled = match gate {
            EditGate::Owner => can_edit,
            EditGate::Never => false,
        };
        let is_disabled = disabled.contains(entity);
        if enabled && is_disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !is_disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
}

/// Refresh each window's General tab read-only values in place.
fn update_general_tab(
    mut windows: Query<(&mut AboutLandDirty, &AboutLandUi, &AboutLandState)>,
    regions: Query<&SlRegionIdentity, With<SlCurrentRegion>>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut links: Query<&mut NameLink>,
    mut commands: Commands,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.general_values {
            continue;
        }
        dirty.general_values = false;
        let texts = &mut texts;
        let handles = &ui.general_handles;
        let region = regions.iter().next().map(|region| &region.0);
        let Some(parcel) = &state.parcel else {
            continue;
        };
        // The title carries the parcel's name (a plain string, not a Fluent
        // key): two windows on two parcels are otherwise identical strips.
        if !parcel.name.is_empty()
            && let Ok((mut title, _color)) = texts.get_mut(ui.title_text)
        {
            parcel.name.clone_into(&mut title.0);
            commands.entity(ui.title_text).remove::<Translated>();
        }
        set_value_node(texts, handles.parcel_id, &parcel.local_id.0.to_string());
        set_value_node(
            texts,
            handles.land_type,
            &product_text(region.map(|r| r.product), &translator),
        );
        set_value_node(
            texts,
            handles.rating,
            &maturity_text(region.map(|r| r.maturity), &translator),
        );
        // The parcel owner is always present in the reply (an agent or a deeded
        // group); the widget annotates a group owner with "(group owned)".
        set_name_link(
            &mut links,
            handles.owner,
            NameTarget::from_option(true, Some(parcel.owner)),
        );
        set_name_link(
            &mut links,
            handles.group,
            NameTarget::from_option(true, parcel.group),
        );
        set_value_node(texts, handles.area, &parcel.area.to_string());
        set_value_node(
            texts,
            handles.claimed,
            &format_unix_date(i64::from(parcel.claim_date)),
        );
        set_value_node(
            texts,
            handles.traffic,
            &state
                .dwell
                .map_or_else(|| translator.get("about-land-loading"), format_dwell),
        );
        set_value_node(texts, handles.for_sale, &sale_text(parcel, &translator));
    }
}

/// Refresh each window's Options / Media / Sound controls in place: checkbox
/// glyphs (with their enabled greying), combos, texture ids, media read-outs,
/// landing point.
///
/// The checkboxes are matched to their window by walking up from each one
/// ([`host_floater`]) — see [`update_control_enable`] for why a sweep is wrong.
fn update_editable_tab(
    mut windows: Query<(
        Entity,
        &mut AboutLandDirty,
        &AboutLandUi,
        &mut AboutLandState,
    )>,
    checks: Query<(Entity, &AboutLandCheck, Has<Checked>)>,
    host: FloaterHost,
    mut combos: Query<&mut ComboSelection>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut commands: Commands,
) {
    for (window, mut dirty, ui, mut state) in &mut windows {
        if !dirty.editable_values {
            continue;
        }
        dirty.editable_values = false;
        // A record that opens the parcel to all or stops the passes puts the
        // combo back to anyone, as the reference's refresh does.
        follow_pass_buyers(&mut state);
        let state = &*state;
        let texts = &mut texts;
        for (entity, check, is_ticked) in &checks {
            if host.of(entity) != Some(window) {
                continue;
            }
            set_check_marker(&mut commands, entity, is_ticked, check.kind.checked(state));
        }
        set_combo(
            &mut combos,
            ui.access_handles.pass_combo,
            usize::from(state.pass_to_group),
        );
        let draft = &state.draft;
        set_combo(
            &mut combos,
            ui.options_handles.category_combo,
            usize::from(draft.category.to_u8()),
        );
        set_combo(
            &mut combos,
            ui.options_handles.landing_combo,
            usize::from(draft.landing_type.min(2)),
        );
        set_value_node(
            texts,
            ui.options_handles.snapshot_value,
            &texture_label(draft.snapshot_id),
        );
        set_value_node(
            texts,
            ui.media_handles.texture_value,
            &texture_label(draft.media_id),
        );
        set_value_node(
            texts,
            ui.options_handles.landing_point,
            &coord_text(&draft.user_location),
        );
        let media_type = state.media.as_ref().map_or_else(
            || translator.get("about-land-none"),
            |m| m.media_type.clone(),
        );
        set_value_node(texts, ui.media_handles.media_type, &media_type);
        set_value_node(
            texts,
            ui.media_handles.media_size,
            &media_size_text(state.media.as_ref(), &translator),
        );
    }
}

/// Refresh each window's Covenant tab values in place.
fn update_covenant_tab(
    mut windows: Query<(&mut AboutLandDirty, &AboutLandUi, &AboutLandState)>,
    avatars: Res<AvatarState>,
    regions: Query<&SlRegionIdentity, With<SlCurrentRegion>>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.covenant_values {
            continue;
        }
        dirty.covenant_values = false;
        let texts = &mut texts;
        let handles = &ui.covenant_handles;
        let region = regions.iter().next().map(|region| &region.0);
        if let Some(covenant) = &state.covenant {
            set_value_node(texts, handles.estate, &covenant.estate_name);
            set_value_node(
                texts,
                handles.estate_owner,
                &estate_owner_agent(covenant).map_or_else(
                    || translator.get("about-land-none"),
                    |agent| avatars.label_text(agent),
                ),
            );
            set_value_node(
                texts,
                handles.timestamp,
                &format_unix_date(i64::from(covenant.covenant_timestamp)),
            );
        }
        set_value_node(
            texts,
            handles.text,
            &covenant_body(
                state.covenant.as_ref(),
                state.covenant_text.as_deref(),
                &translator,
            ),
        );
        set_value_node(
            texts,
            handles.region,
            &region
                .and_then(|r| r.sim_name.as_ref())
                .map_or_else(|| translator.get("about-land-loading"), ToString::to_string),
        );
        set_value_node(
            texts,
            handles.region_type,
            &product_text(region.map(|r| r.product), &translator),
        );
        set_value_node(
            texts,
            handles.region_rating,
            &maturity_text(region.map(|r| r.maturity), &translator),
        );
        let region_flags = region.map(sl_client_bevy::RegionIdentity::flags);
        set_value_node(
            texts,
            handles.resale,
            &resale_text(region_flags, &translator),
        );
        set_value_node(
            texts,
            handles.subdivide,
            &subdivide_text(region_flags, &translator),
        );
    }
}

/// Refresh each window's Objects tab values in place: the counts, and the
/// autoreturn field unless the resident is typing in it.
fn update_objects_tab(
    mut windows: Query<(&mut AboutLandDirty, &AboutLandUi, &mut AboutLandState)>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
    mut fields: Query<&mut EditableText>,
) {
    for (mut dirty, ui, mut state) in &mut windows {
        if !dirty.objects_values {
            continue;
        }
        dirty.objects_values = false;
        let texts = &mut texts;
        let handles = &ui.object_handles;
        let Some(clean_time) = state.parcel.as_ref().map(|parcel| parcel.other_clean_time) else {
            continue;
        };
        let want = clean_time.to_string();
        let mut left = want.clone();
        seed_one_field(
            &mut fields,
            handles.autoreturn,
            &want,
            state.shown_autoreturn.as_deref(),
            &mut left,
        );
        state.shown_autoreturn = Some(left);
        let Some(parcel) = &state.parcel else {
            continue;
        };
        set_value_node(
            texts,
            handles.region_capacity,
            &format!(
                "{} / {}",
                parcel.sim_wide_total_prims, parcel.sim_wide_max_prims
            ),
        );
        set_value_node(
            texts,
            handles.parcel_capacity,
            &parcel.max_prims.to_string(),
        );
        set_value_node(
            texts,
            handles.parcel_impact,
            &parcel.total_prims.to_string(),
        );
        set_value_node(
            texts,
            handles.owner_objects,
            &parcel.owner_prims.to_string(),
        );
        set_value_node(
            texts,
            handles.group_objects,
            &parcel.group_prims.to_string(),
        );
        set_value_node(
            texts,
            handles.other_objects,
            &parcel.other_prims.to_string(),
        );
        set_value_node(
            texts,
            handles.selected_objects,
            &parcel.selected_prims.to_string(),
        );
    }
}

/// Grey or open each window's own object and landing actions by what each one
/// needs — the reference's `LLPanelLandObjects::refresh` for the object rows,
/// FIRE-10043 for Teleport and `LLPanelLandAccess::refresh` for the pass
/// combo. Every frame: the inputs are a parcel record, the group roster and a
/// table pick, and a dozen controls are cheap to compare.
///
/// - **Show** / **Return…** of a class: the agent may return that class
///   ([`ReturnRights`]) and the parcel holds some of it.
/// - **Return objects…**: an owner is picked in the list and the agent may
///   return anything here.
/// - The autoreturn field: the agent may return anything here.
/// - **Teleport**: the parcel has a landing point.
/// - "Sell passes to": the agent may edit the parcel, entry is limited to a
///   list and passes are sold.
///
/// The object actions also need the window's region to be the agent's: a
/// window left behind by a teleport names a parcel id that means another
/// parcel now.
fn update_object_actions(
    windows: Query<(&AboutLandState, &AboutLandUi)>,
    identity: Res<SlIdentity>,
    groups: Res<GroupsModel>,
    god: Option<Res<AgentGodLevel>>,
    disabled: Query<(), With<InteractionDisabled>>,
    mut commands: Commands,
) {
    let standing = AgentStanding::of(&groups, god.as_deref());
    for (state, ui) in &windows {
        let here = state.is_on_agent_region(&identity);
        let rights = if here {
            ReturnRights::of(state, identity.agent_id, standing)
        } else {
            ReturnRights::default()
        };
        let parcel = state.parcel.as_ref();
        let class_open = |class: ObjectClass| {
            rights.allows(class) && parcel.is_some_and(|parcel| class.count(parcel) > 0)
        };
        let objects = &ui.object_handles;
        let flags = state.draft.parcel_flags;
        let wanted = [
            (objects.show_owner, class_open(ObjectClass::Owner)),
            (objects.return_owner, class_open(ObjectClass::Owner)),
            (objects.show_group, class_open(ObjectClass::Group)),
            (objects.return_group, class_open(ObjectClass::Group)),
            (objects.show_other, class_open(ObjectClass::Other)),
            (objects.return_other, class_open(ObjectClass::Other)),
            (
                objects.return_listed,
                rights.any() && state.selected_owner.is_some(),
            ),
            (objects.autoreturn, rights.any()),
            (
                ui.options_handles.teleport,
                here && parcel.is_some_and(|parcel| !is_unset(&parcel.user_location)),
            ),
            (
                ui.access_handles.pass_combo,
                state.can_edit
                    && flags.contains(ParcelFlags::USE_ACCESS_LIST)
                    && flags.contains(ParcelFlags::USE_PASS_LIST),
            ),
        ];
        for (entity, open) in wanted {
            let Some(entity) = entity else {
                continue;
            };
            let is_disabled = disabled.contains(entity);
            if open && is_disabled {
                commands.entity(entity).remove::<InteractionDisabled>();
            } else if !open && !is_disabled {
                commands.entity(entity).insert(InteractionDisabled);
            }
        }
    }
}

/// Whether a landing point is unset — the reference's `isExactlyZero`.
fn is_unset(location: &RegionCoordinates) -> bool {
    [location.x(), location.y(), location.z()]
        .into_iter()
        .all(|axis| axis.abs() <= 0.0)
}

/// Send an autoreturn time the resident committed (`Enter`, or focus leaving
/// the field) — `ParcelSetOtherCleanTime`, only when it differs from the
/// parcel's, as `LLPanelLandObjects::onCommitClean` sends it — and take it into
/// the window's record as the reference does (`setCleanOtherTime`): OpenSim
/// pushes no parcel record after it. An
/// empty field reads as 0 (never), as the reference's `atoi` reads it.
///
/// The field is then re-seeded whatever happened, so a time the agent may not
/// set, or one past the field's range, goes back to the parcel's.
fn commit_autoreturn(
    mut commits: FieldCommits,
    mut windows: Query<(&mut AboutLandState, &mut AboutLandDirty, &AboutLandUi)>,
    fields: Query<&EditableText>,
    identity: Res<SlIdentity>,
    groups: Res<GroupsModel>,
    god: Option<Res<AgentGodLevel>>,
    mut commands: MessageWriter<SlCommand>,
) {
    let standing = AgentStanding::of(&groups, god.as_deref());
    let autoreturn_fields: Vec<Entity> = windows
        .iter()
        .filter_map(|(_state, _dirty, ui)| ui.object_handles.autoreturn)
        .collect();
    for commit in commits.take(|entity| autoreturn_fields.contains(&entity)) {
        let Some((mut state, mut dirty, _ui)) = windows
            .iter_mut()
            .find(|(_state, _dirty, ui)| ui.object_handles.autoreturn == Some(commit.field))
        else {
            continue;
        };
        let Ok(editor) = fields.get(commit.field) else {
            continue;
        };
        let text = commit.text(editor);
        // Re-seed unconditionally: what was typed is either the record now or
        // refused.
        state.shown_autoreturn = None;
        dirty.objects_values = true;
        let minutes = match text.trim() {
            "" => Some(0),
            typed => typed.parse::<i32>().ok().filter(|minutes| *minutes >= 0),
        };
        let rights = ReturnRights::of(&state, identity.agent_id, standing);
        let (Some(minutes), true, true) =
            (minutes, rights.any(), state.is_on_agent_region(&identity))
        else {
            continue;
        };
        let Some(scoped) = state.scoped(&identity) else {
            continue;
        };
        let Some(parcel) = state.parcel.as_mut() else {
            continue;
        };
        if parcel.other_clean_time == minutes {
            continue;
        }
        parcel.other_clean_time = minutes;
        let seconds = u64::try_from(minutes).unwrap_or(0).saturating_mul(60);
        commands.write(SlCommand(Command::SetParcelOtherCleanTime {
            local_id: scoped,
            clean_time: std::time::Duration::from_secs(seconds),
        }));
    }
}

/// Refresh each window's Environment tab header — the two facts the *parcel
/// record* carries, which the land-environment panel below has no access to.
fn update_environment_tab(
    mut windows: Query<(&mut AboutLandDirty, &AboutLandUi, &AboutLandState)>,
    translator: Translator,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    for (mut dirty, ui, state) in &mut windows {
        if !dirty.environment_values {
            continue;
        }
        dirty.environment_values = false;
        let texts = &mut texts;
        let handles = &ui.environment_handles;
        if let Some(parcel) = &state.parcel {
            let allowed = if parcel.region_allow_environment_override {
                translator.get("about-land-yes")
            } else {
                translator.get("about-land-no")
            };
            set_value_node(texts, handles.override_allowed, &allowed);
            set_value_node(
                texts,
                handles.version,
                &parcel.parcel_environment_version.to_string(),
            );
        }
    }
}

/// Keep each window's Environment tab pointed at its parcel.
///
/// A window whose region the agent has left, or whose parcel has not resolved
/// yet, hands the panel a subject it refuses to publish from — which is the
/// same freeze the rest of this floater takes, spelled where the panel can act
/// on it.
fn aim_environment_panel(
    windows: Query<(&AboutLandState, &AboutLandUi)>,
    identity: Res<SlIdentity>,
    mut panels: Query<&mut LandEnvironmentSubject>,
) {
    for (state, ui) in &windows {
        let Some(entity) = ui.environment_handles.panel else {
            continue;
        };
        let Ok(mut subject) = panels.get_mut(entity) else {
            continue;
        };
        let parcel = state.parcel.as_ref();
        let wanted = LandEnvironmentSubject {
            parcel_id: parcel.map(|parcel| parcel.local_id.0),
            live: state.bound_circuit.is_some() && state.bound_circuit == identity.circuit_id,
            editable: state.can_edit,
            allow_override: parcel.is_some_and(|parcel| parcel.region_allow_environment_override),
            area: parcel.map_or(LandArea::ZERO, |parcel| parcel.area),
        };
        if *subject != wanted {
            *subject = wanted;
        }
    }
}

// ---------------------------------------------------------------------------
// Table view sync + populate + bind.
// ---------------------------------------------------------------------------

/// Rebuild each window's object-owners view (resolving names) when its tally or
/// the name caches change, and keep its virtual list's item count in step.
///
/// Two gates, and both matter. The **caches' own revisions** decide whether the
/// names are worth resolving again — not `Res<AvatarState>::is_changed()`, which
/// an avatar walking past sets (see [`crate::name_revisions`]). Then the
/// resolved rows are compared with what the view already shows, so the name that
/// did resolve rebuilds this table only if it belongs to somebody in it.
fn sync_owners_view(
    mut windows: Query<(
        &AboutLandState,
        &mut OwnersView,
        &mut AboutLandBuilt,
        &AboutLandUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    translator: Translator,
    mut lists: Query<&mut VirtualList>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    for (state, mut view, mut built, ui) in &mut windows {
        if !built.owners.due(state.owners_revision, names) {
            continue;
        }
        let rows: Vec<OwnerRowData> = state
            .owners
            .iter()
            .map(|owner| {
                let (kind_key, name) = match owner.owner {
                    OwnerKey::Agent(agent) => ("about-land-owner-agent", avatars.label_text(agent)),
                    OwnerKey::Group(group) => (
                        "about-land-owner-group",
                        groups
                            .group_name(group)
                            .map_or_else(|| format!("({group})"), str::to_owned),
                    ),
                };
                OwnerRowData {
                    kind: translator.get(kind_key),
                    name,
                    count: owner.count.to_string(),
                    most_recent: owner
                        .most_recent
                        .map(|unix| format_unix_date(i64::from(unix)))
                        .unwrap_or_default(),
                }
            })
            .collect();
        if rows == view.rows {
            continue;
        }
        view.rows = rows;
        if let Some(viewport) = ui.object_handles.owners_viewport
            && let Ok(mut list) = lists.get_mut(viewport)
        {
            list.item_count = view.rows.len();
        }
    }
}

/// Follow each window's pick in the object-owners table — the reference's
/// `LLPanelLandObjects::onCommitList`: the picked owner becomes the one
/// **Return objects…** returns, and their objects are highlighted
/// (`ParcelSelectObjects` with the list type naming the owner).
///
/// A pick whose owner the list no longer holds at that row — a refresh
/// emptied it — is dropped, along with the table's selection, as the
/// reference's refresh clears `mSelectedOwners`.
fn follow_owner_selection(
    mut windows: Query<(&mut AboutLandState, &AboutLandUi)>,
    mut tables: Query<&mut TableState>,
    identity: Res<SlIdentity>,
    mut selection: ResMut<SelectionSet>,
    mut commands: MessageWriter<SlCommand>,
) {
    for (mut state, ui) in &mut windows {
        let Some(mut table) = ui
            .object_handles
            .owners_table
            .and_then(|table| tables.get_mut(table).ok())
        else {
            continue;
        };
        let picked = table
            .primary_selected()
            .and_then(|index| state.owners.get(index))
            .map(|row| row.owner);
        if state.selected_owner.is_some() && picked != state.selected_owner {
            if picked.is_none() {
                table.clear_selection();
            }
            state.selected_owner = None;
        }
        if table.selection_revision() == state.owners_selection_read {
            continue;
        }
        state.owners_selection_read = table.selection_revision();
        if picked == state.selected_owner {
            continue;
        }
        state.selected_owner = picked;
        let (Some(owner), true, Some(scoped)) = (
            picked,
            state.is_on_agent_region(&identity),
            state.scoped(&identity),
        ) else {
            continue;
        };
        selection.unhighlight_all();
        commands.write(SlCommand(Command::SelectParcelObjects {
            local_id: scoped,
            return_type: ParcelReturnType::LIST,
            owner_ids: vec![owner],
        }));
    }
}

/// What an answered return sends, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the notice and the
/// commands.
#[derive(bevy::ecs::system::SystemParam)]
struct ReturnSends<'w> {
    /// The notice an **OK** posts.
    notifications: MessageWriter<'w, ShowNotification>,
    /// The return, the parcel re-sent and nothing else.
    commands: MessageWriter<'w, SlCommand>,
}

/// Act on the answer to a return's confirmation — the reference's
/// `callbackReturn*`: whatever the answer, the highlight Show or the pick put
/// up is dropped; on **OK** the notice is posted and the return sent, and the
/// window is brought up to date.
///
/// The reference re-sends the parcel (`sendParcelPropertiesUpdate`), whose echo
/// carries the new counts, and empties its owner list. This sends the grid's
/// own last record rather than the window's draft — a return must not carry a
/// half-made edit out with it — and only from an owner, whose update the grid
/// accepts; and it asks for the owner tally again rather than leaving the list
/// empty, so the list shows what the return left.
fn answer_return_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    mut confirm: ResMut<AboutLandConfirm>,
    mut windows: Query<&mut AboutLandState>,
    mut selection: ResMut<SelectionSet>,
    identity: Res<SlIdentity>,
    mut tallies: ResMut<OwnerTallyQueue>,
    sends: ReturnSends,
) {
    let ReturnSends {
        mut notifications,
        mut commands,
    } = sends;
    for response in responses.read() {
        let Some(pending) = confirm
            .0
            .take_if(|pending| response.is_for(pending.confirm))
        else {
            continue;
        };
        selection.unhighlight_all();
        if response.answer(pending.confirm) != Some(OkCancel::Ok) {
            continue;
        }
        notifications.write(pending.notice);
        commands.write(SlCommand(pending.command));
        let Ok(mut state) = windows.get_mut(pending.window) else {
            continue;
        };
        let Some(scoped) = state
            .scoped(&identity)
            .filter(|_scoped| state.is_on_agent_region(&identity))
        else {
            continue;
        };
        if state.can_edit
            && let Some(mut record) = state.seeded.clone()
        {
            record.local_id = scoped.id();
            commands.write(SlCommand(Command::UpdateParcel(Box::new(record))));
        }
        tallies.ask(pending.window, scoped);
        state.tally = TallyStatus::Waiting;
    }
}

/// Drop the highlight once an About Land window closes, as the reference
/// unhighlights when its floater closes — what Show lit up belongs to the
/// window that asked.
fn unhighlight_on_close(
    mut closed: RemovedComponents<AboutLandState>,
    mut selection: ResMut<SelectionSet>,
) {
    if closed.read().count() > 0 {
        selection.unhighlight_all();
    }
}

/// Rebuild each window's allow-list view.
fn sync_allow_view(
    mut windows: Query<(
        &AboutLandState,
        &mut AllowView,
        &mut AboutLandBuilt,
        &AboutLandUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    translator: Translator,
    mut lists: Query<&mut VirtualList>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    for (state, mut view, mut built, ui) in &mut windows {
        let Some(rows) = resolved_access_rows(
            state.allow_revision,
            &state.access_allow,
            &view.rows,
            &mut built.allow,
            &avatars,
            names,
            &translator,
        ) else {
            continue;
        };
        view.rows = rows;
        set_item_count(
            &mut lists,
            ui.access_handles.allow_viewport,
            view.rows.len(),
        );
    }
}

/// Rebuild each window's ban-list view.
fn sync_ban_view(
    mut windows: Query<(
        &AboutLandState,
        &mut BanView,
        &mut AboutLandBuilt,
        &AboutLandUi,
    )>,
    avatars: Res<AvatarState>,
    groups: Res<GroupsModel>,
    translator: Translator,
    mut lists: Query<&mut VirtualList>,
) {
    let names = NameRevisions::read(&avatars, &groups);
    for (state, mut view, mut built, ui) in &mut windows {
        let Some(rows) = resolved_access_rows(
            state.ban_revision,
            &state.access_ban,
            &view.rows,
            &mut built.ban,
            &avatars,
            names,
            &translator,
        ) else {
            continue;
        };
        view.rows = rows;
        set_item_count(&mut lists, ui.access_handles.ban_viewport, view.rows.len());
    }
}

/// An access list's rows, resolved — or `None` when the view already shows them.
///
/// `None` covers the two cheap answers: nothing has moved since the last pass
/// (no names resolved), and something moved but not a name **this** list draws,
/// which is the common case in a busy region. Returning the rows is what marks
/// the view changed and re-binds them, so it is worth the comparison.
fn resolved_access_rows(
    revision: u64,
    entries: &[ParcelAccessEntry],
    current: &[AccessRowData],
    built: &mut ViewBuilt,
    avatars: &AvatarState,
    names: NameRevisions,
    translator: &Translator,
) -> Option<Vec<AccessRowData>> {
    if !built.due(revision, names) {
        return None;
    }
    let rows: Vec<AccessRowData> = entries
        .iter()
        .map(|entry| AccessRowData {
            id: entry.id,
            name: avatars.label_text(AgentKey::from(entry.id)),
            expiry: expiry_text(entry.time, translator),
        })
        .collect();
    (rows != current).then_some(rows)
}

/// Point a virtual list at a row count.
fn set_item_count(lists: &mut Query<&mut VirtualList>, viewport: Option<Entity>, count: usize) {
    if let Some(viewport) = viewport
        && let Ok(mut list) = lists.get_mut(viewport)
    {
        list.item_count = count;
    }
}

/// Build each newly-pooled owner row's cells once.
/// Build each newly-pooled owner row's cells once, in whichever window's list
/// it was pooled into.
fn populate_owner_rows(
    mut commands: Commands,
    windows: Query<&AboutLandUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        for ui in &windows {
            let (Some(viewport), Some(table)) = (
                ui.object_handles.owners_viewport,
                ui.object_handles.owners_table,
            ) else {
                continue;
            };
            if child_of.parent() != viewport {
                continue;
            }
            spawn_table_row(&mut commands, row_entity, table, &OWNERS_TABLE);
            commands.entity(row_entity).observe(on_owner_row_press);
            break;
        }
    }
}

/// A press on a pooled owner row: the table widget already owns the
/// selection (which [`follow_owner_selection`] turns into a highlight), so
/// this only adds the reference's double-click, which opens the owner's
/// profile — the group's for a group (`LLPanelLandObjects::onDoubleClickOwner`).
fn on_owner_row_press(
    press: On<PointerPress>,
    rows: Query<&VirtualRow>,
    host: FloaterHost,
    mut windows: Query<&mut AboutLandState>,
    double_click: DoubleClickWindow,
    mut avatar_profiles: MessageWriter<OpenAvatarProfile>,
    mut group_profiles: MessageWriter<OpenGroupProfile>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(row) = rows.get(press.entity) else {
        return;
    };
    let Some(window) = host.of(press.entity) else {
        return;
    };
    let Ok(mut state) = windows.get_mut(window) else {
        return;
    };
    let Some(owner) = row
        .index
        .and_then(|index| state.owners.get(index))
        .map(|row| row.owner)
    else {
        return;
    };
    let now = double_click.now_secs();
    let repeated = state
        .owner_click
        .is_some_and(|(last, time)| last == owner && double_click.holds(now - time));
    if !repeated {
        state.owner_click = Some((owner, now));
        return;
    }
    state.owner_click = None;
    match owner {
        OwnerKey::Agent(agent) => {
            avatar_profiles.write(OpenAvatarProfile { agent });
        }
        OwnerKey::Group(group) => {
            group_profiles.write(OpenGroupProfile { group });
        }
    }
}

/// Bind each pooled owner row to its [`OwnerRowData`].
/// Bind each pooled owner row to its window's [`OwnerRowData`].
fn bind_owner_rows(
    windows: Query<(Ref<OwnersView>, &AboutLandUi)>,
    rows: Query<(Ref<VirtualRow>, &ChildOf, &crate::ui_table::TableRowCells)>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (view, ui) in &windows {
        let Some(viewport) = ui.object_handles.owners_viewport else {
            continue;
        };
        let refresh = view.is_changed();
        for (row, child_of, cells) in &rows {
            if child_of.parent() != viewport {
                continue;
            }
            if !refresh && !row.is_changed() {
                continue;
            }
            let Some(data) = row.index.and_then(|index| view.rows.get(index)) else {
                continue;
            };
            set_cell(&mut texts, cells, 0, &data.kind);
            set_cell(&mut texts, cells, 1, &data.name);
            set_cell(&mut texts, cells, 2, &data.count);
            set_cell(&mut texts, cells, 3, &data.most_recent);
        }
    }
}

/// Build each newly-pooled access row's cells + Remove button once.
/// Build each newly-pooled access row's cells + Remove button once, in
/// whichever window's list it was pooled into.
fn populate_access_rows(
    mut commands: Commands,
    windows: Query<&AboutLandUi>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    for (row_entity, child_of) in &new_rows {
        let parent = child_of.parent();
        for ui in &windows {
            let (table, spec, scope) = if Some(parent) == ui.access_handles.allow_viewport {
                (
                    ui.access_handles.allow_table,
                    &ALLOW_TABLE,
                    AccessScope::Allow,
                )
            } else if Some(parent) == ui.access_handles.ban_viewport {
                (ui.access_handles.ban_table, &BAN_TABLE, AccessScope::Ban)
            } else {
                continue;
            };
            let Some(table) = table else {
                continue;
            };
            let cells = spawn_table_row(&mut commands, row_entity, table, spec);
            if let Some(custom) = cells.cell(2) {
                spawn_remove_button(&mut commands, custom, scope, row_entity, FONT_SIZE);
            }
            break;
        }
    }
}

/// Every window's access-list views, state and handles — the row binder's read
/// of the windows, named because the tuple is past the point of reading well
/// inline.
type AccessBindWindows<'world, 'state> = Query<
    'world,
    'state,
    (
        Entity,
        Ref<'static, AllowView>,
        Ref<'static, BanView>,
        Ref<'static, AboutLandState>,
        &'static AboutLandUi,
    ),
>;

/// Bind each pooled access row to its window's [`AccessRowData`].
fn bind_access_rows(
    windows: AccessBindWindows,
    rows: Query<(Ref<VirtualRow>, &ChildOf, &crate::ui_table::TableRowCells)>,
    removes: Query<Entity, With<RemoveAccessButton>>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut visibility: Query<&mut Visibility>,
    mut texts: Query<(&mut Text, &mut TextColor, Option<&mut ClassList>)>,
) {
    for (window, allow, ban, state, ui) in &windows {
        let refresh = allow.is_changed() || ban.is_changed() || state.is_changed();
        for (row, child_of, cells) in &rows {
            let parent = child_of.parent();
            let view = if Some(parent) == ui.access_handles.allow_viewport {
                &allow.rows
            } else if Some(parent) == ui.access_handles.ban_viewport {
                &ban.rows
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
            set_cell(&mut texts, cells, 1, &data.expiry);
        }
        // Show each Remove button only when the agent may edit **this** parcel
        // (a parked row hides the whole row, so this only ever reveals buttons
        // on bound rows).
        let want = if state.can_edit {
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
// Edit observers / handlers.
// ---------------------------------------------------------------------------

/// Write an editable checkbox's new state into the draft, in the window it was
/// toggled in.
///
/// The widget announces the toggle and has already moved its own `Checked`, so
/// this owns the **draft** and not the look. A refusal — a parcel the agent may
/// not edit, or a read-only reflection with no write path — puts the marker
/// back where the parcel says it belongs, because the tick moved before anyone
/// asked whether it was allowed to.
fn on_about_land_check(
    change: On<ValueChange<bool>>,
    checks: Query<&AboutLandCheck>,
    mut windows: Query<(&mut AboutLandState, &mut AboutLandDirty)>,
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
    let Ok((mut state, mut dirty)) = windows.get_mut(window) else {
        return;
    };
    if !state.can_edit || !check.kind.editable() {
        set_check_marker(
            &mut commands,
            entity,
            change.value,
            check.kind.checked(&state),
        );
        return;
    }
    check.kind.toggle(&mut state.draft);
    let to_group = state.pass_to_group;
    follow_pass_buyers(&mut state);
    if state.pass_to_group != to_group {
        dirty.editable_values = true;
    }
}

/// What the Objects and Options tabs' own actions reach, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the names a confirmation
/// quotes, the highlight, the confirmation slot, the notices and the teleport.
#[derive(bevy::ecs::system::SystemParam)]
struct ObjectActionSinks<'w, 's> {
    /// The group roster: the rights on a group's land, and group names.
    groups: Res<'w, GroupsModel>,
    /// The god level the simulator granted; absent in a host without the
    /// notices, which counts the agent as no god.
    god: Option<Res<'w, AgentGodLevel>>,
    /// Resident names.
    avatars: Res<'w, AvatarState>,
    /// The highlight a Show replaces.
    selection: ResMut<'w, SelectionSet>,
    /// The return waiting on its confirmation.
    confirm: ResMut<'w, AboutLandConfirm>,
    /// The confirmations.
    notifications: MessageWriter<'w, ShowNotification>,
    /// The teleport overlay a Teleport opens.
    begin_teleport: MessageWriter<'w, BeginTeleportFlow>,
    /// The agent's region, whose handle a Teleport names.
    regions: Query<'w, 's, &'static SlRegionIdentity, With<SlCurrentRegion>>,
    /// What RLV leaves of teleporting.
    rlv: RlvGate<'w, 's>,
    /// Where a refused teleport's notice is raised.
    world: Commands<'w, 's>,
}

impl ObjectActionSinks<'_, '_> {
    /// An owner's name as a confirmation quotes it.
    fn owner_name(&self, owner: OwnerKey) -> String {
        match owner {
            OwnerKey::Agent(agent) => self.avatars.label_text(agent),
            OwnerKey::Group(group) => self.group_name(Some(group)),
        }
    }

    /// A group's name, or nothing for no group.
    fn group_name(&self, group: Option<sl_client_bevy::GroupKey>) -> String {
        group
            .and_then(|group| self.groups.group_name(group))
            .map(str::to_owned)
            .unwrap_or_default()
    }

    /// Ask the grid to highlight `return_type` of the parcel's objects —
    /// dropping what is highlighted now first, as the reference's
    /// `send_parcel_select_objects` does.
    fn show(
        &mut self,
        scoped: ScopedParcelId,
        return_type: ParcelReturnType,
        owner_ids: Vec<OwnerKey>,
        commands: &mut MessageWriter<SlCommand>,
    ) {
        self.selection.unhighlight_all();
        commands.write(SlCommand(Command::SelectParcelObjects {
            local_id: scoped,
            return_type,
            owner_ids,
        }));
    }

    /// Raise `confirm` and keep `pending` until it is answered.
    fn ask(&mut self, confirm: ShowNotification, pending: PendingReturn) {
        self.notifications.write(confirm);
        self.confirm.0 = Some(pending);
    }
}

/// The confirmation and the notice for returning one class of `parcel`'s
/// objects — the reference's `onClickReturn{Owner,Group,Other}Objects` and
/// their callbacks.
fn class_return(
    class: ObjectClass,
    parcel: &ParcelInfo,
    agent: Option<AgentKey>,
    sinks: &ObjectActionSinks,
) -> (TemplateRef<OkCancel>, ShowNotification, ShowNotification) {
    let count = class.count(parcel).to_string();
    let own_parcel = matches!(parcel.owner, OwnerKey::Agent(owner) if Some(owner) == agent);
    let (confirm, name, notice) = match class {
        ObjectClass::Owner if own_parcel => (
            RETURN_OWNED_BY_SELF,
            None,
            ShowNotification::new("OwnedObjectsReturned"),
        ),
        ObjectClass::Owner => {
            let name = sinks.owner_name(parcel.owner);
            (
                RETURN_OWNED_BY_USER,
                Some(name.clone()),
                ShowNotification::new("OtherObjectsReturned").arg("NAME", name),
            )
        }
        ObjectClass::Group => {
            let name = sinks.group_name(parcel.group);
            (
                RETURN_DEEDED_TO_GROUP,
                Some(name.clone()),
                ShowNotification::new("GroupObjectsReturned").arg("GROUPNAME", name),
            )
        }
        ObjectClass::Other => {
            let notice = ShowNotification::new("UnOwnedObjectsReturned");
            match parcel.owner {
                OwnerKey::Group(_group) => (
                    RETURN_NOT_OWNED_BY_GROUP,
                    Some(sinks.group_name(parcel.group)),
                    notice,
                ),
                _owner if own_parcel => (RETURN_NOT_OWNED_BY_SELF, None, notice),
                OwnerKey::Agent(_agent) => (
                    RETURN_NOT_OWNED_BY_USER,
                    Some(sinks.owner_name(parcel.owner)),
                    notice,
                ),
            }
        }
    };
    let mut ask = ShowNotification::new(confirm.name()).arg("N", count);
    if let Some(name) = name {
        ask = ask.arg("NAME", name);
    }
    (confirm, ask, notice)
}

/// The confirmation and the notice for returning the objects of `owner`, picked
/// in the owner list — `onClickReturnOwnerList` and its callback.
fn listed_return(
    owner: OwnerKey,
    count: i32,
    sinks: &ObjectActionSinks,
) -> (TemplateRef<OkCancel>, ShowNotification, ShowNotification) {
    let name = sinks.owner_name(owner);
    let (confirm, notice) = match owner {
        OwnerKey::Group(_group) => (
            RETURN_DEEDED_TO_GROUP,
            ShowNotification::new("GroupObjectsReturned").arg("GROUPNAME", name.clone()),
        ),
        OwnerKey::Agent(_agent) => (
            RETURN_OWNED_BY_USER,
            ShowNotification::new("OtherObjectsReturned2").arg("NAME", name.clone()),
        ),
    };
    let ask = ShowNotification::new(confirm.name())
        .arg("NAME", name)
        .arg("N", count.to_string());
    (confirm, ask, notice)
}

/// Where an About Land press goes besides the grid, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the pickers the parcel's
/// own fields open, and what the object and landing actions reach.
#[derive(bevy::ecs::system::SystemParam)]
struct LandActionSinks<'w, 's> {
    /// The avatar, group and texture pickers.
    pickers: LandPickers<'w>,
    /// The object and landing actions' resources and messages.
    objects: ObjectActionSinks<'w, 's>,
}

/// Dispatch a floater button press, in the window it was pressed in.
fn on_about_land_action(
    press: On<PointerPress>,
    actions: Query<&AboutLandAction>,
    mut windows: Query<(&mut AboutLandState, &AboutLandUi)>,
    host: FloaterHost,
    facts: LandActionFacts,
    mut sl_commands: MessageWriter<SlCommand>,
    sinks: LandActionSinks,
) {
    let LandActionFacts {
        identity,
        agent_position,
        fields,
        mut tallies,
    } = facts;
    let LandActionSinks {
        pickers: open_pickers,
        objects: mut sinks,
    } = sinks;
    let LandPickers {
        mut pickers,
        mut group_pickers,
        mut texture_pickers,
    } = open_pickers;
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
    // The owners refresh is a read and the object actions are judged by their
    // own rights below; the rest write the parcel, which is the owner's.
    if action.needs_ownership() && !state.can_edit {
        return;
    }
    let Some(scoped) = state.scoped(&identity) else {
        return;
    };
    match action {
        AboutLandAction::ShowObjects(_)
        | AboutLandAction::ReturnObjects(_)
        | AboutLandAction::ReturnListedOwner
        | AboutLandAction::TeleportToLanding => object_press(
            *action,
            window,
            &state,
            scoped,
            &identity,
            &mut sinks,
            &mut sl_commands,
        ),
        AboutLandAction::Apply => apply_draft(&mut state, ui, &fields, scoped, &mut sl_commands),
        AboutLandAction::RefreshOwners => {
            tallies.ask(window, scoped);
            state.tally = TallyStatus::Waiting;
        }
        AboutLandAction::PickSnapshot => {
            texture_pickers.write(OpenTexturePicker {
                requester: press.entity,
                field: Box::from("about-land-snapshot"),
                current: state
                    .draft
                    .snapshot_id
                    .unwrap_or_else(|| TextureKey::from(Uuid::nil())),
                kind: PickerKind::Texture,
            });
        }
        AboutLandAction::PickMediaTexture => {
            texture_pickers.write(OpenTexturePicker {
                requester: press.entity,
                field: Box::from("about-land-media-texture"),
                current: state
                    .draft
                    .media_id
                    .unwrap_or_else(|| TextureKey::from(Uuid::nil())),
                kind: PickerKind::Texture,
            });
        }
        AboutLandAction::SetLandingPoint => {
            if let Some(position) = agent_position.position() {
                state.draft.user_location =
                    RegionCoordinates::new(position.x, position.y, position.z);
            }
        }
        AboutLandAction::ClearLandingPoint => {
            state.draft.user_location = RegionCoordinates::new(0.0, 0.0, 0.0);
        }
        // The agent's own groups only, and "none" among them: a parcel's group
        // may be cleared, but the simulator refuses one the owner is not in.
        AboutLandAction::SetGroup => {
            group_pickers.write(OpenGroupPicker::new(press.entity, PICK_GROUP));
        }
        // Both access lists take a multi-pick. The reference only does that on
        // the ban list — its allow list was never updated when the ban path
        // grew one — and two buttons side by side that answer a modified click
        // differently is worse than the small divergence.
        //
        // The pressed button is what the pick comes back to: it names both the
        // list (its own `AboutLandAction`) and the window (the floater it lives
        // in), so two About Land windows never take each other's answer.
        AboutLandAction::AddAllowed => {
            pickers.write(OpenAvatarPicker::many(press.entity, PICK_ALLOW));
        }
        AboutLandAction::AddBanned => {
            pickers.write(OpenAvatarPicker::many(press.entity, PICK_BAN));
        }
    }
}

/// Act on a press of one of the Objects tab's buttons or the Options tab's
/// Teleport, in `window` — each judged by what it needs, as
/// [`update_object_actions`] greys them, since a press can reach a button the
/// same frame its gate closes.
///
/// A return highlights what it is about to return first and raises the
/// reference's confirmation; [`answer_return_confirmations`] sends it.
fn object_press(
    action: AboutLandAction,
    window: Entity,
    state: &AboutLandState,
    scoped: ScopedParcelId,
    identity: &SlIdentity,
    sinks: &mut ObjectActionSinks,
    commands: &mut MessageWriter<SlCommand>,
) {
    let Some(parcel) = state.parcel.as_ref() else {
        return;
    };
    if !state.is_on_agent_region(identity) {
        return;
    }
    let rights = ReturnRights::of(
        state,
        identity.agent_id,
        AgentStanding::of(&sinks.groups, sinks.god.as_deref()),
    );
    match action {
        AboutLandAction::ShowObjects(class) if rights.allows(class) => {
            sinks.show(scoped, class.return_type(), Vec::new(), commands);
        }
        AboutLandAction::ReturnObjects(class)
            if rights.allows(class) && class.count(parcel) > 0 =>
        {
            sinks.show(scoped, class.return_type(), Vec::new(), commands);
            let (confirm, ask, notice) = class_return(class, parcel, identity.agent_id, sinks);
            sinks.ask(
                ask,
                PendingReturn {
                    window,
                    confirm,
                    command: Command::ReturnParcelObjects {
                        local_id: scoped,
                        return_type: class.return_type(),
                        owner_ids: Vec::new(),
                        task_ids: Vec::new(),
                    },
                    notice,
                },
            );
        }
        AboutLandAction::ReturnListedOwner if rights.any() => {
            let Some(owner) = state.selected_owner else {
                return;
            };
            let count = state
                .owners
                .iter()
                .find(|row| row.owner == owner)
                .map_or(0, |row| row.count);
            sinks.show(scoped, ParcelReturnType::LIST, vec![owner], commands);
            let (confirm, ask, notice) = listed_return(owner, count, sinks);
            sinks.ask(
                ask,
                PendingReturn {
                    window,
                    confirm,
                    command: Command::ReturnParcelObjects {
                        local_id: scoped,
                        return_type: ParcelReturnType::LIST,
                        owner_ids: vec![owner],
                        task_ids: Vec::new(),
                    },
                    notice,
                },
            );
        }
        AboutLandAction::TeleportToLanding if !is_unset(&parcel.user_location) => {
            let Ok(region) = sinks.regions.single() else {
                return;
            };
            let region_handle = region.0.region_handle;
            if !sinks
                .rlv
                .check_teleport_to(region_handle, &parcel.user_location, &mut sinks.world)
            {
                return;
            }
            issue_teleport(
                commands,
                &mut sinks.begin_teleport,
                TeleportTarget {
                    region_handle,
                    position: parcel.user_location,
                    look_at: Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                },
                Some(parcel.name.clone()),
            );
        }
        _refused => {}
    }
}

/// Resolve and act on a per-row access Remove press, in the window it was
/// pressed in.
fn on_remove_access(
    press: On<PointerPress>,
    buttons: Query<&RemoveAccessButton>,
    rows: Query<&VirtualRow>,
    mut windows: Query<(&AllowView, &BanView, &mut AboutLandState)>,
    host: FloaterHost,
    mut writer: AccessListWriter,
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
    let Ok((allow, ban, mut state)) = windows.get_mut(window) else {
        return;
    };
    if !state.can_edit {
        return;
    }
    let Ok(row) = rows.get(button.row) else {
        return;
    };
    let Some(index) = row.index else {
        return;
    };
    let id = match button.scope {
        AccessScope::Allow => allow.rows.get(index).map(|entry| entry.id),
        AccessScope::Ban => ban.rows.get(index).map(|entry| entry.id),
    };
    let (Some(id), Some(scoped)) = (id, state.scoped(&writer.identity)) else {
        return;
    };
    remove_access_entry(&mut state, button.scope, id, scoped, writer.sinks());
}

/// Fold a combo pick into the draft.
/// Fold a combo pick into the draft of the window whose combo it was.
fn apply_combo_edits(
    mut changed: MessageReader<ComboChanged>,
    mut windows: Query<(&AboutLandUi, &mut AboutLandState, &mut AboutLandDirty)>,
) {
    let frame: Vec<ComboChanged> = changed.read().copied().collect();
    if frame.is_empty() {
        return;
    }
    for (ui, mut state, mut dirty) in &mut windows {
        for event in &frame {
            if Some(event.combo) == ui.options_handles.category_combo {
                state.draft.category =
                    ParcelCategory::from_u8(u8::try_from(event.active).unwrap_or(0));
            } else if Some(event.combo) == ui.options_handles.landing_combo {
                state.draft.landing_type = u8::try_from(event.active).unwrap_or(0);
            } else if Some(event.combo) == ui.access_handles.pass_combo {
                choose_pass_buyers(&mut state, event.active == 1);
                // The group check may have moved.
                dirty.editable_values = true;
            }
        }
    }
}

/// Fold the "Sell passes to" choice into the draft — the reference's
/// `LLPanelLandAccess::onCommitAny`: on a list-limited parcel that sells
/// passes, choosing the group turns group access off, so the group is let in by
/// buying a pass rather than by being the group. A choice while the combo is
/// closed (not the owner, or no passes sold) is not taken.
const fn choose_pass_buyers(state: &mut AboutLandState, to_group: bool) {
    let flags = state.draft.parcel_flags;
    if !state.can_edit
        || !flags.contains(ParcelFlags::USE_ACCESS_LIST)
        || !flags.contains(ParcelFlags::USE_PASS_LIST)
    {
        return;
    }
    state.pass_to_group = to_group;
    if to_group && flags.contains(ParcelFlags::USE_ACCESS_GROUP) {
        state.draft.parcel_flags =
            ParcelFlags::from_bits(flags.bits() & !ParcelFlags::USE_ACCESS_GROUP.bits());
    }
}

/// Keep the "Sell passes to" choice in step with a checkbox just toggled — the
/// reference's `onCommitGroupCheck` and the refresh after it: ticking group
/// access while the passes go to the group puts them back to anyone, and a
/// parcel open to all or selling no passes has its combo read anyone.
const fn follow_pass_buyers(state: &mut AboutLandState) {
    let flags = state.draft.parcel_flags;
    if !flags.contains(ParcelFlags::USE_ACCESS_LIST)
        || !flags.contains(ParcelFlags::USE_PASS_LIST)
        || flags.contains(ParcelFlags::USE_ACCESS_GROUP)
    {
        state.pass_to_group = false;
    }
}

/// Fold a texture pick into the draft and its button label.
/// Fold a texture pick into the draft and button label of the window whose
/// swatch asked for it.
fn apply_texture_edits(
    mut picked: MessageReader<TexturePicked>,
    mut windows: Query<(&AboutLandUi, &mut AboutLandState)>,
    swatches: Query<&SwatchTexture>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    for event in picked.read() {
        if !event.final_pick {
            continue;
        }
        let Ok(swatch) = swatches.get(event.requester) else {
            continue;
        };
        // The pick belongs to the window the pressed swatch lives in — the
        // picker echoes the button, and the button names its window.
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok((ui, mut state)) = windows.get_mut(window) else {
            continue;
        };
        let texture = (event.texture.uuid() != Uuid::nil()).then_some(event.texture);
        match swatch.action {
            AboutLandAction::PickSnapshot => {
                state.draft.snapshot_id = texture;
                set_value_node(
                    &mut texts,
                    ui.options_handles.snapshot_value,
                    &texture_label(texture),
                );
            }
            AboutLandAction::PickMediaTexture => {
                state.draft.media_id = texture;
                set_value_node(
                    &mut texts,
                    ui.media_handles.texture_value,
                    &texture_label(texture),
                );
            }
            _other => {}
        }
    }
}

/// Fold the avatar picks into the allow / ban list of the window that asked,
/// and commit them.
///
/// The pick names the **Add button** that asked, which answers both questions:
/// which list, from the button's own [`AboutLandAction`], and which window,
/// from the floater it lives in ([`host_floater`]). The claim slot this
/// replaces held one scope for the whole viewer, so a second About Land
/// window's Add overwrote the first's and the first's confirmed pick vanished.
fn apply_avatar_picks(
    mut picked: MessageReader<AvatarPicked>,
    mut windows: Query<&mut AboutLandState>,
    actions: Query<&AboutLandAction>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut writer: AccessListWriter,
) {
    let frame: Vec<AvatarPicked> = picked.read().cloned().collect();
    if frame.is_empty() {
        return;
    }
    for event in &frame {
        let scope = match actions.get(event.requester) {
            Ok(AboutLandAction::AddAllowed) => AccessScope::Allow,
            Ok(AboutLandAction::AddBanned) => AccessScope::Ban,
            Ok(_) | Err(_) => continue,
        };
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if !state.can_edit {
            continue;
        }
        let Some(scoped) = state.scoped(&writer.identity) else {
            continue;
        };
        add_access_entries(
            &mut state,
            scope,
            event.picks.iter().map(|chosen| chosen.agent),
            scoped,
            writer.sinks(),
        );
    }
}

/// Fold a group pick into the parcel's group and post it.
///
/// Routed like the avatar picks: the pressed Set… button names both the action
/// and, through [`host_floater`], its window. Unlike every other General-tab
/// edit this commits **on the pick** rather than on Apply, because the group
/// the tab shows is the parcel's own and only the grid's echo moves it — the
/// reference commits here too (`LLPanelLandGeneral::setGroup`). A pick of the
/// "none" row clears the group, which is what that row is offered for.
fn apply_group_picks(
    mut picked: MessageReader<GroupPicked>,
    mut windows: Query<&mut AboutLandState>,
    actions: Query<&AboutLandAction>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    identity: Res<SlIdentity>,
    mut commands: MessageWriter<SlCommand>,
) {
    let frame: Vec<GroupPicked> = picked.read().cloned().collect();
    if frame.is_empty() {
        return;
    }
    for event in &frame {
        let Ok(AboutLandAction::SetGroup) = actions.get(event.requester) else {
            continue;
        };
        let Some(window) = host_floater(event.requester, &parents, &floaters) else {
            continue;
        };
        let Ok(mut state) = windows.get_mut(window) else {
            continue;
        };
        if !state.can_edit {
            continue;
        }
        let Some(scoped) = state.scoped(&identity) else {
            continue;
        };
        state.draft.group_id = event.group;
        commit_draft(&mut state, scoped, &mut commands);
    }
}

/// Compose the draft from the edit fields and commit it with a refresh.
fn apply_draft(
    state: &mut AboutLandState,
    ui: &AboutLandUi,
    fields: &Query<&EditableText>,
    scoped: ScopedParcelId,
    commands: &mut MessageWriter<SlCommand>,
) {
    if !state.can_edit {
        return;
    }
    let read = |entity: Option<Entity>| {
        entity
            .and_then(|field| fields.get(field).ok())
            .map(|field| field.value().to_string())
    };
    let draft = &mut state.draft;
    if let Some(name) = read(ui.general_handles.name_field) {
        draft.name = name;
    }
    if let Some(description) = read(ui.general_handles.desc_field) {
        draft.description = description;
    }
    draft.media_url = read(ui.media_handles.url_field).and_then(parse_url);
    draft.music_url = read(ui.sound_handles.music_field).and_then(parse_url);
    if let Some(price) =
        read(ui.access_handles.pass_price_field).and_then(|v| v.trim().parse::<u64>().ok())
    {
        draft.pass_price = LindenAmount(price);
    }
    if let Some(hours) =
        read(ui.access_handles.pass_hours_field).and_then(|v| v.trim().parse::<f32>().ok())
    {
        draft.pass_hours = hours;
    }
    commit_draft(state, scoped, commands);
}

/// Post the draft as it stands.
///
/// There is no read-back request: the update itself asks the region to push
/// the parcel back (its `flags`, as the reference's
/// `LLViewerParcelMgr::sendParcelPropertiesUpdate` sets them), and that push
/// reaches [`AboutLandState::merge_parcel`]. A by-id request would add nothing
/// on Second Life, and OpenSim ignores `ParcelPropertiesRequestByID`
/// altogether.
///
/// Split out of [`apply_draft`] for the group **Set…**, which commits on the
/// pick rather than waiting for Apply — as the reference does
/// (`LLPanelLandGeneral::setGroup` calls `sendParcelPropertiesUpdate`
/// immediately) and as this floater must, since the group it shows is the
/// *parcel's* group and only the grid's echo moves it. It deliberately does not
/// read the edit fields: a group set must not smuggle out a half-typed name.
fn commit_draft(
    state: &mut AboutLandState,
    scoped: ScopedParcelId,
    commands: &mut MessageWriter<SlCommand>,
) {
    state.draft.local_id = scoped.id();
    commands.write(SlCommand(Command::UpdateParcel(Box::new(
        state.draft.clone(),
    ))));
}

/// Append agents to an access list and commit it, once for the whole pick.
///
/// Agents already on the list are skipped; a pick that adds nobody sends
/// nothing.
fn add_access_entries(
    state: &mut AboutLandState,
    scope: AccessScope,
    agents: impl IntoIterator<Item = AgentKey>,
    scoped: ScopedParcelId,
    sinks: AccessListSinks<'_, '_, '_>,
) {
    if !state.can_edit {
        return;
    }
    let list = match scope {
        AccessScope::Allow => &mut state.access_allow,
        AccessScope::Ban => &mut state.access_ban,
    };
    let mut added = false;
    for agent in agents {
        let id = agent.0.0;
        if list.iter().any(|entry| entry.id == id) {
            continue;
        }
        list.push(ParcelAccessEntry {
            id,
            time: 0,
            flags: ParcelAccessFlags::NONE,
        });
        added = true;
    }
    if !added {
        return;
    }
    bump_access_revision(state, scope);
    send_access_list(state, scope, scoped, sinks);
}

/// Remove an agent from an access list and commit it.
fn remove_access_entry(
    state: &mut AboutLandState,
    scope: AccessScope,
    id: Uuid,
    scoped: ScopedParcelId,
    sinks: AccessListSinks<'_, '_, '_>,
) {
    if !state.can_edit {
        return;
    }
    let list = match scope {
        AccessScope::Allow => &mut state.access_allow,
        AccessScope::Ban => &mut state.access_ban,
    };
    list.retain(|entry| entry.id != id);
    bump_access_revision(state, scope);
    send_access_list(state, scope, scoped, sinks);
}

/// Where a list save writes: the request sequence for its read-back, and the
/// command stream.
struct AccessListSinks<'s, 'w, 'c> {
    /// The shared About Land request ids, for the parcel read-back.
    sequence: &'s mut LandSequence,
    /// The session command stream.
    commands: &'c mut MessageWriter<'w, SlCommand>,
}

/// Fold one `ParcelAccessListReply` packet into the accumulated list, returning
/// whether it changed anything.
///
/// A parcel's allow / ban list is answered as **one or more** packets, each
/// carrying a slice of the entries, so a packet is a *union* rather than a
/// replacement. The reference accumulates the same way — `unpackAccessEntries`
/// does `(*list)[entry.mID] = entry;` into a map it never clears
/// (`llparcel.cpp`) — and it likewise ignores the wire `SequenceID`, which
/// `processParcelAccessListReply` reads into a local marked `//ignored`
/// (`llviewerparcelmgr.cpp`). The accumulator is emptied when the list is
/// *requested*, in [`request_tab_data`], not when a packet arrives.
///
/// Replacing per packet is what made banning one more resident on a list long
/// enough to span packets silently drop every entry outside the last packet:
/// [`send_access_list`] then uploads the truncated list as the parcel's whole
/// list.
///
/// A repeated id updates its existing entry in place, mirroring the reference's
/// map insert; arrival order is otherwise preserved.
fn merge_access_reply(existing: &mut Vec<ParcelAccessEntry>, reply: &[ParcelAccessEntry]) -> bool {
    let mut changed = false;
    for entry in reply {
        if let Some(held) = existing.iter_mut().find(|held| held.id == entry.id) {
            if *held != *entry {
                *held = *entry;
                changed = true;
            }
        } else {
            existing.push(*entry);
            changed = true;
        }
    }
    changed
}

/// Bump the revision of the given access list, so its table view rebuilds.
const fn bump_access_revision(state: &mut AboutLandState, scope: AccessScope) {
    match scope {
        AccessScope::Allow => state.allow_revision = state.allow_revision.wrapping_add(1),
        AccessScope::Ban => state.ban_revision = state.ban_revision.wrapping_add(1),
    }
}

/// Send the current allow / ban list for `scope` to the grid, then read the
/// parcel back.
///
/// The read-back is for the parcel's flags. OpenSim switches
/// `USE_ACCESS_LIST` / `USE_BAN_LIST` on when a non-empty list is saved and
/// off when it is emptied (`LandObject.UpdateAccessList`), answers the update
/// with nothing and pushes no parcel (`parcel-access-list`,
/// `book/src/gridspec/land.md` § The lists). Without the read, the Access
/// tab's boxes kept the old flag and the next **Apply** on any tab re-asserted
/// it — re-opening a parcel the list had just closed.
///
/// Addressed by a point inside the parcel, since OpenSim ignores
/// `ParcelPropertiesRequestByID`; its handlers for the two messages are
/// synchronous, so the read is answered after the list is applied. The reply
/// carries a fresh sequence id that no window awaits, so it reaches the window
/// as a record of its bound parcel and merges like any push
/// ([`AboutLandState::merge_parcel`]). On Second Life it is a harmless re-read.
fn send_access_list(
    state: &AboutLandState,
    scope: AccessScope,
    scoped: ScopedParcelId,
    sinks: AccessListSinks<'_, '_, '_>,
) {
    let AccessListSinks { sequence, commands } = sinks;
    let entries = match scope {
        AccessScope::Allow => state.access_allow.clone(),
        AccessScope::Ban => state.access_ban.clone(),
    };
    commands.write(SlCommand(Command::UpdateParcelAccessList {
        local_id: scoped,
        scope: scope.wire(),
        entries,
    }));
    let Some((x, y)) = state.parcel.as_ref().and_then(ParcelInfo::point_inside) else {
        return;
    };
    commands.write(SlCommand(Command::RequestParcelProperties {
        west: x,
        south: y,
        east: x,
        north: y,
        sequence_id: sequence.next(),
        snap_selection: false,
    }));
}

// ---------------------------------------------------------------------------
// Value formatting.
// ---------------------------------------------------------------------------

/// The Fluent keys for the search-category combo, by [`ParcelCategory`] code.
const CATEGORY_KEYS: &[&str] = &[
    "about-land-cat-none",
    "about-land-cat-linden",
    "about-land-cat-residential",
    "about-land-cat-commercial",
    "about-land-cat-industrial",
    "about-land-cat-park",
    "about-land-cat-other",
    "about-land-cat-adult",
];

/// The Fluent keys for the teleport-routing combo (`LandingType` 0/1/2).
const ROUTING_KEYS: &[&str] = &[
    "about-land-routing-blocked",
    "about-land-routing-landing",
    "about-land-routing-anywhere",
];

/// The land-type display text for a region product type.
fn product_text(product: Option<ProductType>, translator: &Translator) -> String {
    translator.get(product_key(product))
}

/// The Fluent key naming a region product type.
const fn product_key(product: Option<ProductType>) -> &'static str {
    match product {
        Some(ProductType::FullRegion) => "about-land-product-full",
        Some(ProductType::Homestead) => "about-land-product-homestead",
        Some(ProductType::Openspace) => "about-land-product-openspace",
        _unknown => "about-land-product-unknown",
    }
}

/// The content-rating display text for a maturity.
fn maturity_text(maturity: Option<Maturity>, translator: &Translator) -> String {
    translator.get(maturity_key(maturity))
}

/// The Fluent key naming a maturity rating.
const fn maturity_key(maturity: Option<Maturity>) -> &'static str {
    match maturity {
        Some(Maturity::Pg) => "about-land-rating-pg",
        Some(Maturity::Mature) => "about-land-rating-mature",
        Some(Maturity::Adult) => "about-land-rating-adult",
        _unknown => "about-land-rating-unknown",
    }
}

/// The sale-state display text.
fn sale_text(parcel: &ParcelInfo, translator: &Translator) -> String {
    match &parcel.sale_price {
        Some(price) => translator.format(
            "about-land-sale-price",
            &TransArgs::new()
                .int("price", price_amount(price))
                .int("persqm", per_square_metre(price, parcel.area.0)),
        ),
        None => translator.get("about-land-not-for-sale"),
    }
}

/// A sale price's L$ amount as a signed integer.
fn price_amount(price: &LindenAmount) -> i64 {
    i64::try_from(price.0).unwrap_or(i64::MAX)
}

/// The per-square-metre L$ rate for a `price` over `area` m² (0 for zero area).
fn per_square_metre(price: &LindenAmount, area: u32) -> i64 {
    price_amount(price)
        .checked_div(i64::from(area))
        .unwrap_or(0)
}

/// Format a dwell (traffic) value with one decimal place.
fn format_dwell(dwell: f32) -> String {
    format!("{dwell:.1}")
}

/// The media-size display text, or "(none)".
fn media_size_text(media: Option<&ParcelMediaUpdateInfo>, translator: &Translator) -> String {
    match media {
        Some(media) => match (media.media_width, media.media_height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w} × {h}"),
            _auto => translator.get("about-land-media-auto-size"),
        },
        None => translator.get("about-land-none"),
    }
}

/// The covenant body text.
fn covenant_body(
    covenant: Option<&EstateCovenant>,
    text: Option<&str>,
    translator: &Translator,
) -> String {
    if let Some(text) = text {
        if text.trim().is_empty() {
            translator.get("about-land-covenant-none")
        } else {
            text.to_owned()
        }
    } else if covenant.is_some_and(|c| c.covenant_id.is_none()) {
        translator.get("about-land-covenant-none")
    } else if covenant.is_some() {
        translator.get("about-land-covenant-loading")
    } else {
        translator.get("about-land-loading")
    }
}

/// The resale-clause text.
fn resale_text(flags: Option<RegionFlags>, translator: &Translator) -> String {
    let key = match flags {
        Some(flags) if flags.contains(RegionFlags::BLOCK_LAND_RESELL) => {
            "about-land-resale-blocked"
        }
        Some(_flags) => "about-land-resale-allowed",
        None => "about-land-loading",
    };
    translator.get(key)
}

/// The subdivide-clause text.
fn subdivide_text(flags: Option<RegionFlags>, translator: &Translator) -> String {
    let key = match flags {
        Some(flags) if flags.contains(RegionFlags::ALLOW_PARCEL_CHANGES) => {
            "about-land-subdivide-allowed"
        }
        Some(_flags) => "about-land-subdivide-blocked",
        None => "about-land-loading",
    };
    translator.get(key)
}

/// The display label for an optional texture id.
fn texture_label(id: Option<TextureKey>) -> String {
    id.map_or_else(|| "(none)".to_owned(), |id| id.to_string())
}

/// A URL's string, or empty.
fn url_text(url: Option<&url::Url>) -> String {
    url.map(ToString::to_string).unwrap_or_default()
}

/// Parse a possibly-empty URL string (empty ⇒ `None`).
fn parse_url(value: String) -> Option<url::Url> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        url::Url::parse(trimmed).ok()
    }
}

/// Format a region-local landing point coordinate.
fn coord_text(coord: &RegionCoordinates) -> String {
    format!("{:.0}, {:.0}, {:.0}", coord.x(), coord.y(), coord.z())
}

/// An access entry's expiry display: "Always" for `0`, else the date.
fn expiry_text(time: i32, translator: &Translator) -> String {
    expiry_date(time).unwrap_or_else(|| translator.get("about-land-always"))
}

/// The date an access entry expires on, or `None` for an entry that never does
/// (the wire's `0`).
fn expiry_date(time: i32) -> Option<String> {
    (time != 0).then(|| format_unix_date(i64::from(time)))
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

/// A translated section label on its own line, returning it.
fn spawn_section_label(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Text::default(),
            Translated::new(label_key),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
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

/// A translated label in `color`.
fn spawn_key_label(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    color: Color,
    font_size: f32,
) {
    commands.spawn((
        Text::default(),
        Translated::new(key),
        UiFont::Sans.at(font_size),
        text_role(color),
        Pickable::IGNORE,
        ChildOf(parent),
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

/// An always-disabled read-only value node (greyed to read as non-editable).
fn spawn_disabled_value(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(DISABLED_COLOR),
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

/// What a single-line edit field is: its element id, what it accepts, how wide
/// it is, where it sits in the tab order and how much it holds.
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

/// A single-line edit field, gated on parcel ownership.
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
    commands.entity(field).insert(EditGate::Owner);
    field
}

/// An edit field with step arrows, gated on parcel ownership like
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
    commands.entity(field).insert(EditGate::Owner);
    field
}

/// What one arrow step of the pass price does — the reference `PriceSpin`: a
/// Linden dollar, within L$1–500.
const PASS_PRICE_STEP: SpinStep = SpinStep::new(1.0, 1.0, 500.0, 0);

/// What one arrow step of the pass duration does — the reference `HoursSpin`:
/// a quarter hour, within 0.01–24 hours.
const PASS_HOURS_STEP: SpinStep = SpinStep::new(0.25, 0.01, 24.0, 2);

/// A multi-line edit field, gated on parcel ownership.
fn spawn_multiline_field(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    visible_lines: f32,
    tab_index: i32,
    max_characters: usize,
    font_size: f32,
) -> Entity {
    let field = spawn_text_input(
        commands,
        parent,
        &TextInputSpec {
            font_size,
            visible_lines,
            tab_index,
            max_characters: Some(max_characters),
            ..TextInputSpec::new(element, TextInputKind::Multiline)
        },
    );
    commands.entity(field).insert(EditGate::Owner);
    field
}

/// A translated action button dispatching `action`. `write` tags it as a write
/// button (hidden when the agent cannot edit).
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: AboutLandAction,
    tab_index: i32,
    write: bool,
    font_size: f32,
) -> Entity {
    let button = spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("about-land-button:{label_key}"),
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
    commands.entity(button).observe(on_about_land_action);
    button
}

/// A translated button for one of the Objects / Options tabs' own actions,
/// with its own test id (`about-land-button:{id}`) — three Show buttons share a
/// caption. Neither a write button nor edit-gated: [`update_object_actions`]
/// greys it by what the action itself needs.
fn spawn_object_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    id: &str,
    action: AboutLandAction,
    font_size: f32,
) -> Entity {
    let button = spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(label_key), format!("about-land-button:{id}"))
            .compact()
            .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size)
            .label_class(TEXT_CLASS),
    )
    .button;
    commands
        .entity(button)
        .insert((action, InteractionDisabled))
        .observe(on_about_land_action);
    button
}

/// The shared Apply button for an editable tab.
fn spawn_apply_button(commands: &mut Commands, parent: Entity, tab_index: i32, font_size: f32) {
    let row_entity = spawn_row(commands, parent);
    spawn_action_button(
        commands,
        row_entity,
        "about-land-apply",
        AboutLandAction::Apply,
        tab_index,
        true,
        font_size,
    );
}

/// A checkbox: the shared widget, bound to one parcel fact. Editable checkboxes
/// carry [`EditGate::Owner`]; read-only ones carry [`EditGate::Never`], which
/// [`update_control_enable`] turns into the `InteractionDisabled` the skin greys
/// from.
///
/// The Fluent key doubles as the widget's element id, so every checkbox in the
/// window is addressable by its own name rather than sharing one.
fn spawn_check(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    kind: CheckKind,
    font_size: f32,
) {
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
    let gate = if kind.editable() {
        EditGate::Owner
    } else {
        EditGate::Never
    };
    commands
        .entity(checkbox.checkbox)
        .insert((AboutLandCheck { kind }, gate))
        .observe(on_about_land_check);
}

/// A combo on `parent` from translated option keys, gated on ownership.
fn spawn_options_combo(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    keys: &[&'static str],
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let labels: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
    let combo = spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element,
            labels: &labels,
            active: 0,
            tab_index,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(combo).insert(EditGate::Owner);
    combo
}

/// A texture-picker button showing the current id; returns the id value node.
fn spawn_texture_button(
    commands: &mut Commands,
    parent: Entity,
    action: AboutLandAction,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        // Empty: the caption is the retained id node the sync pass writes.
        ButtonSpec::bordered(
            UiLabel::literal(String::new()),
            format!("about-land-texture:{action:?}"),
        )
        .tab_index(tab_index)
        .compact()
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    );
    commands
        .entity(spawned.button)
        .insert((action, SwatchTexture { action }, WriteButton))
        .observe(on_about_land_action);
    spawned.label
}

/// A per-row access Remove button in a table's custom cell.
fn spawn_remove_button(
    commands: &mut Commands,
    cell: Entity,
    scope: AccessScope,
    row: Entity,
    font_size: f32,
) {
    let button = ui_spawn::spawn_button(
        commands,
        cell,
        ButtonSpec::bordered(
            UiLabel::key("about-land-remove"),
            "about-land-button:remove-access",
        )
        .compact()
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert(RemoveAccessButton { scope, row })
        .observe(on_remove_access);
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

/// Put a checkbox's tick where the parcel says it belongs.
///
/// The whole of the repaint now: `Checked` is what `.sk-checkbox:checked`
/// selects on, the greying follows the `InteractionDisabled`
/// [`update_control_enable`] maintains, and neither is a colour this window
/// writes. Idempotent — the marker is only moved when it disagrees, so a
/// per-frame refresh does not re-trigger the style engine.
fn set_check_marker(commands: &mut Commands, entity: Entity, is_ticked: bool, on: bool) {
    if on && !is_ticked {
        commands.entity(entity).insert(Checked);
    } else if !on && is_ticked {
        commands.entity(entity).remove::<Checked>();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AboutLandState, CheckKind, LandSequence, ParcelFlags, ParcelUpdate, TallyStatus,
        expiry_date, merge_access_reply,
    };
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_client_bevy::{ParcelAccessEntry, ParcelAccessFlags, Uuid};

    /// A ban-list entry for the nth synthetic agent.
    fn entry(n: u8) -> ParcelAccessEntry {
        ParcelAccessEntry {
            id: Uuid::from_bytes([n; 16]),
            time: 0,
            flags: ParcelAccessFlags::NONE,
        }
    }

    /// The ids of a list, in order.
    fn ids(list: &[ParcelAccessEntry]) -> Vec<Uuid> {
        list.iter().map(|entry| entry.id).collect()
    }

    /// An access entry's `0` time never expires; any other is a UTC date and
    /// time, a negative one (before 1970) included.
    #[test]
    fn an_access_entry_expires_on_its_date_or_never() {
        assert_eq!(expiry_date(0), None);
        assert_eq!(
            expiry_date(1_733_270_400).as_deref(),
            Some("2024-12-04 00:00")
        );
        assert_eq!(expiry_date(90).as_deref(), Some("1970-01-01 00:01"));
        assert_eq!(expiry_date(-60).as_deref(), Some("1969-12-31 23:59"));
    }

    /// **A tally that has not arrived never reads as "no objects".** The
    /// empty-parcel line is for an answer with nobody in it, and only for that.
    #[test]
    fn only_an_answer_says_the_parcel_is_empty() {
        for pending in [
            TallyStatus::Waiting,
            TallyStatus::Searching,
            TallyStatus::Unanswered,
        ] {
            for listed in [false, true] {
                assert_ne!(
                    pending.message_key(listed),
                    Some("about-land-owners-empty"),
                    "{pending:?} called the parcel empty"
                );
                assert!(
                    pending.message_key(listed).is_some(),
                    "{pending:?} said nothing"
                );
            }
        }
        assert_eq!(
            TallyStatus::Answered.message_key(false),
            Some("about-land-owners-empty")
        );
        assert_eq!(TallyStatus::Answered.message_key(true), None);
        assert_eq!(TallyStatus::NotAsked.message_key(false), None);
    }

    /// The regression this function exists for: one request is answered by
    /// several packets, and the later ones must not replace the earlier.
    #[test]
    fn successive_packets_union_rather_than_replace() {
        let mut list = Vec::new();
        assert!(merge_access_reply(&mut list, &[entry(1), entry(2)]));
        assert!(merge_access_reply(&mut list, &[entry(3)]));
        assert_eq!(ids(&list), vec![entry(1).id, entry(2).id, entry(3).id]);
    }

    /// A repeated id updates its entry in place — the reference's map insert —
    /// rather than appending a duplicate.
    #[test]
    fn a_repeated_id_updates_in_place() {
        let mut list = vec![entry(1)];
        let mut refreshed = entry(1);
        refreshed.time = 1_700_000_000;
        assert!(merge_access_reply(&mut list, &[refreshed]));
        // One entry, carrying the newer packet's payload.
        assert_eq!(list, vec![refreshed]);
    }

    /// Re-delivering an identical packet changes nothing, so the table view is
    /// not rebuilt for it.
    #[test]
    fn an_identical_packet_reports_no_change() {
        let mut list = Vec::new();
        assert!(merge_access_reply(&mut list, &[entry(1), entry(2)]));
        assert!(!merge_access_reply(&mut list, &[entry(1), entry(2)]));
        assert_eq!(ids(&list), vec![entry(1).id, entry(2).id]);
    }

    /// An empty list is answered with no entries (the sim's nil-agent sentinel
    /// is dropped in `sl-proto`), which must leave the accumulator alone.
    #[test]
    fn an_empty_packet_leaves_the_list_alone() {
        let mut list = vec![entry(1)];
        assert!(!merge_access_reply(&mut list, &[]));
        assert_eq!(ids(&list), vec![entry(1).id]);
    }

    /// A record arriving before the draft is seeded has no base to merge
    /// against, so it changes nothing and waits for `seed_draft`.
    #[test]
    fn a_record_before_the_draft_is_seeded_changes_nothing() {
        let mut state = AboutLandState::default();
        let fresh = ParcelUpdate {
            name: "Theirs".to_owned(),
            ..ParcelUpdate::default()
        };
        assert!(!state.merge_update(fresh));
        assert_eq!(state.draft, ParcelUpdate::default());
        assert!(
            state.seeded.is_none(),
            "an unseeded form must not adopt a base it never seeded from"
        );
    }

    /// The bug this floater was filed for: a record pushed because *somebody
    /// else* saved must reach the fields this resident has not edited, and must
    /// not touch the one they have.
    ///
    /// Without it **Apply** re-asserted all eighteen fields as they stood at
    /// open, reverting the other resident's change — and no grid can stop that,
    /// because a `ParcelPropertiesUpdate` carries the whole record and a
    /// simulator cannot tell a re-asserted field from an unchanged one.
    #[test]
    fn a_push_reaches_the_fields_this_resident_did_not_edit() {
        let opened = ParcelUpdate {
            name: "Before".to_owned(),
            description: "As opened".to_owned(),
            ..ParcelUpdate::default()
        };
        let mut state = AboutLandState {
            draft: opened.clone(),
            seeded: Some(opened),
            ..AboutLandState::default()
        };
        // This resident retitled the parcel but has not applied it yet.
        state.draft.name = "Mine".to_owned();

        assert!(state.merge_update(ParcelUpdate {
            name: "Before".to_owned(),
            description: "Theirs".to_owned(),
            ..ParcelUpdate::default()
        }));
        assert_eq!(state.draft.name, "Mine");
        assert_eq!(
            state.draft.description, "Theirs",
            "an Apply now carries their change forward instead of reverting it"
        );
    }

    /// The flags merge per checkbox: the access-list bit OpenSim flips when a
    /// list is saved reaches the Access tab's box even while this resident has
    /// another box ticked and not yet applied — and that tick survives.
    #[test]
    fn a_flipped_list_flag_reaches_the_form_beside_a_pending_tick() {
        let opened = ParcelUpdate {
            parcel_flags: ParcelFlags::ALLOW_FLY,
            ..ParcelUpdate::default()
        };
        let mut state = AboutLandState {
            draft: opened.clone(),
            seeded: Some(opened),
            ..AboutLandState::default()
        };
        state.draft.parcel_flags = state.draft.parcel_flags.union(ParcelFlags::DENY_ANONYMOUS);

        assert!(state.merge_update(ParcelUpdate {
            parcel_flags: ParcelFlags::ALLOW_FLY.union(ParcelFlags::USE_ACCESS_LIST),
            ..ParcelUpdate::default()
        }));
        assert_eq!(
            state.draft.parcel_flags,
            ParcelFlags::ALLOW_FLY
                .union(ParcelFlags::DENY_ANONYMOUS)
                .union(ParcelFlags::USE_ACCESS_LIST),
            "the grid's list flag and this resident's tick both stand"
        );
        assert!(!CheckKind::FlagInverted(ParcelFlags::USE_ACCESS_LIST).checked(&state));
    }

    /// About Land's request ids never meet the grid's own pushes: Second Life
    /// numbers those 0, 1, 2, … for the session, so an id of ours in that range
    /// would let a parcel crossing answer a window's question.
    #[test]
    fn request_ids_stay_clear_of_the_grids_pushes() {
        let mut sequence = LandSequence::default();
        let ids: Vec<i32> = std::iter::repeat_with(|| sequence.next())
            .take(1000)
            .collect();
        assert!(ids.iter().all(|id| *id < 0), "an id met the push range");
        assert!(
            ids.windows(2).all(|pair| pair.first() > pair.last()),
            "the ids repeat or do not count down"
        );
    }

    /// Merging advances the base, so the floater settles instead of re-applying
    /// the same record forever — and the echo the region pushes after the
    /// floater's own **Apply** comes through this path too.
    #[test]
    fn merging_advances_the_base_so_a_repeat_is_not_a_change() {
        let opened = ParcelUpdate::default();
        let mut state = AboutLandState {
            draft: opened.clone(),
            seeded: Some(opened),
            ..AboutLandState::default()
        };
        let fresh = ParcelUpdate {
            description: "Theirs".to_owned(),
            ..ParcelUpdate::default()
        };
        assert!(state.merge_update(fresh.clone()));
        assert!(
            !state.merge_update(fresh),
            "the same record twice is one change"
        );
    }

    /// Because packets accumulate, the emptying happens at request time — so a
    /// second request cannot inherit entries the grid has since dropped.
    #[test]
    fn clearing_empties_both_lists_and_bumps_both_revisions() {
        let mut state = AboutLandState {
            access_allow: vec![entry(1)],
            access_ban: vec![entry(2)],
            ..AboutLandState::default()
        };
        let (allow, ban) = (state.allow_revision, state.ban_revision);
        state.clear_access_lists();
        assert!(state.access_allow.is_empty());
        assert!(state.access_ban.is_empty());
        assert_ne!(state.allow_revision, allow);
        assert_ne!(state.ban_revision, ban);
    }

    /// **One window per parcel** (`viewer-keyed-floater-audit`), and the one
    /// request the keying had to serialise.
    pub(super) mod instances {
        use super::super::{
            AboutLandAction, AboutLandConfirm, AboutLandDirty, AboutLandPlugin, AboutLandState,
            AboutLandSubject, AboutLandUi, AgentStanding, OWNER_TALLY_TIMEOUT_SECONDS, ObjectClass,
            OpenAboutLand, OwnerTallyQueue, OwnersView, ReturnRights, TallyStatus,
            choose_pass_buyers, follow_pass_buyers, parcel_key,
        };
        use crate::floater::{Floater, FloaterCommand, FloaterOp, FloaterPlugin};
        use crate::i18n::Translated;
        use crate::intents::GroupPicked;
        use crate::notifications::ShowNotification;
        use crate::social::GroupsModel;
        use crate::ui::UiRoot;
        use crate::ui_table::TableState;
        use crate::world_api::{AgentRegionPosition, AvatarState};
        use bevy::ecs::change_detection::Tick;
        use bevy::prelude::*;
        use pretty_assertions::{assert_eq, assert_ne};
        use sl_client_bevy::{
            AgentKey, CircuitId, Command, GroupKey, OwnerKey, ParcelObjectOwner,
            ParcelObjectOwnersPart, RegionHandle, RegionLocalParcelId, ScopedParcelId,
            SlAgentParcel, SlCommand, SlEvent, SlIdentity, SlSessionEvent, Uuid,
        };
        use sl_client_bevy::{
            Direction, GridCoordinates, LandArea, LandingType, LindenAmount, Maturity,
            ParcelCategory, ParcelFlags, ParcelInfo, ParcelRequestResult, ParcelReturnType,
            ParcelStatus, ProductType, RegionCoordinates, RegionFlags, RegionIdentity,
            RegionTerrainComposition, SlCurrentRegion, SlRegionIdentity,
        };
        use sl_viewer_social::AgentGodLevel;

        /// A boxed error so tests use `?` rather than the disallowed
        /// `unwrap` / `expect`.
        type TestError = Box<dyn core::error::Error>;

        /// The circuit every test's identity is on.
        const fn circuit() -> CircuitId {
            CircuitId::new(1)
        }

        /// An app with the floater manager, this module's plugin, and the world
        /// facts its systems read — no grid, no window.
        fn land_app() -> App {
            let mut app = App::new();
            let identity = SlIdentity {
                agent_id: Some(AgentKey::from(Uuid::from_u128(0xA9))),
                circuit_id: Some(circuit()),
                ..SlIdentity::default()
            };
            app.add_message::<SlCommand>()
                .add_message::<SlEvent>()
                .add_message::<crate::ui_combo::ComboChanged>()
                .add_message::<crate::intents::OpenTexturePicker>()
                .add_message::<crate::intents::TexturePicked>()
                .add_message::<crate::intents::OpenAvatarPicker>()
                .add_message::<crate::intents::AvatarPicked>()
                .add_message::<crate::intents::OpenGroupPicker>()
                .add_message::<crate::intents::GroupPicked>()
                .insert_resource(identity)
                .init_resource::<AvatarState>()
                .init_resource::<GroupsModel>()
                .init_resource::<SlAgentParcel>()
                .init_resource::<AgentRegionPosition>()
                .init_resource::<Time>()
                .init_resource::<UiScale>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<bevy::input_focus::InputFocus>()
                .add_plugins((FloaterPlugin, AboutLandPlugin));
            crate::i18n::install_untranslated(&mut app);
            let root = app.world_mut().spawn(Node::default()).id();
            app.insert_resource(UiRoot(root));
            app.update();
            app
        }

        /// Open About Land on a region-local parcel id, the way the top bar and
        /// the World menu do.
        fn open(app: &mut App, local_id: i32) {
            app.world_mut().write_message(OpenAboutLand {
                subject: AboutLandSubject::CurrentParcel(RegionLocalParcelId(local_id)),
                read_only: false,
            });
            app.update();
        }

        /// Every live About Land window.
        fn windows(app: &mut App) -> Vec<Entity> {
            app.world_mut()
                .query_filtered::<Entity, With<AboutLandState>>()
                .iter(app.world())
                .collect()
        }

        /// When one window's object-owners view was last written.
        ///
        /// The rebuild this task is about is invisible in the rows — they come
        /// out the same — so what is asserted is that the view was not written
        /// at all. Writing it is what re-binds every row's text.
        fn owners_written(app: &App, window: Entity) -> Option<Tick> {
            app.world()
                .entity(window)
                .get_ref::<OwnersView>()
                .map(|view| view.last_changed())
        }

        /// **The audit's case.** A crowded region writes `AvatarState` many
        /// times a second, and most names that resolve belong to somebody this
        /// parcel's owner table has never heard of. Neither may rebuild it.
        ///
        /// Both gates are exercised here: the first step moves the resource
        /// without moving a name, the second moves a name that is not in the
        /// list, and only the third — the listed owner's own name — is allowed
        /// through.
        #[test]
        fn only_a_name_this_table_shows_rebuilds_it() -> Result<(), TestError> {
            let owner = AgentKey::from(Uuid::from_u128(0x0e));
            let stranger = AgentKey::from(Uuid::from_u128(0x5a));
            let mut app = land_app();
            open(&mut app, 7);
            let window = *windows(&mut app).first().ok_or("no window opened")?;

            // One owner on the parcel, whose name has not resolved yet.
            {
                let mut state = app
                    .world_mut()
                    .get_mut::<AboutLandState>(window)
                    .ok_or("the window has no state")?;
                state.owners = vec![ParcelObjectOwner {
                    owner: OwnerKey::Agent(owner),
                    count: 3,
                    online_status: false,
                    most_recent: None,
                }];
                state.owners_revision = state.owners_revision.wrapping_add(1);
            }
            app.update();
            let built = owners_written(&app, window).ok_or("the window has no owners view")?;
            assert_eq!(
                app.world()
                    .get::<OwnersView>(window)
                    .map(|view| view.rows.len()),
                Some(1),
                "the tally never reached the table"
            );

            // An avatar walks into view: `AvatarState` is written, no name resolves.
            let _previous = app
                .world_mut()
                .resource_mut::<AvatarState>()
                .coarse_region
                .insert(stranger, RegionHandle::new(1));
            app.update();
            assert_eq!(
                owners_written(&app, window),
                Some(built),
                "an avatar moving into view rebuilt the owner table"
            );

            // A name resolves — for somebody who owns nothing on this parcel.
            app.world_mut()
                .resource_mut::<AvatarState>()
                .note_legacy_name(stranger, "Nobody Here");
            app.update();
            assert_eq!(
                owners_written(&app, window),
                Some(built),
                "a stranger's name rebuilt the owner table"
            );

            // The listed owner's own name resolves, and must land.
            app.world_mut()
                .resource_mut::<AvatarState>()
                .note_legacy_name(owner, "Parcel Owner");
            app.update();
            assert_ne!(
                owners_written(&app, window),
                Some(built),
                "the owner's own name never reached the table"
            );
            assert_eq!(
                app.world()
                    .get::<OwnersView>(window)
                    .and_then(|view| view.rows.first().map(|row| row.name.clone())),
                Some("Parcel Owner".to_owned())
            );
            Ok(())
        }

        /// Two parcels are two windows, each keyed by its own scoped id.
        #[test]
        fn two_parcels_open_two_windows() -> Result<(), TestError> {
            let mut app = land_app();
            open(&mut app, 7);
            open(&mut app, 9);

            let open_windows = windows(&mut app);
            assert_eq!(
                open_windows.len(),
                2,
                "the second parcel reused the first window"
            );
            let world = app.world();
            let keys: Vec<Option<&crate::floater::FloaterKey>> = open_windows
                .iter()
                .map(|window| world.get::<Floater>(*window).and_then(Floater::key))
                .collect();
            for local_id in [7_i32, 9] {
                let key = parcel_key(ScopedParcelId::new(
                    circuit(),
                    RegionLocalParcelId(local_id),
                ));
                assert!(keys.contains(&Some(&key)), "no window keyed by {local_id}");
            }
            Ok(())
        }

        /// Re-opening a parcel raises its window instead of making a second.
        #[test]
        fn reopening_a_parcel_reuses_its_window() -> Result<(), TestError> {
            let mut app = land_app();
            open(&mut app, 7);
            open(&mut app, 7);
            assert_eq!(windows(&mut app).len(), 1);
            Ok(())
        }

        /// Closing one parcel's window leaves the other open.
        #[test]
        fn closing_one_parcel_leaves_the_other() -> Result<(), TestError> {
            let mut app = land_app();
            open(&mut app, 7);
            open(&mut app, 9);
            let target = *windows(&mut app).first().ok_or("no window opened")?;

            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: target,
                    op: FloaterOp::Close,
                });
            app.update();

            let left = windows(&mut app);
            assert_eq!(left.len(), 1);
            assert!(!left.contains(&target));
            Ok(())
        }

        /// A bare window bound to `local_id`, the shape the ingest pass takes a
        /// tally into — no content, so the status line is not in play.
        fn tally_window(app: &mut App, local_id: i32) -> Entity {
            app.world_mut()
                .spawn((
                    AboutLandState {
                        target: Some(RegionLocalParcelId(local_id)),
                        ..AboutLandState::default()
                    },
                    AboutLandDirty::default(),
                ))
                .id()
        }

        /// Queue `window`'s tally request for a parcel on `on`.
        fn ask(app: &mut App, window: Entity, on: CircuitId, local_id: i32) {
            app.world_mut().resource_mut::<OwnerTallyQueue>().ask(
                window,
                ScopedParcelId::new(on, RegionLocalParcelId(local_id)),
            );
        }

        /// How many tally requests the last update sent.
        fn tally_requests(app: &App) -> usize {
            app.world()
                .resource::<Messages<SlCommand>>()
                .iter_current_update_messages()
                .filter(|command| matches!(command.0, Command::RequestParcelObjectOwners { .. }))
                .count()
        }

        /// Deliver one tally reply on `on`, then run a frame.
        fn reply(
            app: &mut App,
            on: CircuitId,
            part: ParcelObjectOwnersPart,
            owners: &[ParcelObjectOwner],
        ) {
            app.world_mut()
                .write_message(SlEvent(SlSessionEvent::ParcelObjectOwners {
                    circuit: on,
                    part,
                    owners: owners.to_vec(),
                }));
            app.update();
        }

        /// A resident owning `count` objects.
        fn owner(n: u128, count: i32) -> ParcelObjectOwner {
            ParcelObjectOwner {
                owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(n))),
                count,
                online_status: false,
                most_recent: None,
            }
        }

        /// One window's tally and where it stands.
        fn tally_of(
            app: &App,
            window: Entity,
        ) -> Result<(Vec<(OwnerKey, i32)>, TallyStatus), TestError> {
            let state = app
                .world()
                .get::<AboutLandState>(window)
                .ok_or("the window has no state")?;
            Ok((
                state
                    .owners
                    .iter()
                    .map(|row| (row.owner, row.count))
                    .collect(),
                state.tally,
            ))
        }

        /// Run the clock past a turn's deadline, then a frame.
        fn outlast_the_turn(app: &mut App) {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(core::time::Duration::from_secs_f64(
                    OWNER_TALLY_TIMEOUT_SECONDS + 1.0,
                ));
            app.update();
        }

        /// **One object-owner tally is outstanding per region.** The reply
        /// carries nothing but the owners — no parcel, no sequence id — so a
        /// second request in flight on one circuit would let one window take
        /// the other's tally. The one kept waiting says so, rather than showing
        /// an empty table that reads as "no objects".
        #[test]
        fn one_tally_is_outstanding_per_region() -> Result<(), TestError> {
            let mut app = land_app();
            let first = tally_window(&mut app, 7);
            let second = tally_window(&mut app, 9);
            ask(&mut app, first, circuit(), 7);
            ask(&mut app, second, circuit(), 9);
            app.update();

            assert_eq!(
                tally_requests(&app),
                1,
                "both windows asked for a tally at once"
            );
            let tallies = app.world().resource::<OwnerTallyQueue>();
            assert!(
                tallies.owns_reply(first, circuit()),
                "the reply is nobody's, or wrong"
            );
            assert!(!tallies.owns_reply(second, circuit()));
            assert_eq!(tally_of(&app, first)?.1, TallyStatus::Searching);
            // `ask` alone does not say Waiting; the open path does, and the
            // queue must not have promoted the second window past it.
            assert_ne!(tally_of(&app, second)?.1, TallyStatus::Searching);
            Ok(())
        }

        /// Windows on two regions ask at once: each circuit has its own question
        /// outstanding, and a reply goes only to the window that asked on the
        /// circuit it came in on.
        #[test]
        fn windows_on_two_regions_ask_at_once() -> Result<(), TestError> {
            let neighbour = CircuitId::new(2);
            let mut app = land_app();
            let here = tally_window(&mut app, 7);
            let there = tally_window(&mut app, 7);
            ask(&mut app, here, circuit(), 7);
            ask(&mut app, there, neighbour, 7);
            app.update();
            assert_eq!(
                tally_requests(&app),
                2,
                "a busy region held up another region's tally"
            );

            reply(
                &mut app,
                neighbour,
                ParcelObjectOwnersPart::Packet,
                &[owner(0x0e, 4)],
            );
            assert!(
                tally_of(&app, here)?.0.is_empty(),
                "a neighbour's tally landed here"
            );
            assert_eq!(
                tally_of(&app, there)?,
                (vec![(owner(0x0e, 4).owner, 4)], TallyStatus::Answered)
            );
            Ok(())
        }

        /// A window that closes releases its turn, so the next one asks.
        #[test]
        fn a_closed_window_releases_the_tally_turn() -> Result<(), TestError> {
            let mut app = land_app();
            let first = tally_window(&mut app, 7);
            let second = tally_window(&mut app, 9);
            ask(&mut app, first, circuit(), 7);
            ask(&mut app, second, circuit(), 9);
            app.update();
            app.world_mut().entity_mut(first).despawn();
            app.update();

            let tallies = app.world().resource::<OwnerTallyQueue>();
            assert!(
                tallies.owns_reply(second, circuit()),
                "the second window never got its turn"
            );
            Ok(())
        }

        /// **A tally split over packets is kept whole.** A simulator answering
        /// by packet may spread a long tally over several, and each one used to
        /// replace the last — so a parcel with many owners showed only the
        /// final packet's. A packet delivered twice must not count anyone twice.
        #[test]
        fn a_tally_split_over_packets_is_kept_whole() -> Result<(), TestError> {
            let mut app = land_app();
            let window = tally_window(&mut app, 7);
            ask(&mut app, window, circuit(), 7);
            app.update();

            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Packet,
                &[owner(1, 3), owner(2, 1)],
            );
            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Packet,
                &[owner(3, 8)],
            );
            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Packet,
                &[owner(3, 8)],
            );

            let (rows, status) = tally_of(&app, window)?;
            assert_eq!(
                rows,
                vec![
                    (owner(1, 0).owner, 3),
                    (owner(2, 0).owner, 1),
                    (owner(3, 0).owner, 8),
                ]
            );
            assert_eq!(status, TallyStatus::Answered);
            Ok(())
        }

        /// A reply by packet does not end the turn: it cannot say it was the
        /// last, and a straggler handed to the next window would be a
        /// neighbour's owner in its table. The next window asks at the deadline.
        #[test]
        fn a_packet_reply_holds_the_turn_until_the_deadline() -> Result<(), TestError> {
            let mut app = land_app();
            let first = tally_window(&mut app, 7);
            let second = tally_window(&mut app, 9);
            ask(&mut app, first, circuit(), 7);
            ask(&mut app, second, circuit(), 9);
            app.update();

            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Packet,
                &[owner(1, 3)],
            );
            app.update();
            assert_eq!(tally_requests(&app), 0, "a packet ended the turn");
            assert!(
                app.world()
                    .resource::<OwnerTallyQueue>()
                    .owns_reply(first, circuit())
            );

            outlast_the_turn(&mut app);
            assert_eq!(tally_requests(&app), 1);
            assert!(
                app.world()
                    .resource::<OwnerTallyQueue>()
                    .owns_reply(second, circuit())
            );
            assert_eq!(
                tally_of(&app, first)?.1,
                TallyStatus::Answered,
                "an answered window that ran out its turn is still answered"
            );
            Ok(())
        }

        /// The event-queue form is the whole tally in one document, so it ends
        /// the turn at once — the next window on the region asks in the same
        /// frame instead of waiting out the deadline.
        #[test]
        fn a_whole_reply_ends_the_turn_at_once() -> Result<(), TestError> {
            let mut app = land_app();
            let first = tally_window(&mut app, 7);
            let second = tally_window(&mut app, 9);
            ask(&mut app, first, circuit(), 7);
            ask(&mut app, second, circuit(), 9);
            app.update();

            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Complete,
                &[owner(1, 3)],
            );
            assert_eq!(
                tally_requests(&app),
                1,
                "the whole reply did not release the turn"
            );
            assert!(
                app.world()
                    .resource::<OwnerTallyQueue>()
                    .owns_reply(second, circuit())
            );
            assert_eq!(tally_of(&app, first)?.0, vec![(owner(1, 0).owner, 3)]);
            assert_eq!(tally_of(&app, second)?.1, TallyStatus::Searching);
            Ok(())
        }

        /// A turn that runs out with nothing heard says so: the region refused
        /// or ignored the request, which is not the same as a parcel with no
        /// objects.
        #[test]
        fn an_unanswered_tally_says_so() -> Result<(), TestError> {
            let mut app = land_app();
            let window = tally_window(&mut app, 7);
            ask(&mut app, window, circuit(), 7);
            app.update();
            outlast_the_turn(&mut app);
            assert_eq!(
                tally_of(&app, window)?,
                (Vec::new(), TallyStatus::Unanswered)
            );
            Ok(())
        }

        /// A refresh starts from nothing once its request goes out, so an owner
        /// who has since cleared their objects off the parcel drops out of the
        /// table rather than lingering from the last tally.
        #[test]
        fn a_refresh_starts_the_tally_from_nothing() -> Result<(), TestError> {
            let mut app = land_app();
            let window = tally_window(&mut app, 7);
            ask(&mut app, window, circuit(), 7);
            app.update();
            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Complete,
                &[owner(1, 3)],
            );

            ask(&mut app, window, circuit(), 7);
            app.update();
            assert_eq!(tally_requests(&app), 1);
            assert_eq!(
                tally_of(&app, window)?,
                (Vec::new(), TallyStatus::Searching)
            );
            reply(
                &mut app,
                circuit(),
                ParcelObjectOwnersPart::Complete,
                &[owner(2, 5)],
            );
            assert_eq!(tally_of(&app, window)?.0, vec![(owner(2, 0).owner, 5)]);
            Ok(())
        }

        /// A real window's status line follows its tally: written when what it
        /// says changes, and a line at all only while there is something the
        /// table cannot say.
        #[test]
        fn the_status_line_follows_the_tally() -> Result<(), TestError> {
            let mut app = land_app();
            open(&mut app, 7);
            let window = *windows(&mut app).first().ok_or("no window opened")?;
            let node = app
                .world()
                .get::<AboutLandUi>(window)
                .and_then(|ui| ui.object_handles.owners_status)
                .ok_or("the Objects tab has no status line")?;

            app.world_mut()
                .get_mut::<AboutLandState>(window)
                .ok_or("the window has no state")?
                .tally = TallyStatus::Searching;
            app.update();
            assert!(
                app.world().get::<Translated>(node).is_some(),
                "a pending tally said nothing"
            );

            {
                let mut state = app
                    .world_mut()
                    .get_mut::<AboutLandState>(window)
                    .ok_or("the window has no state")?;
                state.tally = TallyStatus::Answered;
                state.owners = vec![owner(1, 3)];
            }
            app.update();
            assert!(
                app.world().get::<Translated>(node).is_none(),
                "a tally the table shows kept a status line"
            );
            Ok(())
        }

        /// **The General tab has a group Set…**
        /// (`viewer-region-estate-group-picker`), and a parcel this resident
        /// cannot edit greys it rather than taking it away — a vanished button
        /// reads as a viewer without the feature, which is the wrong answer to
        /// "where do I set the group".
        #[test]
        fn the_group_set_button_exists_and_greys_rather_than_vanishing() -> Result<(), TestError> {
            let mut app = land_app();
            open(&mut app, 7);
            let window = *windows(&mut app).first().ok_or("no window opened")?;

            let set_group = app
                .world_mut()
                .query::<(Entity, &AboutLandAction)>()
                .iter(app.world())
                .find_map(|(entity, action)| {
                    matches!(action, AboutLandAction::SetGroup).then_some(entity)
                })
                .ok_or("the General tab has no group Set… button")?;

            // A parcel nobody here owns: the button stays, greyed.
            if let Some(mut state) = app.world_mut().get_mut::<AboutLandState>(window) {
                state.can_edit = false;
            }
            if let Some(mut dirty) = app.world_mut().get_mut::<AboutLandDirty>(window) {
                dirty.controls = true;
            }
            app.update();
            app.update();

            assert_ne!(
                app.world().get::<Visibility>(set_group).copied(),
                Some(Visibility::Hidden),
                "the button hid itself instead of greying"
            );
            assert!(
                app.world()
                    .get::<bevy::ui::InteractionDisabled>(set_group)
                    .is_some(),
                "a shown button on a parcel this resident cannot edit must refuse input"
            );
            Ok(())
        }

        /// A group pick sets the parcel's group and posts it **at once** — the
        /// reference commits on the pick (`LLPanelLandGeneral::setGroup`), and
        /// the line the tab shows is the parcel's own, so only the grid's echo
        /// can move it.
        #[test]
        fn a_group_pick_commits_the_parcel_group() -> Result<(), TestError> {
            let mut app = land_app();
            open(&mut app, 7);
            let window = *windows(&mut app).first().ok_or("no window opened")?;
            if let Some(mut state) = app.world_mut().get_mut::<AboutLandState>(window) {
                state.can_edit = true;
            }
            app.update();
            let set_group = app
                .world_mut()
                .query::<(Entity, &AboutLandAction)>()
                .iter(app.world())
                .find_map(|(entity, action)| {
                    matches!(action, AboutLandAction::SetGroup).then_some(entity)
                })
                .ok_or("the General tab has no group Set… button")?;

            let chosen = GroupKey::from(Uuid::from_u128(0x00C0_FFEE));
            app.world_mut().write_message(GroupPicked {
                requester: set_group,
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
                    Command::UpdateParcel(update) if update.group_id == Some(chosen)
                )),
                "the pick posted no parcel update carrying the group: {posted:?}"
            );
            Ok(())
        }

        /// The test identity's agent.
        fn agent() -> AgentKey {
            AgentKey::from(Uuid::from_u128(0xA9))
        }

        /// A parcel the test agent leases, holding `other` objects of other
        /// residents, with a landing point.
        pub(crate) fn own_parcel(other: i32) -> ParcelInfo {
            ParcelInfo {
                sequence_id: 0,
                request_result: ParcelRequestResult::Single,
                snap_selection: false,
                self_count: 0,
                other_count: 0,
                public_count: 0,
                local_id: RegionLocalParcelId(7),
                owner: OwnerKey::Agent(agent()),
                group: None,
                auction_id: 0,
                claim_date: 0,
                claim_price: LindenAmount(0),
                rent_price: LindenAmount(0),
                aabb_min: RegionCoordinates::new(0.0, 0.0, 0.0),
                aabb_max: RegionCoordinates::new(64.0, 64.0, 0.0),
                area: LandArea(4096),
                bitmap: Vec::new(),
                status: ParcelStatus::Leased,
                category: ParcelCategory::None,
                max_prims: 1000,
                sim_wide_max_prims: 15_000,
                sim_wide_total_prims: 0,
                total_prims: other.saturating_add(2),
                owner_prims: 2,
                group_prims: 0,
                other_prims: other,
                selected_prims: 0,
                parcel_prim_bonus: 1.0,
                other_clean_time: 5,
                raw_parcel_flags: 0,
                sale_price: None,
                name: "Meadow".to_owned(),
                description: String::new(),
                music_url: None,
                media_url: None,
                media_id: None,
                media_auto_scale: false,
                auth_buyer_id: None,
                snapshot_id: None,
                pass_price: LindenAmount(0),
                pass_hours: 0.0,
                user_location: RegionCoordinates::new(30.0, 40.0, 25.0),
                user_look_at: Direction::new(1.0, 0.0, 0.0),
                landing_type: LandingType::Anywhere,
                region_push_override: false,
                region_deny_anonymous: false,
                region_deny_identified: false,
                region_deny_transacted: false,
                region_deny_age_unverified: false,
                region_allow_access_override: false,
                parcel_environment_version: -1,
                region_allow_environment_override: false,
                see_avs: None,
                any_av_sounds: None,
                group_av_sounds: None,
                media_data: None,
                media_sharing: None,
                obscure_moap: None,
            }
        }

        /// Open a window and bind `parcel` to it, as the grid's record does.
        fn bound_window(app: &mut App, parcel: ParcelInfo) -> Result<Entity, TestError> {
            open(app, parcel.local_id.0);
            let window = *windows(app).first().ok_or("no window opened")?;
            let identity = app.world().resource::<SlIdentity>().clone();
            app.world_mut()
                .get_mut::<AboutLandState>(window)
                .ok_or("the window has no state")?
                .bind(parcel, &identity);
            if let Some(mut dirty) = app.world_mut().get_mut::<AboutLandDirty>(window) {
                dirty.objects_values = true;
            }
            app.update();
            app.update();
            Ok(window)
        }

        /// The button of `action`.
        fn button(app: &mut App, action: AboutLandAction) -> Result<Entity, TestError> {
            app.world_mut()
                .query::<(Entity, &AboutLandAction)>()
                .iter(app.world())
                .find_map(|(entity, found)| (*found == action).then_some(entity))
                .ok_or_else(|| format!("no {action:?} button").into())
        }

        /// Whether `entity` refuses input.
        fn greyed(app: &App, entity: Entity) -> bool {
            app.world()
                .get::<bevy::ui::InteractionDisabled>(entity)
                .is_some()
        }

        /// A primary press on `entity`, then a frame.
        fn press(app: &mut App, entity: Entity) {
            app.world_mut().trigger(PointerPress {
                entity,
                pointer: bevy::picking::events::Pointer::new(
                    bevy::picking::pointer::PointerId::Mouse,
                    bevy::picking::pointer::Location {
                        target: bevy::camera::NormalizedRenderTarget::None {
                            width: 800,
                            height: 600,
                        },
                        position: Vec2::ZERO,
                    },
                ),
                button: PointerButton::Primary,
                hit: bevy::picking::backend::HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
                count: 1,
            });
            app.update();
        }

        /// The commands sent since the last drain.
        fn sent(app: &mut App) -> Vec<Command> {
            app.world_mut()
                .resource_mut::<Messages<SlCommand>>()
                .drain()
                .map(|command| command.0)
                .collect()
        }

        /// The commands sent since the last drain, as their debug text —
        /// `Command` has no `PartialEq`.
        fn sent_text(app: &mut App) -> Vec<String> {
            texts_of(&sent(app))
        }

        /// `commands` as their debug text.
        fn texts_of(commands: &[Command]) -> Vec<String> {
            commands
                .iter()
                .map(|command| format!("{command:?}"))
                .collect()
        }

        /// The notifications raised since the last drain, as name and args.
        fn raised(app: &mut App) -> Vec<(&'static str, Vec<(String, String)>)> {
            app.world_mut()
                .resource_mut::<Messages<ShowNotification>>()
                .drain()
                .map(|raise| (raise.template, raise.args.pairs().to_vec()))
                .collect()
        }

        /// **Return… on others' objects** highlights them and asks first: the
        /// reference's `ParcelSelectObjects` then the self-owned confirmation
        /// with the count, and only the answer sends the return.
        #[test]
        fn returning_others_objects_highlights_them_and_asks_first() -> Result<(), TestError> {
            let mut app = land_app();
            let _window = bound_window(&mut app, own_parcel(3))?;
            let return_other =
                button(&mut app, AboutLandAction::ReturnObjects(ObjectClass::Other))?;
            assert!(!greyed(&app, return_other), "the owner's Return… is greyed");
            let _stale = sent(&mut app);

            press(&mut app, return_other);
            let scoped = ScopedParcelId::new(circuit(), RegionLocalParcelId(7));
            assert_eq!(
                sent_text(&mut app),
                texts_of(&[Command::SelectParcelObjects {
                    local_id: scoped,
                    return_type: ParcelReturnType::OTHER,
                    owner_ids: Vec::new(),
                }])
            );
            assert_eq!(
                raised(&mut app),
                vec![(
                    "ReturnObjectsNotOwnedBySelf",
                    vec![("N".to_owned(), "3".to_owned())]
                )]
            );
            let pending = app
                .world()
                .resource::<AboutLandConfirm>()
                .0
                .clone()
                .ok_or("nothing waits on the confirmation")?;
            assert_eq!(
                texts_of(&[pending.command]),
                texts_of(&[Command::ReturnParcelObjects {
                    local_id: scoped,
                    return_type: ParcelReturnType::OTHER,
                    owner_ids: Vec::new(),
                    task_ids: Vec::new(),
                }])
            );
            assert_eq!(pending.notice.template, "UnOwnedObjectsReturned");
            Ok(())
        }

        /// A class with nothing on the parcel greys its Show and Return…, and
        /// a parcel somebody else owns greys every object action.
        #[test]
        fn object_actions_grey_by_count_and_rights() -> Result<(), TestError> {
            let mut app = land_app();
            let window = bound_window(&mut app, own_parcel(0))?;
            let show_owner = button(&mut app, AboutLandAction::ShowObjects(ObjectClass::Owner))?;
            let show_other = button(&mut app, AboutLandAction::ShowObjects(ObjectClass::Other))?;
            assert!(!greyed(&app, show_owner));
            assert!(greyed(&app, show_other), "an empty class is open");

            let identity = app.world().resource::<SlIdentity>().clone();
            let someone_else = ParcelInfo {
                owner: OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0x0e))),
                ..own_parcel(3)
            };
            app.world_mut()
                .get_mut::<AboutLandState>(window)
                .ok_or("the window has no state")?
                .bind(someone_else, &identity);
            app.update();
            app.update();
            assert!(greyed(&app, show_owner), "a stranger's parcel is open");
            press(&mut app, show_owner);
            assert!(
                !sent(&mut app)
                    .iter()
                    .any(|command| matches!(command, Command::SelectParcelObjects { .. })),
                "a greyed Show still asked"
            );
            Ok(())
        }

        /// The rights follow the reference's `isParcelModifiableByAgent`: an
        /// agent's parcel only while leased, and nothing in read-only mode.
        #[test]
        fn return_rights_follow_the_parcel_owner() {
            let groups = GroupsModel::default();
            let mortal = AgentStanding::of(&groups, None);
            let god = AgentStanding::of(&groups, Some(&AgentGodLevel(200)));
            let state = |parcel: ParcelInfo, read_only: bool| AboutLandState {
                parcel: Some(parcel),
                read_only,
                ..AboutLandState::default()
            };
            let may = |parcel: ParcelInfo, read_only: bool, standing: AgentStanding<'_>| {
                ReturnRights::of(&state(parcel, read_only), Some(agent()), standing).any()
            };
            assert!(may(own_parcel(1), false, mortal));
            assert!(!may(own_parcel(1), true, mortal));
            let abandoned = ParcelInfo {
                status: ParcelStatus::Abandoned,
                ..own_parcel(1)
            };
            assert!(!may(abandoned.clone(), false, mortal));
            assert!(
                may(abandoned, false, god),
                "a god is refused land not leased"
            );
            let groups_land = ParcelInfo {
                owner: OwnerKey::Group(GroupKey::from(Uuid::from_u128(0x6))),
                ..own_parcel(1)
            };
            assert!(
                !may(groups_land.clone(), false, mortal),
                "a group's land without the power"
            );
            assert!(
                may(groups_land, false, god),
                "a god is refused a group's land"
            );
        }

        /// A pick in the owner list highlights that owner's objects, and
        /// Return objects… returns them, asking with the owner's name.
        #[test]
        fn a_listed_owner_is_highlighted_and_returned() -> Result<(), TestError> {
            let mut app = land_app();
            let window = bound_window(&mut app, own_parcel(3))?;
            let resident = AgentKey::from(Uuid::from_u128(0x0e));
            app.world_mut()
                .resource_mut::<AvatarState>()
                .note_legacy_name(resident, "Some Resident");
            {
                let mut state = app
                    .world_mut()
                    .get_mut::<AboutLandState>(window)
                    .ok_or("the window has no state")?;
                state.owners = vec![owner(0x0e, 3)];
                state.owners_revision = state.owners_revision.wrapping_add(1);
            }
            app.update();
            let return_listed = button(&mut app, AboutLandAction::ReturnListedOwner)?;
            assert!(
                greyed(&app, return_listed),
                "Return objects… open with no pick"
            );
            let table = app
                .world()
                .get::<AboutLandUi>(window)
                .and_then(|ui| ui.object_handles.owners_table)
                .ok_or("no owners table")?;
            let _stale = sent(&mut app);
            app.world_mut()
                .get_mut::<TableState>(table)
                .ok_or("the table has no state")?
                .set_selection(vec![0], Some(0));
            app.update();
            app.update();
            let scoped = ScopedParcelId::new(circuit(), RegionLocalParcelId(7));
            let select = Command::SelectParcelObjects {
                local_id: scoped,
                return_type: ParcelReturnType::LIST,
                owner_ids: vec![OwnerKey::Agent(resident)],
            };
            assert_eq!(
                sent_text(&mut app),
                texts_of(core::slice::from_ref(&select))
            );
            assert!(!greyed(&app, return_listed));

            let _earlier = raised(&mut app);
            press(&mut app, return_listed);
            assert_eq!(sent_text(&mut app), texts_of(&[select]));
            assert_eq!(
                raised(&mut app),
                vec![(
                    "ReturnObjectsOwnedByUser",
                    vec![
                        ("NAME".to_owned(), "Some Resident".to_owned()),
                        ("N".to_owned(), "3".to_owned())
                    ]
                )]
            );
            let pending = app
                .world()
                .resource::<AboutLandConfirm>()
                .0
                .clone()
                .ok_or("nothing waits on the confirmation")?;
            assert_eq!(pending.notice.template, "OtherObjectsReturned2");
            Ok(())
        }

        /// Teleport goes to the parcel's landing point in the agent's region.
        #[test]
        fn teleport_goes_to_the_landing_point() -> Result<(), TestError> {
            let mut app = land_app();
            app.world_mut().spawn((
                SlCurrentRegion,
                SlRegionIdentity(RegionIdentity {
                    sim_name: None,
                    region_id: Uuid::from_u128(0x2e),
                    region_handle: RegionHandle::new(42),
                    grid_coordinates: GridCoordinates::new(1000, 1000),
                    region_flags: RegionFlags::default(),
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
                }),
            ));
            let _window = bound_window(&mut app, own_parcel(0))?;
            let teleport = button(&mut app, AboutLandAction::TeleportToLanding)?;
            assert!(!greyed(&app, teleport));
            let _stale = sent(&mut app);
            press(&mut app, teleport);
            let teleports: Vec<Command> = sent(&mut app)
                .into_iter()
                .filter(|command| matches!(command, Command::Teleport { .. }))
                .collect();
            assert!(
                matches!(
                    teleports.as_slice(),
                    [Command::Teleport { region_handle, position, .. }]
                        if *region_handle == RegionHandle::new(42)
                            && *position == RegionCoordinates::new(30.0, 40.0, 25.0)
                ),
                "not one teleport to the landing point: {teleports:?}"
            );
            Ok(())
        }

        /// Selling passes to the group turns group access off, and ticking
        /// group access again puts the passes back to anyone — the reference's
        /// `onCommitAny` and `onCommitGroupCheck`.
        #[test]
        fn passes_to_the_group_trade_places_with_group_access() {
            let mut state = AboutLandState {
                can_edit: true,
                ..AboutLandState::default()
            };
            state.draft.parcel_flags = ParcelFlags::from_bits(
                ParcelFlags::USE_ACCESS_LIST.bits()
                    | ParcelFlags::USE_PASS_LIST.bits()
                    | ParcelFlags::USE_ACCESS_GROUP.bits(),
            );
            choose_pass_buyers(&mut state, true);
            assert!(state.pass_to_group);
            assert!(
                !state
                    .draft
                    .parcel_flags
                    .contains(ParcelFlags::USE_ACCESS_GROUP)
            );

            state.draft.parcel_flags = ParcelFlags::from_bits(
                state.draft.parcel_flags.bits() | ParcelFlags::USE_ACCESS_GROUP.bits(),
            );
            follow_pass_buyers(&mut state);
            assert!(!state.pass_to_group);

            // No passes sold: the choice is not taken.
            state.draft.parcel_flags = ParcelFlags::USE_ACCESS_LIST;
            choose_pass_buyers(&mut state, true);
            assert!(!state.pass_to_group);
        }

        /// The transaction button of `action`.
        fn transaction(
            app: &mut App,
            action: super::super::transactions::TransactionAction,
        ) -> Result<Entity, TestError> {
            app.world_mut()
                .query::<(Entity, &super::super::transactions::TransactionAction)>()
                .iter(app.world())
                .find_map(|(entity, found)| (*found == action).then_some(entity))
                .ok_or_else(|| format!("no {action:?} button").into())
        }

        /// Whether `entity` is laid out.
        fn displayed(app: &App, entity: Entity) -> bool {
            app.world()
                .get::<Node>(entity)
                .is_some_and(|node| node.display != Display::None)
        }

        /// Answer the confirmation `template` with OK.
        fn answer_ok(app: &mut App, template: &'static str) {
            let id = crate::notifications::NotificationManager::default().allocate_id();
            app.world_mut()
                .write_message(crate::notifications::NotificationResponse {
                    id,
                    template,
                    button: Some("OK".into()),
                    ignored: false,
                    input: None,
                });
            app.update();
        }

        /// The owner of a leased parcel is offered Sell Land… and Abandon
        /// Land… and not Buy Land…; Abandon asks first and only the answer
        /// releases the parcel.
        #[test]
        fn an_owner_abandons_after_the_warning() -> Result<(), TestError> {
            use super::super::transactions::TransactionAction;
            let mut app = land_app();
            let _window = bound_window(&mut app, own_parcel(0))?;
            let sell = transaction(&mut app, TransactionAction::Sell)?;
            let cancel = transaction(&mut app, TransactionAction::CancelSale)?;
            let buy = transaction(&mut app, TransactionAction::Buy)?;
            let release = transaction(&mut app, TransactionAction::Release)?;
            let reclaim = transaction(&mut app, TransactionAction::Reclaim)?;
            assert!(displayed(&app, sell) && !greyed(&app, sell));
            assert!(
                !displayed(&app, cancel),
                "Cancel Land Sale shows on no sale"
            );
            assert!(greyed(&app, buy), "the owner may buy its own land");
            assert!(displayed(&app, release) && !greyed(&app, release));
            assert!(
                !displayed(&app, reclaim),
                "Reclaim shows only to the region owner"
            );
            let _stale = sent(&mut app);
            let _raised = raised(&mut app);

            press(&mut app, release);
            assert_eq!(
                raised(&mut app),
                vec![(
                    "ReleaseLandWarning",
                    vec![("AREA".to_owned(), "4096".to_owned())]
                )]
            );
            assert!(sent(&mut app).is_empty(), "the warning was not waited for");
            answer_ok(&mut app, "ReleaseLandWarning");
            let scoped = ScopedParcelId::new(circuit(), RegionLocalParcelId(7));
            assert_eq!(
                sent_text(&mut app),
                texts_of(&[Command::ReleaseParcel { local_id: scoped }])
            );
            Ok(())
        }

        /// Cancel Land Sale shows on a parcel for sale and sends its record
        /// off sale at once.
        #[test]
        fn cancelling_a_sale_takes_the_parcel_off_sale() -> Result<(), TestError> {
            use super::super::transactions::TransactionAction;
            let mut app = land_app();
            let mut offered = own_parcel(0);
            offered.raw_parcel_flags = ParcelFlags::FOR_SALE.bits();
            offered.sale_price = Some(LindenAmount(800));
            let _window = bound_window(&mut app, offered)?;
            let sell = transaction(&mut app, TransactionAction::Sell)?;
            let cancel = transaction(&mut app, TransactionAction::CancelSale)?;
            assert!(
                !displayed(&app, sell),
                "Sell Land… shows on a parcel for sale"
            );
            assert!(displayed(&app, cancel) && !greyed(&app, cancel));
            let _stale = sent(&mut app);

            press(&mut app, cancel);
            let posted = sent(&mut app);
            let [Command::UpdateParcel(update)] = posted.as_slice() else {
                return Err(format!("expected one parcel update, got {posted:?}").into());
            };
            assert!(!update.parcel_flags.contains(ParcelFlags::FOR_SALE));
            assert_eq!(update.sale_price, Some(LindenAmount(0)));
            assert_eq!(update.local_id, RegionLocalParcelId(7));
            Ok(())
        }

        /// Sell Land… opens the Sell Land window on the parcel.
        #[test]
        fn sell_land_opens_its_window() -> Result<(), TestError> {
            use super::super::transactions::TransactionAction;
            let mut app = land_app();
            let _window = bound_window(&mut app, own_parcel(0))?;
            let sell = transaction(&mut app, TransactionAction::Sell)?;
            press(&mut app, sell);
            app.update();
            let shown = app
                .world_mut()
                .query::<(&Floater, &crate::ui::UiPanelShown)>()
                .iter(app.world())
                .any(|(floater, shown)| {
                    floater.id == crate::sell_land::SELL_LAND_FLOATER_ID && shown.0
                });
            assert!(shown, "Sell Land… left its window closed");
            Ok(())
        }

        /// The land pie's Buy Pass on a parcel not yet known asks the
        /// simulator, confirms the pass the answer describes, and buys it on
        /// OK.
        #[test]
        fn the_pie_buys_a_pass_after_asking() -> Result<(), TestError> {
            let mut app = land_app();
            let _stale = sent(&mut app);
            app.world_mut()
                .write_message(crate::intents::BuyParcelPassAt { x: 10.0, y: 12.0 });
            app.update();
            let posted = sent(&mut app);
            let [Command::RequestParcelProperties { sequence_id, .. }] = posted.as_slice() else {
                return Err(format!("expected one parcel request, got {posted:?}").into());
            };
            let mut passes = own_parcel(0);
            passes.owner = OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xB7)));
            passes.sequence_id = *sequence_id;
            passes.raw_parcel_flags = ParcelFlags::USE_PASS_LIST.bits();
            passes.pass_price = LindenAmount(25);
            passes.pass_hours = 1.5;
            app.world_mut()
                .write_message(SlEvent(SlSessionEvent::ParcelProperties(Box::new(passes))));
            app.update();
            assert_eq!(
                raised(&mut app),
                vec![(
                    "LandBuyPass",
                    vec![
                        ("COST".to_owned(), "25".to_owned()),
                        ("PARCEL_NAME".to_owned(), "Meadow".to_owned()),
                        ("TIME".to_owned(), "1.50".to_owned()),
                    ]
                )]
            );
            answer_ok(&mut app, "LandBuyPass");
            let scoped = ScopedParcelId::new(circuit(), RegionLocalParcelId(7));
            assert_eq!(
                sent_text(&mut app),
                texts_of(&[Command::BuyParcelPass { local_id: scoped }])
            );
            Ok(())
        }
    }
}
