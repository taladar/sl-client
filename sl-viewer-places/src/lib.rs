//! What the viewer knows about a place.
//!
//! [`about_land`] is the parcel floater -- ownership, access, media, sale and
//! the options a parcel owner sets. [`about_region`] is its region and estate
//! counterpart, down to the terrain textures and the estate manager list;
//! [`region_terrain_actions`] carries its Terrain tab's file transfers and
//! confirmations to the wire.
//! [`about_landmark`] is the small one: a landmark item's destination, and the
//! teleport to it. [`telehub`] hangs off [`about_region`]: the region's telehub
//! object and the spawn points arriving teleports are placed on, and so does
//! [`top_objects`]: which of the region's objects cost it the most, and the
//! estate actions over them.
//!
//! [`places_floater`] lists the places kept: the landmarks and the
//! [`teleport_history`]. [`create_landmark`] makes a landmark of where the agent
//! stands, and [`landmark_place`] finds out where one points.
//!
//! The first three are read-mostly views over parcel and region state the world
//! layer already holds, plus the wire calls that change it.
//!
//! [`teleport_progress`] is the other half of "a place": getting to one. It is
//! the overlay that tracks a teleport from request to arrival, and the watchdog
//! that resolves every teleport to a visible success or failure rather than
//! letting one hang.

#![expect(
    clippy::module_name_repetitions,
    reason = "each module owns one concept and is named for it, so its types read \
              as `about_land::AboutLandUi` and `about_region::AboutRegionUi`. That only became a lint when these items turned `pub` \
              for the crate split; renaming them would churn every call site in \
              the viewer to satisfy a style rule this codebase does not follow"
)]

// Lower crates re-aliased under their original module names, so these
// modules keep addressing them as `crate::ui` and `crate::inventory`.
pub(crate) use sl_viewer_environment::land_environment;
pub(crate) use sl_viewer_intents as intents;
pub(crate) use sl_viewer_inventory::inventory;
pub(crate) use sl_viewer_inventory::inventory_properties;
pub(crate) use sl_viewer_notices::linkified_text;
pub(crate) use sl_viewer_notices::ui_name_link;
pub(crate) use sl_viewer_notifications as notifications;
pub(crate) use sl_viewer_pickers::ui_texture_picker;
pub(crate) use sl_viewer_platform::clipboard;
pub(crate) use sl_viewer_social as social;
pub(crate) use sl_viewer_ui_core::i18n;
pub(crate) use sl_viewer_ui_core::skin_palette;
pub(crate) use sl_viewer_ui_core::ui;
pub(crate) use sl_viewer_ui_core::ui_element;
pub(crate) use sl_viewer_ui_core::ui_font;
pub(crate) use sl_viewer_ui_core::ui_format;
pub(crate) use sl_viewer_ui_core::ui_spawn;
pub(crate) use sl_viewer_ui_core::ui_text;
pub(crate) use sl_viewer_ui_core::virtual_list;
pub(crate) use sl_viewer_ui_sounds::ui_sounds;
pub(crate) use sl_viewer_ui_widgets::floater;
pub(crate) use sl_viewer_ui_widgets::menu;
pub(crate) use sl_viewer_ui_widgets::ui_checkbox;
pub(crate) use sl_viewer_ui_widgets::ui_combo;
pub(crate) use sl_viewer_ui_widgets::ui_search;
pub(crate) use sl_viewer_ui_widgets::ui_spinner;
pub(crate) use sl_viewer_ui_widgets::ui_tab;
pub(crate) use sl_viewer_ui_widgets::ui_table;
pub(crate) use sl_viewer_ui_widgets::ui_text_input;
pub(crate) use sl_viewer_world_api as world_api;

pub mod about_land;
pub mod about_landmark;
pub mod about_region;
pub mod create_landmark;
mod edit_fields;
pub mod landmark_place;
mod landmark_rows;
mod maturity_refusal;
mod name_revisions;
pub mod places_floater;
pub mod region_terrain_actions;
pub mod sell_land;
pub mod slurl_dispatch;
mod specimen;
pub mod telehub;
pub mod teleport_history;
pub mod teleport_progress;
pub mod top_objects;
