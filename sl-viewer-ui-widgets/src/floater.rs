//! The **floater window manager** (`viewer-ui-floater-basic` +
//! `viewer-ui-floater-resize-dock`): a draggable, titled, free-floating window on
//! top of `bevy_ui`, and the chrome every real viewer panel hangs off.
//!
//! Nothing upstream has a floater manager — every Second Life viewer hand-writes
//! one — so this is ours, built on `ui`'s scaffold. It is modelled on
//! Firestorm's `LLFloater` (read-only reference: `indra/llui/llfloater.cpp`,
//! `lldraghandle`, `llresizehandle`, `llmultifloater`), reproduced faithfully
//! where the *feel* matters and adapted where our conventions are a strict
//! improvement (see below).
//!
//! # The two tiers
//!
//! - **Basic** (`viewer-ui-floater-basic`): a title bar you **drag** to move, a
//!   **z-order** where any press brings the floater to the front, a
//!   **focus**/active highlight on the front-most one, and a **close** button
//!   (plus `Ctrl+W`, the reference shortcut). Kept on screen: at least
//!   `MIN_VISIBLE` logical pixels of the title bar always stay reachable
//!   (`FLOATER_MIN_VISIBLE_PIXELS = 16`).
//! - **Resize / dock** (`viewer-ui-floater-resize-dock`): a **resize** grip at the
//!   trailing-bottom corner, **minimize** to a title-only strip, and
//!   **dock** / **tear-off** — reparenting a floater into a host container and
//!   back out to a free window.
//!
//! # Content-driven, not a pixel rect — and how manual resize composes with that
//!
//! Per the scaffold's convention 2 a floater **sizes to its content**: its width
//! and height are `Val::Auto`, so a longer translated title or a larger UI font
//! grows the window rather than clipping it (the reference pins a fixed
//! `header_height`; we let the title bar size to its own content instead, which is
//! the same idea done right). What a floater *does* own is a **position**, and
//! that is the one thing the scaffold left a hole for: `ui::LogicalInset`
//! resting at `Val::Auto`, added by this task, so the remembered leading/top
//! offset mirrors under RTL for free.
//!
//! Manual resize (the second tier) layers over that. A plain panel with no
//! [`FloaterSpec::default_size`] is purely content-driven and grows to its text.
//! A **scroll-list** window (the inventory) is the case the content-sizing
//! convention explicitly carves out for a definite size — a list has no natural
//! width, and the reference gives it a default rect and `can_resize` — so it
//! opens at a `default_size` and the grip adjusts that **content-area** size
//! (`Floater::content_size`), floored at the window's own
//! [`min_size`](FloaterSpec::min_size), with the consumer's own content filling
//! it (and the slot **clips**, so nothing renders past the window edge). So the
//! window grows *and* shrinks with the grip, down to a real minimum, rather than
//! being pinned to one measured rect.
//!
//! # One window, or one per subject
//!
//! Most windows are singletons — one Preferences, one inventory, one map — and
//! those spawn their chrome once at startup and open by flipping
//! [`UiPanelShown`]. Some open **per subject**: a profile per resident, an
//! editor per script, a picker per field. The reference expresses that with a
//! registry keyed by name *and* key (`LLFloaterReg::showInstance("profile",
//! LLSD().with("id", agent))`), and [`FloaterKey`] + [`KeyedFloaters`] are that
//! here: `open` reuses the subject's window when it is already up and spawns
//! one — cascaded 16 px off the kind's other windows, the reference's
//! `stackWith` — when it is not.
//!
//! Two consequences worth knowing before writing a keyed window:
//!
//! - **Its state lives on the window**, as components on the floater root, not
//!   in a resource beside it. A resource can hold one subject's worth; the
//!   whole point is that there are several.
//! - **Closing it despawns it.** A keyed instance exists because a subject was
//!   opened; ending it there means the next open starts from the grid's replies
//!   rather than from whatever a hidden shell had accumulated, and it is what
//!   keeps a session of browsing residents from leaving forty hidden windows
//!   behind. A singleton still merely hides.
//!
//! # Constructible without its wiring
//!
//! Like every element (`ui_element`), a floater's chrome is spawnable with
//! no plugin, no session and no world: `build_floater_chrome` lays out the title
//! bar, buttons, content slot and grip as ordinary nodes, and the gallery /
//! headless harness render that **specimen** ([`spawn_floater_specimen`], the
//! registered element) with none of the live behaviour attached. The live
//! [`spawn_floater`] adds the absolute placement, the [`Floater`] state and the
//! observers on top of the same chrome, so what the harness sweeps is the layout
//! the viewer actually ships.
//!
//! # Every floater registers
//!
//! The specimen is the *chrome*, once. The windows themselves — About, Inventory,
//! the world map, three dozen others — are opened imperatively by an id nobody
//! kept a list of, so no sweep and no gallery could reach them. [`FloaterElement`]
//! is that list's entry type and `FLOATERS` (in the viewer binary, beside
//! `ELEMENTS`, for the same reason: it names three dozen feature modules) is the
//! list. **A new floater belongs in `FLOATERS`** — see [`FloaterElement`] for
//! what registering buys and for why the registry calls the viewer's own
//! [`FloaterSpec`] constructor rather than keeping a copy of it.
//!
//! # Where we deliberately differ from the reference
//!
//! - **Docking hosts as a vertical stack, not a tabbed `LLMultiFloater`.** The
//!   reparent mechanism is faithful (dock disables drag/resize/minimize and uses
//!   the floater's title as a section header; tear-off restores and re-floats);
//!   the *tabbed* presentation is deferred to [[viewer-ui-tab-widget]], which the
//!   host will adopt.
//! - **Bring-to-front does not steal the keyboard.** A press marks the floater
//!   active (front-most, highlighted) but does **not** move `InputFocus` — that
//!   stays with whatever focusable child (a text field, a list) the click landed
//!   on, so dragging a title bar never quietly takes the keyboard from the world.
//! - **No sibling-snap or minimized-corner tiling yet.** The screen-edge clamp
//!   (keep 16 px visible) is in; the reference's 5 px snap-to-sibling and its
//!   top-left tiling of minimized strips are follow-ons, noted where they'd land.
//!
//! Reference (Firestorm, read-only): `indra/llui/llfloater.{h,cpp}`
//! (`bringToFront`, `setMinimized`, `updateTransparency`, `TitleBarFocusColor` =
//! `White_10`, `FLOATER_MIN_VISIBLE_PIXELS = 16`), `lldraghandle.cpp`,
//! `llresizehandle.cpp` (`Resize_Corner`, `RESIZE_HANDLE_WIDTH = 11`),
//! `llmultifloater.cpp` (docking / tear-off).

use bevy::ecs::system::SystemId;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_flair::style::components::ClassList;

use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::semantic::{Role, Semantic};
use sl_viewer_ui_core::skin::{
    FLOATER_BUTTON_CLASS, FRONTMOST_CLASS, FRONTMOST_TEXT_CLASS, set_state_class,
    set_state_class_on, text_role,
};
use sl_viewer_ui_core::skin_palette::{SkinColors, SkinPalette};
use sl_viewer_ui_core::ui::{
    BOTTOM_BAR_Z, LogicalBorder, LogicalInset, LogicalPadding, LogicalRect, UiDirection,
    UiPanelShown, UiRoot, UiScaffoldSystems, column, row,
};
use sl_viewer_ui_core::ui_element::ElementCx;
use sl_viewer_ui_core::ui_font::UiFont;

/// The least a floater may move off screen: at least this many **logical** pixels
/// of it always stay reachable, so a window can never be dragged fully out of
/// sight. The reference's `FLOATER_MIN_VISIBLE_PIXELS` (`llfloater.h`).
const MIN_VISIBLE: f32 = 16.0;

/// How far a **docked** floater's title bar must be dragged before it tears off,
/// in logical pixels — the reference's undock `SLOP` (`lldraghandle.cpp`). Below
/// this a stray drag does not detach it.
const TEAROFF_SLOP: f32 = 12.0;

/// The smallest a floater's manual (dragged) size may be set to, in logical
/// pixels. A floor on the resize grip so a window cannot be dragged to nothing;
/// the *content* min-size floors it higher whenever the content needs more.
const RESIZE_FLOOR: Vec2 = Vec2::new(120.0, 48.0);

/// The chrome font size, in logical pixels — the title and the button glyphs in
/// the **live** floater. The specimen uses the harness's swept size instead.
const CHROME_FONT_SIZE: f32 = 14.0;

/// The skin class on the floater body: the `.sk-floater` rule in `common.css`
/// paints it from `--surface-bg` / `--surface-border`. The inline colours the
/// body spawns with ([`SkinPalette::surface_bg`] and
/// [`SkinPalette::surface_border`]) are the unskinned fallback.
const FLOATER_CLASS: &str = "sk-floater";

/// The skin class on the title bar. Carries the **inactive** look; the front-most
/// floater's bar adds [`FRONTMOST_CLASS`], which is how a skin reaches a state it
/// previously could not (`viewer-skin-widget-state-classes`).
const TITLE_BAR_CLASS: &str = "sk-floater-title-bar";

/// The skin class on the title text, the label half of [`TITLE_BAR_CLASS`]
/// (`bevy_ui` has no style inheritance, so the two are separate nodes).
const TITLE_TEXT_CLASS: &str = "sk-floater-title-text";

/// The skin class on a title-bar glyph itself (`--text-primary`) — the
/// reference's `FloaterButtonImageColor` = `LtGray`.
///
/// Its colour, not its mark: each button's host also carries a
/// [`glyph`](sl_viewer_ui_core::glyph) slot — [`glyph::CLOSE`],
/// [`glyph::MINIMIZE`], [`glyph::DOCK`] — and the skin's `content` for that
/// slot is what it draws. The two toggling boxes follow
/// [`glyph::MINIMIZED`] / [`glyph::DOCKED`] on the host.
const CHROME_GLYPH_CLASS: &str = "sk-floater-glyph";

/// The skin class on the corner resize grip (`--text-muted`), a touch brighter
/// than the buttons so the affordance is findable.
const RESIZE_GRIP_CLASS: &str = "sk-floater-grip";

/// The skin class on the **dock host** behind docked floaters
/// (`--overlay-bg`).
const DOCK_HOST_CLASS: &str = "sk-dock-host";

/// How far each further **instance** of a keyed floater is offset from the one
/// before it, in logical pixels — the reference's `UIFloaterOffset` (16,
/// `LLFloater::stackWith`), applied on both axes so a second window's title bar
/// is reachable beside the first's.
const CASCADE_STEP: f32 = 16.0;

/// How many cascade steps are taken before the offset starts over at the spec
/// position. Without a wrap the twentieth profile would open off the bottom of
/// the screen and be dragged back by `clamp_floaters_on_screen` into a pile at
/// the edge; starting over instead keeps every instance somewhere a person can
/// actually reach. The reference has no wrap because its own cascade is
/// relative to the *last* window rather than to a count.
const CASCADE_WRAP: u32 = 8;

/// The plugin that drives every live [`Floater`]: the chrome commands, the
/// layout that follows a floater's state, the active-floater highlight, and the
/// on-screen clamp.
///
/// It adds no rendering and touches no session, so it is safe in any app that has
/// the scaffold's [`UiRoot`] — the viewer wires it; the gallery renders only the
/// static specimen and does not need it.
#[derive(Debug, Clone, Copy, Default)]
pub struct FloaterPlugin;

/// The manager's system sets, for consumers that must order against it.
///
/// [`Commands`](Self::Commands) is the chrome command pass — the raise a press
/// asks for. **A window that opens per subject must run after it**: one click
/// can both raise the window it landed in (the root observer's
/// `BringToFront`) and ask for a new window (the module's own open message),
/// and whichever raise is applied last wins the z-order. Opening before the
/// pass means the new window takes its z first and the click's raise then lands
/// *on top of it* — the new window opens behind the one that spawned it, and
/// every further click on that row repeats the trick.
///
/// [`KeyedFloaters`] therefore raises directly rather than through a
/// [`FloaterCommand`], and its callers order themselves after this set so their
/// raise is the frame's last word.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FloaterSystems {
    /// `apply_floater_commands`: raise / close / minimize / dock.
    Commands,
}

impl Plugin for FloaterPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<FloaterCommand>()
            .add_message::<FloaterCloseRequested>()
            .init_resource::<FloaterZTop>()
            .init_resource::<ActiveFloater>()
            .init_resource::<DefaultDockHost>()
            .add_systems(
                Startup,
                spawn_default_dock_host.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    build_deferred_floater_content,
                    close_active_floater_shortcut,
                    apply_floater_commands.in_set(FloaterSystems::Commands),
                    // Clamp the (drag-updated) position *before* it is written to
                    // the inset, so an overshoot is corrected in the same frame
                    // rather than snapping back a frame later. It reads last frame's
                    // measured size, which is right: the size changes slowly and a
                    // frame-old value never lets the window escape by more than a
                    // drag step.
                    clamp_floaters_on_screen,
                    // The systems that reflect a floater's changed state into its
                    // nodes. After the command + clamp, so a dock / minimize / clamp
                    // this frame is reflected the same frame.
                    apply_floater_inset,
                    apply_floater_content,
                    apply_floater_glyphs,
                    highlight_active_floater,
                )
                    .chain(),
            )
            // Late, and before the stack pass reads the z-order: this is the
            // one place that turns "a window became visible" into a raise, and
            // it must see every flip `Update` made, whoever made it.
            .init_resource::<FloaterOpenVeto>()
            .add_message::<FloaterOpenRefused>()
            .add_systems(
                PostUpdate,
                (
                    (
                        enforce_floater_veto,
                        raise_floaters_on_open,
                        renumber_floater_z,
                    )
                        .chain()
                        .before(bevy::ui::UiSystems::Stack),
                    close_owned_floaters,
                ),
            );
        // Read once, here, for this App; registered only when set, so a normal
        // session pays no scheduler dispatch for it.
        if let Some(ids) = std::env::var_os("SL_VIEWER_OPEN_FLOATER") {
            app.insert_resource(FloatersToOpen(ids.to_string_lossy().into_owned()))
                .add_systems(Update, open_floaters_from_env);
        }
    }
}

/// The floaters `SL_VIEWER_OPEN_FLOATER` names (comma-separated stable
/// [`Floater::id`]s), read when the App is built.
#[derive(Resource, Debug, Clone)]
struct FloatersToOpen(String);

/// Debug affordance: open the [`FloatersToOpen`] once, as soon as their chrome
/// exists — how a headless screenshot run (`--screenshot-dir`) exercises
/// floater content without any live input.
fn open_floaters_from_env(
    mut done: Local<bool>,
    ids: Res<FloatersToOpen>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    if *done {
        return;
    }
    if floaters.is_empty() {
        // Floaters spawn at startup; wait for them rather than racing.
        return;
    }
    *done = true;
    for id in ids.0.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        if let Some(panel) = floater_panel(&floaters, id)
            && let Ok(mut shown) = panels.get_mut(panel)
        {
            shown.0 = true;
        } else {
            warn!("SL_VIEWER_OPEN_FLOATER: no floater with id {id:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// **Which subject** an instance of a keyed floater kind is showing — the
/// second half of a floater's identity, beside its [`Floater::id`].
///
/// Most windows are singletons: one Preferences, one inventory, one map. Some
/// open *per subject* — a profile per resident, an editor per script, a picker
/// per field being edited — and the reference viewer expresses that as
/// `LLFloaterReg::showInstance("profile", LLSD().with("id", agent))`: a
/// registry keyed by **name and key**, so a second subject gets a second
/// window instead of re-pointing the first. This is that key.
///
/// # A keyed instance persists nothing
///
/// The reference's `LLFloater::getControlName(name, key)` appends the key to
/// the saved-rect control name **only when the key is a string**; a `UUID` key
/// falls back to the bare name. That is not an oversight — a rect control per
/// agent id would grow the settings file by one entry per resident whose
/// profile was ever opened, forever. Every key here is of that opaque kind: an
/// agent, a group, an inventory item, the window-and-field a picker was opened
/// for. So instances are told apart by the key and **nothing about them is
/// persisted** — they cascade off the windows already open (the reference's
/// `POSITIONING_CASCADE_GROUP`) and start from the kind's [`FloaterSpec`]
/// defaults each session.
///
/// There used to be a second, persisted form for a small closed set of
/// well-known instance names, and the texture picker was its only user — one
/// remembered rectangle per field being picked for. It went when the pickers
/// became opener-keyed: a key that names the opening *window* cannot be one of
/// a closed set, and a transient dialog is the wrong thing to restore anyway.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FloaterKey(Box<str>);

impl FloaterKey {
    /// A key for an opaque subject id — pass whatever names the subject (an
    /// [`Uuid`](https://docs.rs/uuid), an `AgentKey`, an item id); its
    /// `Display` form is what instances are compared by.
    #[must_use]
    pub fn subject(subject: &impl core::fmt::Display) -> Self {
        Self(subject.to_string().into_boxed_str())
    }

    /// The key's text — what two instances are told apart by, and what a
    /// window's `Name` carries after its id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A live floating window, on its root node. Holds everything a floater
/// remembers that is not derivable from the tree.
#[derive(Component, Debug, Clone)]
pub struct Floater {
    /// A stable id — lets a consumer (the inventory window) tell its own floater
    /// apart from any other, and keys its remembered geometry in the settings
    /// store ([`crate::floater_persist`]).
    ///
    /// For a keyed floater this names the **kind** (`"avatar-profile"`); which
    /// of its instances this is comes from [`key`](Self::key).
    pub id: &'static str,
    /// Which subject this **instance** shows, or `None` for a singleton window.
    /// See [`FloaterKey`].
    key: Option<FloaterKey>,
    /// Where this instance sits in its kind's cascade: 0 for the first one open,
    /// one more than the highest live instance's for each one after. The
    /// reference's "last floater in group" ordering
    /// (`LLFloaterReg::getLastFloaterInGroup`) expressed as a number, so a new
    /// window stacks off the newest rather than the nearest.
    stack_seq: u32,
    /// The remembered on-screen position while free-floating, in **logical**
    /// pixels: `x` is the inline-start offset, `y` the block-start (top) offset.
    /// Written into [`LogicalInset`], so it mirrors under RTL.
    position: Vec2,
    /// The **content-area** size, in logical pixels, or `None` for a purely
    /// content-driven floater. Seeded from [`FloaterSpec::default_size`] and
    /// adjusted by the resize grip (floored at `RESIZE_FLOOR`); applied as the
    /// width / height of the content slot, which the consumer's own content then
    /// fills. A scroll-list window (the inventory) wants a definite, resizable
    /// area like this — the scaffold's content-sizing convention carves scroll
    /// viewports out exactly so — while a plain panel leaves it `None` and sizes
    /// to its text.
    content_size: Option<Vec2>,
    /// Whether the window is collapsed to its title bar.
    minimized: bool,
    /// The host it is currently docked in, or `None` when free-floating.
    docked_in: Option<Entity>,
    /// The last host it was docked in, so tearing off then re-docking returns it
    /// there (the reference's `mLastHostHandle`).
    last_host: Option<Entity>,
    /// This floater's **preferred** dock host, when it wants to dock somewhere
    /// other than the shared [`DefaultDockHost`] — e.g. the Conversations floater
    /// docks to its own host beside the nearby-chat bar. Tried before
    /// `last_host` / the default host when a dock is requested.
    preferred_host: Option<Entity>,
    /// The smallest the content area may be resized to, in logical pixels — the
    /// floor the grip stops at. Per floater, because a scroll-list window's real
    /// minimum (the toolbar and search must still fit) is bigger than a bare
    /// `RESIZE_FLOOR`; below it the chrome would spill out of the window.
    min_size: Vec2,
    /// Which chrome this floater offers.
    caps: FloaterCaps,
    /// Whether it has just opened and is still to be fitted onto the screen
    /// ([`fit_on_open`]), once it has been laid out.
    fit_pending: bool,
}

/// A floater's **persistable geometry** — everything the settings store
/// remembers per user ([`crate::floater_persist`]): where it sits, how big its
/// content area is, and the two boolean states. The live [`Floater`] holds more
/// (its host entity, min-size, caps) that is either not user data or not stable
/// across sessions; this is the slice that round-trips to disk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloaterGeometry {
    /// The free-floating position, in logical pixels (see `Floater::position`).
    pub position: Vec2,
    /// The content-area size, or `None` for a content-driven floater (see
    /// `Floater::content_size`).
    pub content_size: Option<Vec2>,
    /// Whether it is collapsed to its title bar.
    pub minimized: bool,
    /// Whether it is docked into a host.
    pub docked: bool,
}

impl Floater {
    /// The current geometry, snapshotted for persistence.
    #[must_use]
    pub const fn geometry(&self) -> FloaterGeometry {
        FloaterGeometry {
            position: self.position,
            content_size: self.content_size,
            minimized: self.minimized,
            docked: self.docked_in.is_some(),
        }
    }

    /// Restore a saved **position / size / minimized** state at seed time.
    ///
    /// Docking is deliberately *not* applied here — reparenting into a host needs
    /// the manager's command path ([`FloaterOp::ToggleDock`]), so
    /// [`FloaterGeometry::docked`] is honoured by the seeding system separately —
    /// and `docked_in` is left untouched.
    pub const fn restore_geometry(&mut self, geometry: FloaterGeometry) {
        self.position = geometry.position;
        self.content_size = geometry.content_size;
        self.minimized = geometry.minimized;
    }

    /// Move the floater's free-floating position to `position` (logical
    /// inline-start / block-start pixels), so a consumer can **anchor** it to
    /// something on screen — e.g. the emoji-picker opened next to the field's
    /// emoji button. The next frame's `clamp_floaters_on_screen` keeps it on
    /// screen, and `apply_floater_inset` reflects it onto the node.
    pub const fn set_position(&mut self, position: Vec2) {
        self.position = position;
    }

    /// Which subject this instance shows, or `None` for a singleton window.
    #[must_use]
    pub const fn key(&self) -> Option<&FloaterKey> {
        self.key.as_ref()
    }

    /// Re-point this instance at a different subject.
    ///
    /// For a window opened before its subject is known — About Land on a
    /// land-pie click knows the **point** clicked, and only the simulator's
    /// reply says which parcel that is — so the window can be found by its
    /// subject from then on. A caller that re-keys onto a subject another
    /// window already holds has made two windows for one subject, and must
    /// close one; this does not check, because only the caller knows which of
    /// the two should live.
    pub fn rekey(&mut self, key: FloaterKey) {
        self.key = Some(key);
    }

    /// Whether this floater offers a close — what `Ctrl+W` and a Close Window
    /// entry ask before closing it.
    #[must_use]
    pub const fn closable(&self) -> bool {
        self.caps.closable
    }

    /// Whether this floater is the instance of `id` showing `key`.
    #[must_use]
    pub fn is_instance(&self, id: &str, key: &FloaterKey) -> bool {
        self.id == id && self.key.as_ref() == Some(key)
    }

    /// The id this floater's geometry is stored under
    /// ([`crate::floater_persist`]), or `None` when it persists nothing.
    ///
    /// A singleton stores under its bare id; a **keyed** instance under nothing
    /// at all — see [`FloaterKey`] for why, and `clamp_floaters_on_screen` /
    /// the cascade for what places it instead.
    #[must_use]
    pub fn persist_id(&self) -> Option<String> {
        self.key.is_none().then(|| self.id.to_owned())
    }
}

/// The chrome entities of a floater, held on its root so the systems find each
/// part without a marker query. `Option` where a capability may be absent.
#[derive(Component, Debug, Clone, Copy)]
pub struct FloaterParts {
    /// The title band (the drag handle).
    title_bar: Entity,
    /// The title text node — recoloured active / inactive.
    title_text: Entity,
    /// The content slot a consumer fills; hidden when minimized.
    content: Entity,
    /// The close button box, when closable.
    close_button: Option<Entity>,
    /// The resize grip, when resizable.
    resize_handle: Option<Entity>,
    /// The minimize button box, when minimizable.
    minimize_button: Option<Entity>,
    /// The minimize button's glyph text, swapped minimize ↔ restore.
    minimize_glyph: Option<Entity>,
    /// The dock button box, when dockable.
    dock_button: Option<Entity>,
    /// The dock button's glyph text, swapped dock ↔ tear-off.
    dock_glyph: Option<Entity>,
}

/// The highest paint order a free floater may take: just under the bars.
///
/// A floater's `GlobalZIndex` shares one number line with everything drawn
/// *over* the windows at a fixed plane — the top and bottom bars
/// ([`BOTTOM_BAR_Z`]), the toast channel and the combo popovers (9 500), the
/// menus (10 000). A window that climbed past one of those planes would paint
/// over it and win its clicks: a combo's list would open *behind* the window
/// holding the combo, and pressing the combo again would silently close the
/// list nobody could see ([[viewer-combo-stops-opening]]).
const FLOATER_Z_CEILING: i32 = BOTTOM_BAR_Z - 1;

/// The high-water mark past which [`renumber_floater_z`] packs the free
/// floaters' paint orders back down to `1..=N`.
///
/// Every press anywhere in a window raises it, so the mark climbs by one or two
/// per click for the whole session; well below [`FLOATER_Z_CEILING`], so the
/// ceiling is only ever a backstop against a single frame's worth of raises.
const FLOATER_Z_RENUMBER_AT: i32 = 4_096;

/// The z-order high-water mark: the next `GlobalZIndex` a bring-to-front assigns.
///
/// Monotonic between renumberings, so raising a floater never has to touch the
/// others — it simply takes a value above every one seen so far, which is the
/// reference's front-of-list ordering expressed as a paint order. It is **not**
/// allowed to climb for ever, though: the planes drawn over the windows are
/// fixed numbers, so once the mark passes `FLOATER_Z_RENUMBER_AT` the stack is
/// packed back down, order preserved (`renumber_floater_z`).
#[derive(Resource, Debug, Clone, Copy)]
pub struct FloaterZTop(i32);

impl Default for FloaterZTop {
    fn default() -> Self {
        // Start above the ordinary panels (`GlobalZIndex` 0) so any floater floats
        // over them from its first raise.
        Self(1)
    }
}

impl FloaterZTop {
    /// The next z value, advancing the mark. Stops at [`FLOATER_Z_CEILING`]
    /// rather than passing it, so a pathological run of raises inside one frame
    /// degrades to "all on top together" instead of climbing over the bars,
    /// toasts, combo lists and menus.
    fn next(&mut self) -> i32 {
        let z = self.0.min(FLOATER_Z_CEILING);
        self.0 = self.0.saturating_add(1).min(FLOATER_Z_CEILING);
        z
    }
}

/// The front-most / active floater, or `None`. Drives the title-bar highlight;
/// the reference's front-child concept.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ActiveFloater(Option<Entity>);

impl ActiveFloater {
    /// Which floater is front-most, if any — read-only, because becoming the
    /// active window is the manager's answer to a press or an open, never
    /// something a consumer asserts about itself.
    #[must_use]
    pub const fn front(&self) -> Option<Entity> {
        self.0
    }
}

/// The container a dock button docks its floater into, when one is set. The
/// plugin spawns one on the trailing edge and publishes it here; without one the
/// dock button is inert.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct DefaultDockHost(pub Option<Entity>);

/// Startup: spawn the trailing-edge **dock host** — a vertical stack docked
/// floaters flow into — and publish it in [`DefaultDockHost`].
///
/// A stack rather than the reference's tabbed `LLMultiFloater`; the tabbed
/// presentation is deferred to `viewer-ui-tab-widget`. Empty (and so invisible)
/// until a floater docks; its content-sized column then grows to hold it.
fn spawn_default_dock_host(
    mut commands: Commands,
    root: Res<UiRoot>,
    palette: SkinColors,
    mut host: ResMut<DefaultDockHost>,
) {
    let entity = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                ..column(Val::Px(4.0))
            },
            LogicalInset(LogicalRect {
                inline_end: Val::Px(12.0),
                block_start: Val::Px(60.0),
                ..LogicalRect::AUTO
            }),
            LogicalPadding(LogicalRect::all(Val::Px(4.0))),
            BackgroundColor(palette.get().overlay_bg),
            ClassList::new_with_classes([DOCK_HOST_CLASS]),
            // Above the ordinary panels, so a docked floater is not hidden behind
            // them, but it does not fight the free floaters' own raised z-order.
            GlobalZIndex(0),
            Pickable {
                should_block_lower: false,
                is_hoverable: true,
            },
            Name::new("floater-dock-host"),
            ChildOf(root.0),
        ))
        .id();
    host.0 = Some(entity);
}

/// A chrome action to apply — written by a button's press observer and carried out
/// by `apply_floater_commands`.
///
/// The reparent-and-restack operations (close, dock, raise) need `Commands`,
/// several resources and cross-entity edits, which is a lot to give an observer;
/// routing them through one message keeps each observer a one-liner and the heavy
/// lifting in a single, testable system. Drag and resize, which only mutate the
/// floater's own [`Floater`], skip the message and edit it directly.
#[derive(Message, Debug, Clone, Copy)]
pub struct FloaterCommand {
    /// The floater root to act on.
    pub floater: Entity,
    /// What to do to it.
    pub op: FloaterOp,
}

/// **This window belongs to that one** — the floater that opened this one, so
/// the manager can close it when its opener goes away.
///
/// A picker is opened *by* a window, and several of the windows that open one
/// are instanced (About Region is one per region, About Land one per parcel).
/// Such a picker outliving its opener would sit there answering for a window
/// that is gone. Tearing it down could be each feature's own job — but that is
/// five features each remembering, and the one that forgets is found by a
/// person months later. So the relationship is recorded once, here, and
/// `close_owned_floaters` acts on it: the same argument as the raise pass, which
/// exists because "opening a window raises it" kept being re-written per
/// feature.
///
/// # The owner is the opening **floater**, not the control
///
/// Two entities are in play and they answer two different questions: a pick is
/// *routed* to the widget that asked (a `requester: Entity` — the swatch, the
/// Add button), while the picker's *lifetime* hangs off the floater that widget
/// lives in, reached with [`host_floater`]. Recording the control would work by
/// accident in most cases and fail exactly where it matters: a floater
/// rebuilding a panel in place despawns its controls, and would take its own
/// still-wanted picker down with them.
#[derive(Component, Debug, Clone, Copy)]
pub struct FloaterOwner(pub Entity);

/// Whether a floater was shown as of the last [`raise_floaters_on_open`] pass —
/// the edge detector that makes **opening a window raise it**, for every
/// singleton floater, without its own feature remembering to ask.
///
/// Needed because Bevy's change detection is per *write*, not per *transition*:
/// a system that sets `UiPanelShown(true)` unconditionally every frame (several
/// do, mirroring a toggle's state) marks it changed every frame, and raising on
/// that would pin the window to the front forever. Comparing against the last
/// value raises only on the false → true edge.
#[derive(Component, Debug, Clone, Copy)]
struct FloaterWasShown(bool);

/// The floaters that **may not be shown** right now, by [`Floater::id`] — the
/// reference's `LLFloaterReg::setValidateCallback`, which RLVa uses to keep the
/// mini-map, the world map, the inventory and the asset previews shut.
///
/// A window may be opened from a menu, a toolbar button, a shortcut, another
/// feature's intent or the floater persistence at login, and each of those
/// writes [`UiPanelShown`] its own way; so the veto is not asked by any of
/// them. The floater manager watches every floater instead and closes a
/// vetoed one the frame it is shown, before it is laid out or drawn, telling
/// whoever set the veto through [`FloaterOpenRefused`]. A window that was
/// already open when its id was vetoed closes the same way.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct FloaterOpenVeto {
    /// The vetoed ids.
    ids: std::collections::BTreeSet<&'static str>,
}

impl FloaterOpenVeto {
    /// Veto (`vetoed`) or allow the floater `id`.
    pub fn set(&mut self, id: &'static str, vetoed: bool) {
        if vetoed {
            self.ids.insert(id);
        } else {
            self.ids.remove(id);
        }
    }

    /// Whether the floater `id` may not be shown.
    #[must_use]
    pub fn vetoes(&self, id: &str) -> bool {
        self.ids.contains(id)
    }
}

/// A vetoed floater was closed ([`FloaterOpenVeto`]).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloaterOpenRefused {
    /// The floater's [`Floater::id`].
    pub id: &'static str,
    /// Whether it had been open before — closed because the veto arrived, not
    /// refused because somebody just tried to open it.
    pub was_open: bool,
}

/// Close every shown floater [`FloaterOpenVeto`] vetoes: a keyed instance
/// ends, as its close does, and a singleton hides.
///
/// Runs in `PostUpdate` ahead of [`raise_floaters_on_open`], so a refused
/// window is never raised, laid out or drawn, whichever `Update` system
/// opened it.
fn enforce_floater_veto(
    veto: Res<FloaterOpenVeto>,
    mut floaters: Query<(Entity, &Floater, &mut UiPanelShown, &FloaterWasShown)>,
    mut refused: MessageWriter<FloaterOpenRefused>,
    mut commands: Commands,
) {
    if veto.ids.is_empty() {
        return;
    }
    for (entity, floater, mut shown, was_shown) in &mut floaters {
        if !shown.0 || !veto.vetoes(floater.id) {
            continue;
        }
        refused.write(FloaterOpenRefused {
            id: floater.id,
            was_open: was_shown.0,
        });
        if floater.key.is_some() {
            commands.entity(entity).despawn();
        } else {
            shown.0 = false;
        }
    }
}

/// The chrome operations routed through [`FloaterCommand`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloaterOp {
    /// Raise to the front and make active (any press).
    BringToFront,
    /// Close (hide) the floater — **refusable**. A floater carrying an armed
    /// [`FloaterCloseGuard`] is left standing and answers with
    /// [`FloaterCloseRequested`] instead; see the guard for why.
    Close,
    /// Close it whatever its guard says, and also where it is not
    /// [`closable`](FloaterCaps::closable) — what a feature writes once the
    /// person has answered its confirmation or pressed the button of its own
    /// that ends the window, and what the manager itself uses where
    /// there is nobody left to ask (the owner sweep, `close_owned_floaters`).
    CloseNow,
    /// Toggle minimize / restore.
    ToggleMinimize,
    /// Toggle dock / tear-off.
    ToggleDock,
}

/// A floater that may **refuse a close** — an editor holding edits that closing
/// would discard.
///
/// The reference viewer's `LLFloater::canClose` / `checkAndConfirmSettingsLoss`:
/// the X does not end the window outright, it asks. Without this the only
/// choices a dirty editor had were to discard silently or to give up its close
/// button, and both were taken — the settings editors' close guard was written
/// and then left unwired because "refusing a close needs the floater chrome to
/// support vetoing one, which it does not"
/// (`viewer-settings-save-as-create-then-put`), and the asset editors carried
/// their own confirmation on a second, near-identical guard component until this
/// one absorbed it.
///
/// # How a feature uses it
///
/// Put the component on the window root and set [`armed`](Self::armed) from the
/// feature's own dirty flag — that is the whole contract on the way in. On the
/// way out, an armed guard turns a [`FloaterOp::Close`] into a
/// [`FloaterCloseRequested`] naming the window; the feature shows its
/// confirmation, and if the answer is *discard* it writes
/// [`FloaterOp::CloseNow`], which no guard holds back.
///
/// The guard is **not** disarmed by the manager. A feature that cleared it
/// instead of writing `CloseNow` would leave the next close unguarded, which is
/// exactly the silent discard this exists to stop; clearing it is for when the
/// work is genuinely saved.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct FloaterCloseGuard {
    /// Whether the next [`FloaterOp::Close`] must be confirmed.
    pub armed: bool,
}

impl FloaterCloseGuard {
    /// A guard in the state `dirty` describes — the one-liner an editor writes
    /// beside its own dirty flag.
    #[must_use]
    pub const fn new(dirty: bool) -> Self {
        Self { armed: dirty }
    }
}

/// A close an armed [`FloaterCloseGuard`] held back: the person asked to close
/// `floater` and it has work that closing would lose.
///
/// Whoever armed the guard answers this — show the confirmation, and on
/// *discard* write [`FloaterOp::CloseNow`]. Nothing else has happened to the
/// window: it is still open, still front-most, and still holds its edits.
#[derive(Message, Debug, Clone, Copy)]
pub struct FloaterCloseRequested {
    /// The window whose close was held back.
    pub floater: Entity,
}

// ---------------------------------------------------------------------------
// Pure helpers — the arithmetic the systems and tests share.
// ---------------------------------------------------------------------------

/// Move a floater's logical position by a drag delta, respecting the writing
/// direction.
///
/// The delta is in **screen** pixels (y-down), while `position.x` is the
/// *inline-start* offset — measured from the leading edge, which is the right one
/// under RTL. So a physical rightward drag *increases* the offset under LTR and
/// *decreases* it under RTL, which keeps the window under the pointer either way
/// and lets a locale flip mirror it for free. The block axis never flips.
fn drag_position(position: Vec2, delta: Vec2, direction: UiDirection) -> Vec2 {
    let dx = if direction.is_rtl() {
        -delta.x
    } else {
        delta.x
    };
    Vec2::new(position.x + dx, position.y + delta.y)
}

/// Grow (or shrink) a floater's manual size by a grip drag, floored at
/// `RESIZE_FLOOR`, respecting the writing direction.
///
/// The grip is at the **trailing**-bottom corner, so dragging it toward the
/// trailing edge enlarges the width — rightward under LTR, leftward under RTL —
/// the same inline-axis sign flip as [`drag_position`]. Height grows downward in
/// both.
fn resize_size(size: Vec2, delta: Vec2, direction: UiDirection, floor: Vec2) -> Vec2 {
    let dx = if direction.is_rtl() {
        -delta.x
    } else {
        delta.x
    };
    Vec2::new((size.x + dx).max(floor.x), (size.y + delta.y).max(floor.y))
}

/// A node's size in **logical** pixels: its physical [`ComputedNode`] size scaled
/// down per component.
///
/// Per component rather than `size * inverse_scale_factor`, because the whole-
/// `Vec2` `*` is a `glam` operator and the workspace's `arithmetic_side_effects`
/// lint fires on those (but not on plain `f32` arithmetic) — the same reason
/// `pie_menu` and `ik` spell their vector maths out.
fn logical_size(computed: &ComputedNode) -> Vec2 {
    let size = computed.size();
    let inverse = computed.inverse_scale_factor();
    Vec2::new(size.x * inverse, size.y * inverse)
}

/// Clamp a floater's logical position so at least `MIN_VISIBLE` pixels of it
/// stay inside `snap` — the screen minus every band of fixed chrome.
///
/// Reasoned entirely in **logical inline/block** terms, which is what makes it
/// direction-independent: `position.x` is the offset of the leading edge from the
/// leading side of the viewport, and under RTL the whole frame mirrors uniformly,
/// so the same bounds hold. The inline offset may go as negative as
/// `MIN_VISIBLE - width` (the trailing sliver still shows) and as positive as
/// `snap.max.x - MIN_VISIBLE` (the leading sliver still shows).
///
/// # Why it is a snap rect and not the viewport
///
/// The block **minimum** is `snap.min.y`, not zero, and that is the whole point.
/// A window's **title bar** is the only part of it a pointer can drag; a title
/// bar under the opaque menu bar is a window that cannot be moved, resized from
/// the top, or closed. Not off screen — which this clamp already rescued — but
/// on screen and permanently out of reach, which it did not.
///
/// The same argument covers every band of chrome the user cannot get out of the
/// way: the bottom toolbar, and any side bar. So the clamp confines a window to
/// the screen *minus* all of them (`ScreenChrome`, gathered by
/// [`snap_rect_of`]) — the reference viewer's `LLFloaterView` snap rect.
/// Transient overlays are deliberately **not** in it: a menu popup, a context
/// menu and another floater all cover a title bar for a moment, and reserving
/// space for them would shove every window aside each time one opened.
///
/// Because the clamp runs every frame it also **repairs** a position persisted
/// before the rule existed — which is how the quick-preferences panel came to
/// open at `[16, 0]` on one grid and stay there, undraggable, every session
/// after.
fn clamp_position(position: Vec2, size: Vec2, snap: Rect) -> Vec2 {
    let inline_min = snap.min.x + MIN_VISIBLE - size.x;
    let inline = position
        .x
        .clamp(inline_min, (snap.max.x - MIN_VISIBLE).max(inline_min));
    let block = position
        .y
        .clamp(snap.min.y, (snap.max.y - MIN_VISIBLE).max(snap.min.y));
    Vec2::new(inline, block)
}

/// Fit a window that has just opened onto `snap`, the screen minus its fixed
/// chrome — the reference's `LLFloaterView::adjustToFitScreen` on open. A
/// window `size` big whose resizable content area is `content` (`None` for one
/// that cannot be resized) and larger than `snap` gives up the excess down to
/// `min` on each axis; then it moves wholly inside `snap` where it fits, and to
/// `snap`'s leading top corner where it still does not. Answers the position
/// and the content size.
///
/// Only on open: afterwards [`clamp_position`] keeps a mere sliver on screen,
/// so a window can still be dragged partly off it. Without this a window
/// taller than a small screen opened with its footer — Preferences' OK and
/// Cancel — under the bottom toolbar, out of reach (found by the relog
/// end-to-end test at 1280×720).
fn fit_on_open(
    position: Vec2,
    size: Vec2,
    content: Option<Vec2>,
    min: Vec2,
    snap: Rect,
) -> (Vec2, Option<Vec2>) {
    let room = Vec2::new(snap.max.x - snap.min.x, snap.max.y - snap.min.y);
    let shrink = |content: f32, size: f32, room: f32, min: f32| {
        if size > room {
            (content - (size - room)).max(min).min(content)
        } else {
            content
        }
    };
    let fitted = content.map(|content| {
        Vec2::new(
            shrink(content.x, size.x, room.x, min.x),
            shrink(content.y, size.y, room.y, min.y),
        )
    });
    let size = match (content, fitted) {
        (Some(before), Some(after)) => {
            Vec2::new(size.x - (before.x - after.x), size.y - (before.y - after.y))
        }
        _ => size,
    };
    let inside = |at: f32, size: f32, low: f32, high: f32| {
        if size > high - low {
            low
        } else {
            at.clamp(low, high - size)
        }
    };
    (
        Vec2::new(
            inside(position.x, size.x, snap.min.x, snap.max.x),
            inside(position.y, size.y, snap.min.y, snap.max.y),
        ),
        fitted,
    )
}

/// The logical rect of a laid-out UI node — `ComputedNode` is physical and
/// `UiGlobalTransform` is a centre, so both are converted here rather than at
/// each use.
///
/// Per component, because the whole-`Vec2` operators are `glam`'s and the
/// workspace's `arithmetic_side_effects` lint fires on those — the same reason
/// [`logical_size`] spells its arithmetic out.
fn logical_rect(computed: &ComputedNode, transform: &UiGlobalTransform) -> Rect {
    let size = logical_size(computed);
    let inverse = computed.inverse_scale_factor();
    let centre = Vec2::new(
        transform.translation.x * inverse,
        transform.translation.y * inverse,
    );
    let half = Vec2::new(size.x / 2.0, size.y / 2.0);
    Rect {
        min: Vec2::new(centre.x - half.x, centre.y - half.y),
        max: Vec2::new(centre.x + half.x, centre.y + half.y),
    }
}

/// How much of an edge a chrome band must span before it counts as covering that
/// edge, as a fraction of the viewport.
///
/// Nearly all of it, because a *bar* is a thing that spans its edge: the menu bar
/// and the toolbar are full width, and a side bar runs the height between them.
/// A box that covers only part of an edge is one a window can be dragged out
/// from under, so it reserves nothing and the user keeps the room.
///
/// A band that does not reach across is not covering the side it touches, and
/// insisting it does is what makes this safe against **mid-layout** boxes: the
/// menu bar is spawned content-sized and stretched to the window width a frame
/// later, so for exactly one frame it measures as a tall narrow column — 4x316
/// in an 800x600 harness whose settled bar is 800x38. Reserving off that frame
/// shoved every window a third of the way down the screen and left it there,
/// because this clamp only ever pushes: the unrecoverable move the snap rect
/// exists to prevent, delivered by the snap rect. Found by the build-tools
/// tests, whose window silently stopped being where they clicked.
const CHROME_EDGE_SPAN: f32 = 0.9;

/// How close to an edge a chrome band must sit to count as anchored to it, in
/// logical pixels — a bar is flush against its edge, so this is slack for
/// rounding, not for placement.
const CHROME_EDGE_TOLERANCE: f32 = 1.0;

/// The screen minus every band of fixed chrome: the region a floater is confined
/// to.
///
/// A band is credited to the edge it is anchored to **and** spans, so a
/// full-width strip at the top raises the rect's top and one at the bottom
/// lowers its bottom; a full-height strip at either side does the same inline.
/// Anchored means flush against the edge, or against a band already credited
/// to it — the row of controls riding on the bottom toolbar is reserved
/// through the toolbar. A band that touches neither reserves nothing however
/// large it is — a window can always be dragged out from under something that
/// is not against an edge.
///
/// A degenerate result (chrome that would swallow the screen) falls back to the
/// whole viewport: a rect no window fits in would clamp every window to one
/// point, which is worse than the overlap it was avoiding.
///
/// Pure, over plain rects, because this is the part worth testing and a test
/// should not have to stand up a laid-out UI tree to reach it.
fn snap_rect_of(bands: &[Rect], viewport: Vec2) -> Rect {
    let screen = Rect {
        min: Vec2::ZERO,
        max: viewport,
    };
    let mut snap = screen;
    // A band rests on an edge, or on a band already reserved there (the row of
    // controls riding on the bottom toolbar): pass again while a pass still
    // moved an edge, which a stack of `n` bands needs at most `n` of.
    for _pass in 0..=bands.len() {
        let before = snap;
        for band in bands {
            let width = band.max.x - band.min.x;
            let height = band.max.y - band.min.y;
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            if width >= viewport.x * CHROME_EDGE_SPAN {
                if band.min.y <= snap.min.y + CHROME_EDGE_TOLERANCE
                    && band.max.y > snap.min.y
                    && band.min.y < viewport.y / 2.0
                {
                    snap.min.y = snap.min.y.max(band.max.y);
                } else if band.max.y >= snap.max.y - CHROME_EDGE_TOLERANCE
                    && band.min.y < snap.max.y
                    && band.max.y > viewport.y / 2.0
                {
                    snap.max.y = snap.max.y.min(band.min.y);
                }
            }
            if height >= viewport.y * CHROME_EDGE_SPAN {
                if band.min.x <= snap.min.x + CHROME_EDGE_TOLERANCE
                    && band.max.x > snap.min.x
                    && band.min.x < viewport.x / 2.0
                {
                    snap.min.x = snap.min.x.max(band.max.x);
                } else if band.max.x >= snap.max.x - CHROME_EDGE_TOLERANCE
                    && band.min.x < snap.max.x
                    && band.max.x > viewport.x / 2.0
                {
                    snap.max.x = snap.max.x.min(band.min.x);
                }
            }
        }
        if snap == before {
            break;
        }
    }
    if snap.max.x - snap.min.x < MIN_VISIBLE || snap.max.y - snap.min.y < MIN_VISIBLE {
        return screen;
    }
    snap
}

// ---------------------------------------------------------------------------
// Spawning
// ---------------------------------------------------------------------------

/// What a floater is created with. Everything the manager cannot derive: an id, a
/// title, where it opens, and which chrome it offers.
#[derive(Debug, Clone)]
pub struct FloaterSpec {
    /// The stable id (see [`Floater::id`]).
    pub id: &'static str,
    /// The title text.
    pub title: String,
    /// The opening position, in logical pixels (inline-start, block-start).
    pub position: Vec2,
    /// The content slot's starting size, in logical pixels, or `None` to size the
    /// window to its content. A resizable scroll-list window (the inventory) sets
    /// this so the grip can grow *and* shrink it; a plain panel leaves it `None`.
    pub default_size: Option<Vec2>,
    /// The smallest the grip may shrink the content area to, in logical pixels, or
    /// `None` for the bare `RESIZE_FLOOR`. Set it to whatever keeps this window's
    /// own chrome from spilling out (for the inventory, enough for the toolbar and
    /// search plus a few list rows).
    pub min_size: Option<Vec2>,
    /// A **preferred** dock host for this floater, docked into ahead of the shared
    /// [`DefaultDockHost`]. `None` (the default) uses the shared top-trailing host;
    /// a floater that wants to dock elsewhere (the Conversations floater, beside
    /// the nearby-chat bar) passes its own host here.
    pub dock_host: Option<Entity>,
    /// Which chrome to offer.
    pub caps: FloaterCaps,
}

/// The font size every [`FloaterSpec`]'s `default_size` and `min_size` are
/// written for, in logical pixels: the size the live windows build their
/// content at.
pub const SPEC_FONT_SIZE: f32 = 13.0;

impl FloaterSpec {
    /// This spec for content built at `font_size`: its `default_size` and
    /// `min_size` grown by how much larger than [`SPEC_FONT_SIZE`] the font is,
    /// so a window whose text, rows and fixed table columns all follow the font
    /// still holds them. A smaller font keeps the written sizes — the window's
    /// images, sliders and other fixed-size parts do not shrink with it.
    #[must_use]
    pub fn at_font_size(mut self, font_size: f32) -> Self {
        let scale = (font_size / SPEC_FONT_SIZE).max(1.0);
        let grow = |size: Vec2| size.mul_add(Vec2::splat(scale), Vec2::ZERO).round();
        self.default_size = self.default_size.map(grow);
        self.min_size = self.min_size.map(grow);
        self
    }
}

/// The entities a caller needs after spawning a floater.
#[derive(Debug, Clone, Copy)]
pub struct FloaterHandle {
    /// The floater root — carries [`Floater`] and [`UiPanelShown`]. Open / close
    /// it by setting `UiPanelShown`.
    pub root: Entity,
    /// The content slot to parent the window's own UI into.
    pub content: Entity,
    /// The title-bar text node. Exposed so a caller can bind it to a Fluent key
    /// (`i18n::Translated`) rather than a fixed [`FloaterSpec::title`]; the
    /// floater's own active/inactive recolour only touches its colour, not its
    /// text, so the two coexist.
    pub title_text: Entity,
}

/// Deferred first-open content for a floater that spawns only its **chrome**
/// at startup (`viewer-perf-ui-layout-per-frame-relayout`).
///
/// A hidden (`Display::None`) floater is skipped by taffy's layout maths but
/// still walked every frame by bevy_ui's unconditional traversals (layout
/// geometry, stack rebuild, clipping) and bevy_flair's style sweep — the live
/// census put ~2300 of ~2600 UI nodes inside startup-hidden floaters. So the
/// heavyweight ones build their content only when first opened: the Startup
/// spawn puts this component on the floater root, holding a registered
/// one-shot **content builder** (`commands.register_system(build_x_content)` —
/// a full system, so a builder can take whatever params it needs, e.g.
/// `Assets<Image>` for the world map) plus the chrome [`FloaterHandle`] to
/// build into.
///
/// [`build_deferred_floater_content`] runs the builder on the first
/// `UiPanelShown(true)` and removes this component — content is built **once**
/// and kept alive thereafter (floaters are build-once, update-in-place; a
/// close merely hides). The builder ends by inserting the module's `XUi`
/// resource, exactly as the old startup build did — consumers of those
/// resources already handle the pre-insert `None`, and data-driven populate
/// systems (the conversations tab strip, the People panes) poll for the
/// resource and start up on their own once it appears.
#[derive(Component, Debug, Clone, Copy)]
pub struct DeferredFloaterContent {
    /// The registered one-shot content builder, run with [`Self::handle`].
    pub builder: SystemId<In<FloaterHandle>>,
    /// The chrome handle the builder parents the content into.
    pub handle: FloaterHandle,
}

/// Build a deferred floater's content on its first open: on a [`UiPanelShown`]
/// flip to shown, run the registered builder once and drop the deferral
/// marker.
pub fn build_deferred_floater_content(
    mut commands: Commands,
    pending: Query<(Entity, &UiPanelShown, &DeferredFloaterContent), Changed<UiPanelShown>>,
) {
    for (entity, shown, deferred) in &pending {
        if !shown.0 {
            continue;
        }
        commands.entity(entity).remove::<DeferredFloaterContent>();
        commands.run_system_with(deferred.builder, deferred.handle);
    }
}

/// Where the `stack_seq`-th instance of a kind opens, given the kind's spec
/// position — each further instance steps down and along from the one before it
/// (the reference's `stackWith`), starting over after [`CASCADE_WRAP`].
fn cascade_position(base: Vec2, stack_seq: u32) -> Vec2 {
    // The modulo is what bounds the offset: `CASCADE_WRAP` is a non-zero
    // constant, so this can neither divide by zero nor leave `u16`.
    let steps = stack_seq % CASCADE_WRAP;
    let step = f32::from(u16::try_from(steps).unwrap_or(0)) * CASCADE_STEP;
    // Component-wise, because the whole-vector `+` is one of glam's overloaded
    // operators the workspace's `arithmetic_side_effects` lint fires on.
    Vec2::new(base.x + step, base.y + step)
}

/// Look up a live floater's root entity by its stable [`Floater::id`].
///
/// Finds the kind's **singleton** — a floater with no [`FloaterKey`]. The by-id
/// lookup is how the openers (bottom toolbar, top menu bar) reach a floater
/// whose module `XUi` resource does not exist yet: a deferred floater has
/// chrome (and so a [`Floater`]) from startup, but its resource only appears on
/// first open — an opener that waited for the resource could never perform that
/// first open.
///
/// A **keyed** kind has no singleton to find (its instances exist only while
/// their subject's window is open), so this returns `None` for one; reach those
/// with [`KeyedFloaters::instance`], and open them with the module's own
/// message (`OpenAvatarProfile`) rather than by id.
#[must_use]
pub fn floater_panel(floaters: &Query<(Entity, &Floater)>, id: &str) -> Option<Entity> {
    floaters
        .iter()
        .find_map(|(entity, floater)| (floater.id == id && floater.key.is_none()).then_some(entity))
}

/// The walk from a clicked node up to the window it lives in, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the parent links and the
/// floaters themselves.
///
/// The injected form of [`host_floater`], which every keyed window's observers
/// want: a press arrives with an entity, and the observer has to reach *its*
/// instance's state rather than a resource that could only hold one window's
/// worth.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct FloaterHost<'w, 's> {
    /// Parent links, walked up from the node the press landed on.
    parents: Query<'w, 's, &'static ChildOf>,
    /// The windows, so the walk knows when it has arrived.
    floaters: Query<'w, 's, (Entity, &'static Floater)>,
}

impl FloaterHost<'_, '_> {
    /// The floater `entity` lives in — see [`host_floater`].
    #[must_use]
    pub fn of(&self, entity: Entity) -> Option<Entity> {
        host_floater(entity, &self.parents, &self.floaters)
    }
}

/// The floater `entity` lives in — itself, or the nearest ancestor carrying a
/// [`Floater`].
///
/// The instance-aware answer to "which window did this click land in": a keyed
/// window's own observers and systems reach *their* instance's state by walking
/// up from the node they were given, rather than from a resource that could
/// only ever hold one window's worth.
#[must_use]
pub fn host_floater(
    entity: Entity,
    parents: &Query<&ChildOf>,
    floaters: &Query<(Entity, &Floater)>,
) -> Option<Entity> {
    core::iter::successors(Some(entity), |entity| {
        parents.get(*entity).ok().map(ChildOf::parent)
    })
    .find(|entity| floaters.get(*entity).is_ok())
}

/// **Who a picker belongs to**: the floater the control `requester` lives in,
/// and the [`FloaterKey`] a picker that window opened for `field` goes under.
///
/// Both answers come out of the same walk up the tree, and every picker needs
/// both. The entity becomes the picker's [`FloaterOwner`], so it closes with the
/// window it is answering for. The key is what stops two instances of one window
/// — About Region is one per region, About Land one per parcel — from sharing a
/// single picker and fighting over its answer: a control's own name is the same
/// in both instances, so the *window's* identity has to be in the key too.
///
/// # Why the key is the opener's identity and not its entity
///
/// A floater's kind and [`FloaterKey`] name it in a way a person can read in the
/// window's `Name`, and they survive a panel being rebuilt in place — so
/// pressing Add again after a rebuild finds the picker already open rather than
/// stacking a second one over it. An entity id would do neither.
///
/// # A picker persists no geometry
///
/// It could not, even if that were wanted: keying on the opener would file one
/// settings entry per region or parcel ever visited, which is the reason a
/// [`FloaterKey`] persists nothing in the first place. And a transient dialog is
/// the wrong thing to restore anyway — an experience picker that remembered it
/// was open reopened itself at the next login, over a world nobody had asked it
/// about.
#[must_use]
pub fn picker_identity(
    requester: Entity,
    field: &str,
    parents: &Query<&ChildOf>,
    floaters: &Query<(Entity, &Floater)>,
) -> (Option<Entity>, FloaterKey) {
    let Some(owner) = host_floater(requester, parents, floaters) else {
        // Opened by something that is in no window at all — a menu bar item, a
        // pie menu. There is only one of those, so the field alone tells its
        // pickers apart, and there is no owner to close with.
        return (None, FloaterKey::subject(&field));
    };
    let key = match floaters.get(owner).map(|(_entity, floater)| floater) {
        Ok(floater) => match floater.key() {
            Some(instance) => {
                FloaterKey::subject(&format!("{}/{}/{field}", floater.id, instance.as_str()))
            }
            None => FloaterKey::subject(&format!("{}/{field}", floater.id)),
        },
        Err(_) => FloaterKey::subject(&field),
    };
    (Some(owner), key)
}

/// What [`KeyedFloaters::open`] did.
#[derive(Debug, Clone, Copy)]
pub enum KeyedFloaterOpen {
    /// This subject's window was already open (or closed but alive): it was
    /// shown and raised, and its content is already built. The instance root.
    Existing(Entity),
    /// A new instance was spawned for this subject — **build its content into
    /// this handle**, and insert whatever per-instance state the window keeps
    /// on [`FloaterHandle::root`].
    Spawned(FloaterHandle),
}

impl KeyedFloaterOpen {
    /// The instance's root entity, however it was reached.
    #[must_use]
    pub const fn root(&self) -> Entity {
        match *self {
            Self::Existing(root) => root,
            Self::Spawned(handle) => handle.root,
        }
    }
}

/// **Open a floater per subject** — the keyed half of the manager, and the
/// scaffold behind "a second resident's profile opens its own window".
///
/// The reference's `LLFloaterReg::showInstance(name, key)`: a window is looked
/// up by its kind *and* its [`FloaterKey`], reused when that subject already
/// has one open, and spawned when it does not. Injected as one system
/// parameter because opening needs four things at once — the spawn, the UI
/// root, the lookup over live instances, and the raise — and a consumer that
/// held them separately would be re-deriving the same lookup in every window
/// that opens per subject.
///
/// A keyed instance is **transient**: closing it despawns it (see
/// `apply_floater_commands`), so its per-instance state goes with it and the
/// next open of that subject starts fresh. That is what makes per-instance
/// state a component on the window rather than a resource beside it.
#[derive(bevy::ecs::system::SystemParam)]
pub struct KeyedFloaters<'w, 's> {
    /// The spawn / insert sink for a new instance.
    commands: Commands<'w, 's>,
    /// The UI root every free-floating window hangs off.
    root: Res<'w, UiRoot>,
    /// Every live floater: the instance lookup, the cascade, the open flag and
    /// the raise.
    floaters: Query<
        'w,
        's,
        (
            Entity,
            &'static Floater,
            &'static mut UiPanelShown,
            &'static mut GlobalZIndex,
        ),
    >,
    /// The z-order high-water mark the raise takes its next value from.
    z_top: ResMut<'w, FloaterZTop>,
    /// The front-most window, so a just-opened one is the active one.
    active: ResMut<'w, ActiveFloater>,
}

impl core::fmt::Debug for KeyedFloaters<'_, '_> {
    /// Hand-written because a system parameter's fields are the world's own
    /// access handles — `Commands` and a `MessageWriter` have no useful `Debug`
    /// — so the derive could print nothing better than this line anyway.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KeyedFloaters")
            .field("live", &self.floaters.iter().len())
            .finish_non_exhaustive()
    }
}

impl KeyedFloaters<'_, '_> {
    /// The live instance of `id` showing `key`, if there is one.
    #[must_use]
    pub fn instance(&self, id: &str, key: &FloaterKey) -> Option<Entity> {
        self.floaters
            .iter()
            .find_map(|(entity, floater, _shown, _z)| {
                floater.is_instance(id, key).then_some(entity)
            })
    }

    /// Open `spec`'s window **for `key`**: reuse this subject's instance when
    /// it exists, spawn one cascaded off the kind's other windows when it does
    /// not. Either way the window ends up shown and front-most.
    ///
    /// The raise is done here rather than by writing a [`FloaterCommand`]: a
    /// just-spawned window is not in the world yet this frame, so the manager's
    /// command pass would find nothing to raise and the new window would open
    /// *behind* the one already up — which is exactly the "did it even open?"
    /// this scaffold exists to stop.
    ///
    /// # Order your open system after [`FloaterSystems::Commands`]
    ///
    /// Because this raise bypasses the command pass, it must happen *after* it:
    /// the click that opens a window usually also raises the window it landed
    /// in (a group row inside a resident's profile does both), and the later of
    /// the two raises wins. Opening first means the click's raise lands on top
    /// of the window it just opened. See [`FloaterSystems`].
    pub fn open(&mut self, spec: FloaterSpec, key: FloaterKey) -> KeyedFloaterOpen {
        if let Some((entity, mut shown, mut z)) =
            self.floaters
                .iter_mut()
                .find_map(|(entity, floater, shown, z)| {
                    floater
                        .is_instance(spec.id, &key)
                        .then_some((entity, shown, z))
                })
        {
            if !shown.0 {
                shown.0 = true;
            }
            let raised = self.z_top.next();
            if z.0 != raised {
                z.0 = raised;
            }
            self.active.0 = Some(entity);
            return KeyedFloaterOpen::Existing(entity);
        }
        // One past the newest live instance of this kind — the reference's
        // "last floater in group", so a window opened after two others stacks
        // below both even if the first has since been closed.
        let stack_seq = self
            .floaters
            .iter()
            .filter(|(_entity, floater, _shown, _z)| floater.id == spec.id && floater.key.is_some())
            .map(|(_entity, floater, _shown, _z)| floater.stack_seq.saturating_add(1))
            .max()
            .unwrap_or(0);
        let handle =
            spawn_keyed_floater(&mut self.commands, self.root.0, spec, Some(key), stack_seq);
        self.commands
            .entity(handle.root)
            .insert((UiPanelShown(true), GlobalZIndex(self.z_top.next())));
        self.active.0 = Some(handle.root);
        KeyedFloaterOpen::Spawned(handle)
    }
}

/// Run-condition builder: `true` while the floater with the stable id `id`
/// exists and is shown (`UiPanelShown(true)`), `false` before its first spawn
/// and while it is closed — the shared gate for a floater's per-frame
/// view-refresh systems, so a closed panel costs no dispatch at all.
///
/// The gate is per **kind**, not per instance: for a keyed window it passes
/// while *any* instance is open, which is what its consumers want — a system
/// that refreshes every open profile has to run while at least one is up, and
/// then iterates the instances itself.
///
/// A `run_if`-skipped system keeps its change-detection ticks, so model
/// changes accumulating while the floater is hidden fold into one catch-up
/// run on the open transition — no explicit dirty flag is needed.
///
/// Setting `SL_VIEWER_DISABLE_PANEL_GATE` (checked once, at registration)
/// makes every gate pass unconditionally — the A/B toggle for comparing
/// against the ungated pre-change scheduling, in the same spirit as the
/// other `SL_VIEWER_DISABLE_*` render toggles.
pub fn floater_shown(id: &'static str) -> impl FnMut(Query<(&Floater, &UiPanelShown)>) -> bool {
    let disabled = std::env::var_os("SL_VIEWER_DISABLE_PANEL_GATE").is_some();
    move |floaters: Query<(&Floater, &UiPanelShown)>| {
        disabled
            || floaters
                .iter()
                .any(|(floater, shown)| floater.id == id && shown.0)
    }
}

/// Toggle the floater with the given stable id, when its chrome exists — the
/// shared open/close primitive for every by-id opener (toolbar, menu bar,
/// module-internal open paths).
pub fn toggle_floater(
    floaters: &Query<(Entity, &Floater)>,
    panels: &mut Query<&mut UiPanelShown>,
    id: &str,
) {
    if let Some(panel) = floater_panel(floaters, id)
        && let Ok(mut shown) = panels.get_mut(panel)
    {
        shown.0 = !shown.0;
    }
}

/// Show the floater with the given stable id, when its chrome exists — the
/// open-without-closing primitive for a menu entry that targets something
/// *inside* a floater (the block list lives in a tab of the conversations
/// window, so "Block List" must open that window, never close it).
pub fn show_floater(
    floaters: &Query<(Entity, &Floater)>,
    panels: &mut Query<&mut UiPanelShown>,
    id: &str,
) {
    if let Some(panel) = floater_panel(floaters, id)
        && let Ok(mut shown) = panels.get_mut(panel)
        && !shown.0
    {
        shown.0 = true;
    }
}

/// **Spawn a live floater** under `root`, starting hidden.
///
/// Lays out the shared chrome (`build_floater_chrome`), then makes it live: an
/// absolute [`LogicalInset`] at the spec's position, the [`Floater`] state, a
/// `GlobalZIndex` for the z-order, `Pickable` so it takes clicks off the world
/// behind it, and the drag / press / button observers. Starts closed
/// (`UiPanelShown(false)`) — the opener (e.g. the inventory toggle) shows it.
///
/// This spawns the kind's **singleton**. A window that opens once per subject
/// spawns its instances through [`KeyedFloaters::open`], which is the caller
/// [`spawn_keyed_floater`] exists for.
pub fn spawn_floater(commands: &mut Commands, root: Entity, spec: FloaterSpec) -> FloaterHandle {
    spawn_keyed_floater(commands, root, spec, None, 0)
}

/// **Spawn one instance of a keyed floater** — [`spawn_floater`] with a
/// [`FloaterKey`] and a place in its kind's cascade.
///
/// Prefer [`KeyedFloaters::open`], which finds an existing instance first,
/// works out the cascade and raises the window; this is the raw spawn behind
/// it, exposed for tests and for a consumer that has already done that lookup.
pub fn spawn_keyed_floater(
    commands: &mut Commands,
    root: Entity,
    spec: FloaterSpec,
    key: Option<FloaterKey>,
    stack_seq: u32,
) -> FloaterHandle {
    let font = UiFont::Sans.at(CHROME_FONT_SIZE);
    // A free function has no world access, so the chrome spawns in the
    // skinless fallback colours and the `.sk-*` classes below repaint it from
    // the live skin on the next style pass.
    let fallback = SkinPalette::default();
    let position = cascade_position(spec.position, stack_seq);
    // An instance carries its key in its `Name`, so the harness (and a person
    // reading an entity dump) can tell two profiles apart.
    let name = match key.as_ref() {
        Some(key) => format!("floater:{}#{}", spec.id, key.as_str()),
        None => format!("floater:{}", spec.id),
    };
    let floater = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                // Content-driven: the window is as wide and tall as its content
                // needs (convention 2). Manual resize adds a `min_*` floor later.
                ..column(Val::ZERO)
            },
            LogicalInset(LogicalRect {
                inline_start: Val::Px(position.x),
                block_start: Val::Px(position.y),
                ..LogicalRect::AUTO
            }),
            LogicalBorder(LogicalRect::all(Val::Px(1.0))),
            // The skinless fallback; `.sk-floater` repaints both from the
            // live skin's surface tokens.
            BorderColor::all(fallback.surface_border),
            BackgroundColor(fallback.surface_bg),
            ClassList::new_with_classes([FLOATER_CLASS]),
            GlobalZIndex(0),
            // Opaque to picking, so a click on the floater does not fall through to
            // the world, and hoverable so its own buttons receive events.
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            UiPanelShown(false),
            FloaterWasShown(false),
            // A free window is a layout root of its own: a change inside it
            // re-lays-out only this window, and a change anywhere else in the
            // UI does not re-lay-out it. `dock` takes this off (a docked
            // window is part of its host's flow) and `tear_off` puts it back.
            IndependentLayout,
            Floater {
                id: spec.id,
                key,
                stack_seq,
                position,
                content_size: spec.default_size,
                minimized: false,
                docked_in: None,
                last_host: None,
                preferred_host: spec.dock_host,
                min_size: spec.min_size.unwrap_or(RESIZE_FLOOR),
                caps: spec.caps,
                fit_pending: false,
            },
            Name::new(name),
            ChildOf(root),
        ))
        .id();

    // Any press anywhere on the floater raises it (the reference brings a floater
    // to front on any mouse-down). Child presses bubble up to this root observer;
    // the root entity is captured rather than read off the event, because a
    // bubbled `Pointer` keeps the *original* hit entity in `.entity`, not the
    // ancestor the observer is attached to.
    commands.entity(floater).observe(
        move |press: On<PointerPress>, mut commands: MessageWriter<FloaterCommand>| {
            if press.button == PointerButton::Primary {
                commands.write(FloaterCommand {
                    floater,
                    op: FloaterOp::BringToFront,
                });
            }
        },
    );

    let parts = build_floater_chrome(commands, floater, &spec.title, font.clone(), spec.caps);
    // A window, named by its title — which a caller may rebind to a Fluent key
    // after the spawn, and the name follows it.
    commands.entity(floater).insert((
        parts,
        Semantic::new(Role::Window).labelled_by(parts.title_text),
    ));

    // Make the chrome live: the drag handle moves the floater (or tears it off a
    // host), the grip resizes it, and each button raises then acts. Each observer
    // captures the floater root by `move`, so it is correct however deep in the
    // chrome the pointer actually landed.
    let title_bar = parts.title_bar;
    commands.entity(title_bar).observe(
        move |drag: On<PointerDrag>,
              mut floaters: Query<&mut Floater>,
              disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
              direction: Res<UiDirection>,
              mut commands: MessageWriter<FloaterCommand>| {
            if chrome_refused(&disabled, floater, title_bar) {
                return;
            }
            drag_title(floater, &drag, &mut floaters, *direction, &mut commands);
        },
    );
    if let Some(handle) = parts.resize_handle {
        let content = parts.content;
        commands
            .entity(handle)
            .observe(
                move |_drag: On<PointerDragStart>,
                      mut floaters: Query<&mut Floater>,
                      disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
                      computed: Query<&ComputedNode>| {
                    if chrome_refused(&disabled, floater, handle) {
                        return;
                    }
                    seed_content_size(floater, content, &mut floaters, &computed);
                },
            )
            .observe(
                move |drag: On<PointerDrag>,
                      mut floaters: Query<&mut Floater>,
                      disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
                      direction: Res<UiDirection>,
                      mut commands: MessageWriter<FloaterCommand>| {
                    if chrome_refused(&disabled, floater, handle) {
                        return;
                    }
                    drag_resize(floater, &drag, &mut floaters, *direction, &mut commands);
                },
            );
    }
    for (button, op) in [
        (parts.dock_button, FloaterOp::ToggleDock),
        (parts.minimize_button, FloaterOp::ToggleMinimize),
        (parts.close_button, FloaterOp::Close),
    ] {
        let Some(button) = button else {
            continue;
        };
        commands.entity(button).observe(
            move |press: On<PointerPress>,
                  disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
                  mut commands: MessageWriter<FloaterCommand>| {
                if press.button != PointerButton::Primary {
                    return;
                }
                // Raise first (any mouse-down brings a floater to front), then act.
                // The raise is deliberately *outside* the disabled check: bringing a
                // window to the front is not a change to it, and the root observer
                // above raises on any press anyway, so skipping it here would only
                // make the chrome behave differently from the floater's own body.
                commands.write(FloaterCommand {
                    floater,
                    op: FloaterOp::BringToFront,
                });
                if chrome_refused(&disabled, floater, button) {
                    return;
                }
                commands.write(FloaterCommand { floater, op });
            },
        );
    }

    FloaterHandle {
        root: floater,
        content: parts.content,
        title_text: parts.title_text,
    }
}

/// Whether a chrome gesture is refused because the floater — or the piece of
/// chrome it was made on — is [disabled](bevy::ui::InteractionDisabled).
///
/// Bevy's marker is advisory, so each widget enforces it in its own observers.
/// Both ends are checked, so a consumer can freeze a whole window (the marker on
/// the root) or take away one affordance (the marker on that button, the title
/// bar or the grip) without touching [`FloaterCaps`] — which is the *build-time*
/// answer to the same question and removes the chrome outright.
///
/// The target is the entity the observer is *attached to*, captured by `move`,
/// not the event's `.entity`: a bubbled `Pointer` reports the original hit, which
/// for a title-bar drag is usually the title text rather than the bar.
fn chrome_refused(
    disabled: &Query<(), With<bevy::ui::InteractionDisabled>>,
    floater: Entity,
    target: Entity,
) -> bool {
    disabled.contains(floater) || disabled.contains(target)
}

/// The title-bar drag body, shared by the observer closure: move the floater with
/// the pointer, or tear it off its host once dragged past the slop.
fn drag_title(
    floater: Entity,
    drag: &PointerDrag,
    floaters: &mut Query<&mut Floater>,
    direction: UiDirection,
    commands: &mut MessageWriter<FloaterCommand>,
) {
    if drag.button != PointerButton::Primary {
        return;
    }
    let Ok(mut state) = floaters.get_mut(floater) else {
        return;
    };
    if state.docked_in.is_some() {
        if drag.distance.length() > TEAROFF_SLOP {
            commands.write(FloaterCommand {
                floater,
                op: FloaterOp::ToggleDock,
            });
        }
        return;
    }
    state.position = drag_position(state.position, drag.delta, direction);
}

/// Seed a floater's content size from the content slot's measured size on the
/// first grip press, so a content-driven window starts resizing from where it
/// already is rather than jumping. A window that was given a
/// [`FloaterSpec::default_size`] already has one and is left alone.
fn seed_content_size(
    floater: Entity,
    content: Entity,
    floaters: &mut Query<&mut Floater>,
    computed: &Query<&ComputedNode>,
) {
    let Ok(mut state) = floaters.get_mut(floater) else {
        return;
    };
    if state.content_size.is_none()
        && let Ok(node) = computed.get(content)
    {
        state.content_size = Some(logical_size(node));
    }
}

/// The grip drag body: grow / shrink the manual size, or tear the floater off its
/// host first (the reference undocks on resize).
fn drag_resize(
    floater: Entity,
    drag: &PointerDrag,
    floaters: &mut Query<&mut Floater>,
    direction: UiDirection,
    commands: &mut MessageWriter<FloaterCommand>,
) {
    if drag.button != PointerButton::Primary {
        return;
    }
    let Ok(mut state) = floaters.get_mut(floater) else {
        return;
    };
    if state.docked_in.is_some() {
        commands.write(FloaterCommand {
            floater,
            op: FloaterOp::ToggleDock,
        });
        return;
    }
    let current = state.content_size.unwrap_or(state.min_size);
    let floor = state.min_size;
    state.content_size = Some(resize_size(current, drag.delta, direction, floor));
}

/// Which chrome a floater offers — carried by [`FloaterSpec`] and stored on the
/// [`Floater`], and read by the layout systems (a hidden grip, a guarded close).
#[expect(
    clippy::struct_excessive_bools,
    reason = "these are four independent, orthogonal capability toggles — resize, minimize, close, \
              dock — that a floater genuinely has in any combination; the reference (LLFloater) \
              carries them as the same set of independent flags, and a bitfield or enum would only \
              obscure four plainly-named yes/no capabilities"
)]
#[derive(Debug, Clone, Copy)]
pub struct FloaterCaps {
    /// Build / offer the resize grip.
    pub resizable: bool,
    /// Build / offer the minimize button.
    ///
    /// Take it from the reference window the floater ports: true unless that
    /// window's XUI file says `can_minimize="false"`. A registered floater
    /// names that file in its [`ReferenceFloater`], and the registry's test
    /// fails when the two disagree.
    pub minimizable: bool,
    /// Build / offer the close button (and honour `Ctrl+W`).
    pub closable: bool,
    /// Build / offer the dock / tear-off button.
    pub dockable: bool,
}

/// **Build the shared chrome** — the title bar, its buttons, the content slot and
/// the resize grip — as ordinary nodes under `parent`.
///
/// The half that is identical for the live floater and the static specimen, so the
/// harness sweeps the layout the viewer ships. It attaches **no** observers, no
/// absolute placement and nothing that needs the plugin: those are the live
/// [`spawn_floater`]'s job. Every text node is a plain child of a padded box (no
/// padding on the `Text` itself — the measure bug), and the buttons size to their
/// glyph so the font-size sweep grows them rather than clipping.
fn build_floater_chrome(
    commands: &mut Commands,
    parent: Entity,
    title: &str,
    font: TextFont,
    caps: FloaterCaps,
) -> FloaterParts {
    // As in `spawn_floater`: the skinless fallback, repainted by the classes
    // (and, for the title, by `highlight_active_floater`).
    let fallback = SkinPalette::default();
    let title_bar = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                // The title takes the leading edge and the button cluster the
                // trailing one, whatever the window's width — so the chrome sits
                // top-trailing (top-right under LTR) as the reference does, not
                // bunched after the title. The title bar is stretched to the
                // window's width by the root column's `align_items: stretch`, which
                // is what gives `SpaceBetween` a width to distribute across.
                justify_content: JustifyContent::SpaceBetween,
                column_gap: Val::Px(12.0),
                ..row(Val::Px(4.0))
            },
            // The reference insets the title ~14 px from the leading edge; the
            // trailing side leaves room for the buttons. Logical, so it mirrors.
            LogicalPadding(LogicalRect {
                inline_start: Val::Px(14.0),
                inline_end: Val::Px(6.0),
                block_start: Val::Px(4.0),
                block_end: Val::Px(4.0),
            }),
            ClassList::new_with_classes([TITLE_BAR_CLASS]),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("floater-title-bar"),
            ChildOf(parent),
        ))
        .id();
    let title_text = commands
        .spawn((
            Text::new(title.to_owned()),
            font.clone(),
            // Focus is a class now (`highlight_active_floater` adds and removes
            // `FRONTMOST_TEXT_CLASS`), so the skin owns both states. The old note
            // here said a class `color` would beat the Rust-painted value and
            // flatten the distinction — true while Rust was the writer, which
            // it no longer is.
            ClassList::new_with_classes([TITLE_TEXT_CLASS]),
            Name::new("floater-title"),
            ChildOf(title_bar),
        ))
        .id();

    // The button cluster, in text order leading → trailing: dock, minimize, close
    // — so close is the trailing-most (right-most under LTR), the reference's
    // order, with the far-right slot the close box.
    let cluster = commands
        .spawn((
            Node {
                ..row(Val::Px(4.0))
            },
            Name::new("floater-buttons"),
            ChildOf(title_bar),
        ))
        .id();
    let (dock_button, dock_glyph) = if caps.dockable {
        let (button, glyph) = chrome_button(commands, cluster, glyph::DOCK, font.clone(), "dock");
        (Some(button), Some(glyph))
    } else {
        (None, None)
    };
    let (minimize_button, minimize_glyph) = if caps.minimizable {
        let (button, glyph) =
            chrome_button(commands, cluster, glyph::MINIMIZE, font.clone(), "minimize");
        (Some(button), Some(glyph))
    } else {
        (None, None)
    };
    let close_button = if caps.closable {
        let (button, _glyph) =
            chrome_button(commands, cluster, glyph::CLOSE, font.clone(), "close");
        Some(button)
    } else {
        None
    };

    // The content slot the consumer fills. Its own padding and gap; hidden when the
    // floater is minimized. **Clips its overflow**: a window is a boundary, so a
    // child that ends up outside it (a resized-narrow toolbar, say) must be cut off
    // at the edge, never left rendering out in space beyond the window.
    let content = commands
        .spawn((
            Node {
                overflow: Overflow::clip(),
                ..column(Val::Px(6.0))
            },
            LogicalPadding(LogicalRect::all(Val::Px(8.0))),
            Name::new("floater-content"),
            ChildOf(parent),
        ))
        .id();

    // The resize grip, absolute at the trailing-bottom corner (mirrored via the
    // logical inset), drawn over the content. A small padded glyph, content-sized.
    let resize_handle = if caps.resizable {
        Some(
            commands
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        padding: UiRect::all(Val::Px(2.0)),
                        ..default()
                    },
                    LogicalInset(LogicalRect {
                        inline_end: Val::Px(0.0),
                        block_end: Val::Px(0.0),
                        ..LogicalRect::AUTO
                    }),
                    Pickable {
                        should_block_lower: true,
                        is_hoverable: true,
                    },
                    Name::new("floater-resize"),
                    ChildOf(parent),
                ))
                .with_child((
                    glyph::glyph_host(glyph::RESIZE, font, [RESIZE_GRIP_CLASS]),
                    TextColor(fallback.text_muted),
                ))
                .id(),
        )
    } else {
        None
    };

    FloaterParts {
        title_bar,
        title_text,
        content,
        close_button,
        resize_handle,
        minimize_button,
        minimize_glyph,
        dock_button,
        dock_glyph,
    }
}

/// Spawn one chrome button (a small padded box with a centred glyph) under
/// `parent`, returning the box and its glyph host. `slot` names the mark; the
/// skin draws it.
fn chrome_button(
    commands: &mut Commands,
    parent: Entity,
    slot: &'static str,
    font: TextFont,
    name: &str,
) -> (Entity, Entity) {
    // The skinless fallback; the two classes below repaint box and glyph.
    let fallback = SkinPalette::default();
    let button = commands
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(fallback.glyph_button_bg),
            ClassList::new_with_classes([FLOATER_BUTTON_CLASS]),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new(format!("floater-button:{name}")),
            // It shows only a glyph, which names nothing: a screen reader
            // says "Close", not "✕".
            Semantic::new(Role::Button).name_key(format!("floater-chrome-{name}")),
            ChildOf(parent),
        ))
        .id();
    let glyph = commands
        .spawn((
            glyph::glyph_host(slot, font, [CHROME_GLYPH_CLASS]),
            TextColor(fallback.text_primary),
            ChildOf(button),
        ))
        .id();
    (button, glyph)
}

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

/// The floater stack one chrome command restacks, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): raising, closing, docking
/// and tearing off all move the same four things together.
#[derive(bevy::ecs::system::SystemParam)]
struct FloaterStack<'w, 's> {
    /// The floaters themselves.
    floaters: Query<'w, 's, &'static mut Floater>,
    /// Their z-order.
    z_indices: Query<'w, 's, &'static mut GlobalZIndex>,
    /// The top of the stack, handed out on a raise.
    z_top: ResMut<'w, FloaterZTop>,
    /// Which floater is active (highlighted, and the keyboard's).
    active: ResMut<'w, ActiveFloater>,
}

/// Where a floater is parented, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the UI root a torn-off
/// floater returns to, and the shared host a dock falls back to.
#[derive(bevy::ecs::system::SystemParam)]
struct FloaterParents<'w> {
    /// The shared default dock host.
    dock_host: Res<'w, DefaultDockHost>,
    /// The UI root a torn-off floater reparents to.
    root: Res<'w, UiRoot>,
}

/// Carry out the chrome commands: raise / close / minimize / dock.
fn apply_floater_commands(
    mut messages: MessageReader<FloaterCommand>,
    mut commands: Commands,
    mut stack: FloaterStack,
    mut panels: Query<&mut UiPanelShown>,
    guards: Query<&FloaterCloseGuard>,
    mut held_back: MessageWriter<FloaterCloseRequested>,
    parents: FloaterParents,
) {
    for command in messages.read() {
        let Ok(mut floater) = stack.floaters.get_mut(command.floater) else {
            continue;
        };
        match command.op {
            FloaterOp::BringToFront => {
                // A docked floater is in its host's flow and does not restack.
                if floater.docked_in.is_none() {
                    raise(command.floater, &mut stack.z_indices, &mut stack.z_top);
                }
                stack.active.0 = Some(command.floater);
            }
            FloaterOp::Close | FloaterOp::CloseNow => {
                // Not the person's to close, but still its feature's: a window
                // without an X ends by its own buttons.
                if command.op == FloaterOp::Close && !floater.caps.closable {
                    continue;
                }
                // A window holding work closing would lose asks first — and
                // only for the refusable `Close`, so the answer to its own
                // question (`CloseNow`) is not asked again. Nothing is touched
                // here — not the active floater, not the panel flag — because a
                // close that has only been *asked for* must leave the window
                // usable if the answer turns out to be "no".
                if command.op == FloaterOp::Close
                    && guards.get(command.floater).is_ok_and(|guard| guard.armed)
                {
                    held_back.write(FloaterCloseRequested {
                        floater: command.floater,
                    });
                    continue;
                }
                if stack.active.0 == Some(command.floater) {
                    stack.active.0 = None;
                }
                // A **keyed** instance is transient: it exists because a subject
                // was opened, so closing it ends it, exactly as the reference
                // destroys a non-single-instance floater on close. Everything it
                // held — its per-instance state components, its content, its
                // observers — goes with the entity, and re-opening that subject
                // starts from the grid's replies again rather than from whatever
                // a hidden shell had accumulated. A singleton merely hides: its
                // content is built once and kept (floaters are build-once,
                // update-in-place).
                if floater.key.is_some() {
                    commands.entity(command.floater).despawn();
                    continue;
                }
                if let Ok(mut shown) = panels.get_mut(command.floater) {
                    shown.0 = false;
                }
                // A consumer that tracks its own open state observes the
                // `UiPanelShown` change above (the inventory window does), so no
                // separate close event is needed.
            }
            FloaterOp::ToggleMinimize => {
                if floater.caps.minimizable {
                    floater.minimized = !floater.minimized;
                }
            }
            FloaterOp::ToggleDock => {
                if !floater.caps.dockable {
                    continue;
                }
                if floater.docked_in.is_some() {
                    tear_off(
                        command.floater,
                        &mut floater,
                        &mut commands,
                        parents.root.0,
                        &mut stack.z_indices,
                        &mut stack.z_top,
                    );
                    stack.active.0 = Some(command.floater);
                } else if let Some(host) = floater
                    .preferred_host
                    .or(floater.last_host)
                    .or(parents.dock_host.0)
                {
                    // Dock into this floater's own preferred host if it has one,
                    // else the last host it was docked in (the reference's
                    // `mLastHostHandle`), else the shared default host.
                    dock(
                        command.floater,
                        &mut floater,
                        &mut commands,
                        host,
                        &mut stack.z_indices,
                    );
                    // A just-docked floater is the one the user acted on, so keep
                    // it active rather than leaving the highlight on nothing.
                    stack.active.0 = Some(command.floater);
                }
            }
        }
    }
}

/// **Opening a window raises it.** Every floater that went from hidden to shown
/// this frame is brought to the front and made active.
///
/// This exists because the alternative was a bug we kept re-writing: a button
/// in one window opens another, and the *click* that pressed the button has
/// already raised the window it landed in (the root observer's
/// [`FloaterOp::BringToFront`]). A feature that merely flips the other window's
/// [`UiPanelShown`] therefore opens it **behind** the window that asked for it —
/// the picker you just summoned sits under the panel whose Add you pressed.
/// Every such feature could remember to write its own raise; several did,
/// several did not, and nothing made the difference visible until someone opened
/// the window.
///
/// So the raise belongs to the manager, not to the feature: a floater becoming
/// visible *is* the event that should raise it, whoever made it visible and
/// however. [`KeyedFloaters`] keeps raising directly as well — it must, because
/// a keyed window can be opened while already shown (a second click on the same
/// subject), which is not an edge this pass can see.
///
/// Runs in `PostUpdate`, before the UI stack pass reads the z-order, so it sees
/// every flip made anywhere in `Update`: a feature's open system cannot end up
/// scheduled after it and lose a frame.
fn raise_floaters_on_open(
    mut floaters: Query<(Entity, &UiPanelShown, &mut FloaterWasShown, &mut Floater)>,
    mut z_indices: Query<&mut GlobalZIndex>,
    mut z_top: ResMut<FloaterZTop>,
    mut active: ResMut<ActiveFloater>,
) {
    for (entity, shown, mut was_shown, mut floater) in &mut floaters {
        if was_shown.0 == shown.0 {
            continue;
        }
        was_shown.0 = shown.0;
        if !shown.0 {
            continue;
        }
        // Fitted onto the screen once it has been laid out open.
        floater.fit_pending = true;
        // A docked floater is in its host's flow and does not restack — the
        // same exemption [`FloaterOp::BringToFront`] makes.
        if floater.docked_in.is_none() {
            raise(entity, &mut z_indices, &mut z_top);
        }
        active.0 = Some(entity);
    }
}

/// **A window closes with the one that opened it.** Every floater carrying a
/// [`FloaterOwner`] whose owner has despawned, or is no longer shown, is closed
/// through the ordinary [`FloaterOp::Close`].
///
/// Going through the command rather than despawning directly is what makes this
/// one pass enough for both kinds of window: a keyed picker is despawned by the
/// close (so its per-instance state and its outstanding search go with it),
/// while a singleton is merely hidden — and either way a feature watching for
/// its own window's close sees the same thing it always did.
///
/// An owner that *hides* counts as gone for the same reason one that despawns
/// does: a singleton opener is never despawned, so hiding is the only signal it
/// can give, and a picker left up over a closed Preferences window is the bug
/// this pass exists to stop.
///
/// It writes the **unrefusable** [`FloaterOp::CloseNow`]: a
/// [`FloaterCloseGuard`] asks the person about work they would lose, and the
/// window that work was *for* is the thing that just went away — there is
/// nothing left to answer. It also has to: this pass runs every frame an owned
/// window is up, so a held-back close would re-ask forever.
///
/// # Why `PostUpdate`, beside the raise
///
/// The command it writes is carried out in the **next** frame's command pass,
/// which is what a window watching for its own close needs: several of them
/// read [`FloaterOp::Close`] before that pass to answer whoever was waiting
/// (the texture picker reverts an uncommitted preview that way), and a command
/// written *inside* `Update` would reach the despawn before some of those
/// readers reached the command. A frame of latency on a close nobody asked for
/// is invisible; a lost revert is a wrongly-textured object.
fn close_owned_floaters(
    owned: Query<(Entity, &FloaterOwner, &UiPanelShown), With<Floater>>,
    owners: Query<&UiPanelShown, With<Floater>>,
    mut commands: MessageWriter<FloaterCommand>,
) {
    for (entity, owner, shown) in &owned {
        if !shown.0 {
            continue;
        }
        // `Err` is the despawned owner; `false` the hidden one.
        if owners.get(owner.0).is_ok_and(|shown| shown.0) {
            continue;
        }
        commands.write(FloaterCommand {
            floater: entity,
            op: FloaterOp::CloseNow,
        });
    }
}

/// Pack the free floaters' paint orders back down to `1..=N`, in their current
/// order, once the high-water mark has passed [`FLOATER_Z_RENUMBER_AT`].
///
/// Only the *order* of the windows means anything, so renumbering is invisible —
/// and it is what keeps every window under the planes drawn over them (see
/// [`FLOATER_Z_CEILING`]). A floater still at 0 has never been raised and stays
/// there; a docked one carries its host's plane, not a place in this stack, and
/// is left alone. Runs after the last raise of the frame and before the UI stack
/// pass reads the z-order, so no frame is ever drawn from a climbing number.
fn renumber_floater_z(
    mut z_top: ResMut<FloaterZTop>,
    mut floaters: Query<(Entity, &Floater, &mut GlobalZIndex)>,
) {
    if z_top.0 <= FLOATER_Z_RENUMBER_AT {
        return;
    }
    let mut stacked: Vec<(i32, Entity)> = floaters
        .iter()
        .filter(|(_entity, floater, z)| floater.docked_in.is_none() && z.0 > 0)
        .map(|(entity, _floater, z)| (z.0, entity))
        .collect();
    // Ties can only be windows that shared the ceiling; the entity breaks them
    // deterministically, which is as much order as they ever had.
    stacked.sort_unstable();
    tracing::debug!(
        mark = z_top.0,
        windows = stacked.len(),
        "renumbering the floater z-order"
    );
    let mut packed = FloaterZTop::default();
    for (_old, entity) in stacked {
        let z = packed.next();
        if let Ok((_entity, _floater, mut index)) = floaters.get_mut(entity)
            && index.0 != z
        {
            index.0 = z;
        }
    }
    *z_top = packed;
}

/// Assign `entity` the next z value, raising it above every other floater.
fn raise(entity: Entity, z_indices: &mut Query<&mut GlobalZIndex>, z_top: &mut FloaterZTop) {
    let z = z_top.next();
    tracing::debug!(floater = ?entity, z, "raising a floater");
    if let Ok(mut index) = z_indices.get_mut(entity)
        && index.0 != z
    {
        index.0 = z;
    }
}

/// Dock a free floater into `host`: reparent it into the host's flow, forget its
/// float placement, un-minimize it, and drop it out of the z-order. The reference
/// also disables its drag / resize / minimize while hosted; here the layout
/// systems read `docked_in` for that (`apply_floater_inset`,
/// [`apply_floater_content`]).
fn dock(
    entity: Entity,
    floater: &mut Floater,
    commands: &mut Commands,
    host: Entity,
    z_indices: &mut Query<&mut GlobalZIndex>,
) {
    floater.docked_in = Some(host);
    floater.last_host = Some(host);
    floater.minimized = false;
    // A docked window is part of its host's flow, so it rejoins the host's
    // layout rather than being laid out on its own (see `spawn_keyed_floater`).
    commands
        .entity(entity)
        .insert(ChildOf(host))
        .remove::<IndependentLayout>();
    // Sit the docked floater in its **host's** z-plane rather than a hardcoded 0.
    // `GlobalZIndex` is global (not inherited), so a docked window at 0 loses the
    // pick to anything drawn over it — e.g. the Conversations floater's dock host
    // sits against the bottom bar (`GlobalZIndex` 9000), and a floater docked there
    // at 0 would have its bottom-most control (the chat input) swallowed by the
    // bar. The shared top-trailing host is at 0, so its docked floaters are
    // unchanged.
    let host_z = z_indices.get(host).map_or(0, |index| index.0);
    if let Ok(mut index) = z_indices.get_mut(entity)
        && index.0 != host_z
    {
        index.0 = host_z;
    }
}

/// Tear a docked floater off its host: reparent it back under the UI root, restore
/// it as a free window and raise it to the front.
fn tear_off(
    entity: Entity,
    floater: &mut Floater,
    commands: &mut Commands,
    root: Entity,
    z_indices: &mut Query<&mut GlobalZIndex>,
    z_top: &mut FloaterZTop,
) {
    floater.docked_in = None;
    commands
        .entity(entity)
        .insert((ChildOf(root), IndependentLayout));
    raise(entity, z_indices, z_top);
}

/// Reflect a changed floater into its root node: the placement (absolute + inset
/// while free, in-flow while docked).
fn apply_floater_inset(
    mut floaters: Query<(&Floater, &mut Node, &mut LogicalInset), Changed<Floater>>,
) {
    for (floater, mut node, mut inset) in &mut floaters {
        let docked = floater.docked_in.is_some();
        let position_type = if docked {
            PositionType::Relative
        } else {
            PositionType::Absolute
        };
        if node.position_type != position_type {
            node.position_type = position_type;
        }
        // The float position, or `Auto` on every edge while docked (so a relative
        // node is not nudged off its flow slot by a leftover offset).
        let wanted = if docked {
            LogicalInset(LogicalRect::AUTO)
        } else {
            LogicalInset(LogicalRect {
                inline_start: Val::Px(floater.position.x),
                block_start: Val::Px(floater.position.y),
                ..LogicalRect::AUTO
            })
        };
        if *inset != wanted {
            *inset = wanted;
        }
    }
}

/// Reflect a changed floater into its content slot: its size (which the consumer's
/// content fills), and its visibility — hidden when minimized, and the resize grip
/// hidden when minimized or docked.
fn apply_floater_content(
    floaters: Query<(&Floater, &FloaterParts), Changed<Floater>>,
    mut nodes: Query<&mut Node>,
) {
    for (floater, parts) in &floaters {
        set_display(&mut nodes, parts.content, !floater.minimized);
        // The content-area size, floored at the floater's minimum — `None` leaves
        // the slot content-driven. Applied even while docked (bounding the content
        // so an unbounded child cannot blow the docked width out to the screen).
        let (width, height) = match floater.content_size {
            Some(size) => (
                Val::Px(size.x.max(floater.min_size.x)),
                Val::Px(size.y.max(floater.min_size.y)),
            ),
            None => (Val::Auto, Val::Auto),
        };
        if let Ok(mut node) = nodes.get_mut(parts.content) {
            if node.width != width {
                node.width = width;
            }
            if node.height != height {
                node.height = height;
            }
        }
        // While minimized the content is out of the layout, so the title bar would
        // otherwise shrink to its own text and the buttons would jump. Hold the bar
        // at the window's width (the content width) so the strip — and its restore
        // / close buttons — stays put between minimized and restored.
        let bar_min_width = match (floater.minimized, floater.content_size) {
            (true, Some(size)) => Val::Px(size.x.max(floater.min_size.x)),
            _other => Val::Auto,
        };
        if let Ok(mut node) = nodes.get_mut(parts.title_bar)
            && node.min_width != bar_min_width
        {
            node.min_width = bar_min_width;
        }
        if let Some(handle) = parts.resize_handle {
            let show = floater.caps.resizable && !floater.minimized && floater.docked_in.is_none();
            set_display(&mut nodes, handle, show);
        }
    }
}

/// Set a node's `Display` between `Flex` (shown) and `None` (hidden), writing only
/// on a real change.
fn set_display(nodes: &mut Query<&mut Node>, entity: Entity, shown: bool) {
    let wanted = if shown { Display::Flex } else { Display::None };
    if let Ok(mut node) = nodes.get_mut(entity)
        && node.display != wanted
    {
        node.display = wanted;
    }
}

/// Reflect a changed floater into its toggling glyphs' state classes:
/// [`glyph::MINIMIZED`] on the minimize box, [`glyph::DOCKED`] on the dock box.
/// Which mark each state wears is the skin's.
fn apply_floater_glyphs(
    floaters: Query<(&Floater, &FloaterParts), Changed<Floater>>,
    mut classes: Query<&mut ClassList>,
) {
    for (floater, parts) in &floaters {
        if let Some(host) = parts.minimize_glyph {
            set_state_class_on(&mut classes, host, glyph::MINIMIZED, floater.minimized);
        }
        if let Some(host) = parts.dock_glyph {
            set_state_class_on(
                &mut classes,
                host,
                glyph::DOCKED,
                floater.docked_in.is_some(),
            );
        }
    }
}

/// Keep each floater's title bar highlighted when it is the active one, and its
/// title text bright / dimmed accordingly.
///
/// The title band and its text are the floater's one *state*-painted pair, so
/// they read the skin's role palette here rather than through a class: a class
/// `color` rule would beat this write and flatten the active / inactive
/// distinction. That is also why the guard widens to a palette change — with
/// only the `ActiveFloater` trigger, a skin switch would leave every title in
/// the previous skin's colours until the front-most window next moved.
fn highlight_active_floater(
    active: Res<ActiveFloater>,
    floaters: Query<(Entity, &FloaterParts)>,
    dressed: Query<(), Added<FloaterParts>>,
    mut classes: Query<&mut ClassList>,
) {
    // No `palette.is_changed()` term any more: that existed only because the
    // colours were painted here, so a skin switch had to be chased. A
    // class-styled node is repainted by the cascade, so this runs when focus
    // moves or a floater is born, and not otherwise.
    if !active.is_changed() && dressed.is_empty() {
        return;
    }
    for (entity, parts) in &floaters {
        let is_active = active.0 == Some(entity);
        set_state_class_on(&mut classes, parts.title_bar, FRONTMOST_CLASS, is_active);
        set_state_class_on(
            &mut classes,
            parts.title_text,
            FRONTMOST_TEXT_CLASS,
            is_active,
        );
    }
}

/// `Ctrl+W` closes the front-most closable floater — the reference's
/// `File.CloseWindow`. Only when a floater is active and shown; the `Ctrl` keeps
/// it from firing while a bare `w` is typed.
fn close_active_floater_shortcut(
    keyboard: Res<ButtonInput<KeyCode>>,
    active: Res<ActiveFloater>,
    floaters: Query<(&Floater, &UiPanelShown)>,
    mut commands: MessageWriter<FloaterCommand>,
) {
    let ctrl = keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
    if !(ctrl && keyboard.just_pressed(KeyCode::KeyW)) {
        return;
    }
    let Some(entity) = active.0 else {
        return;
    };
    if let Ok((floater, shown)) = floaters.get(entity)
        && floater.caps.closable
        && shown.0
    {
        commands.write(FloaterCommand {
            floater: entity,
            op: FloaterOp::Close,
        });
    }
}

/// Keep every free-floating, shown floater at least `MIN_VISIBLE` pixels on
/// screen — the reference's "can't drag a window fully off screen".
///
/// Writes back through `Floater::position` (which `apply_floater_inset`, next
/// in the chain, applies the *same* frame — so an overshoot never visibly snaps
/// back). It reads last frame's measured size, which is close enough: a window's
/// size changes slowly, and a frame-stale value can never let it escape by more
/// than one drag step. Only the free ones: a docked floater is in its host's flow.
///
/// # The viewport has to be measured in the floater's own units
///
/// [`Floater::position`] is a `Val::Px` offset, so it is in **UI-logical**
/// pixels — the units `UiScale` multiplies. A `Window`'s `width()` is
/// **window-logical**: physical pixels over the display's scale factor, with no
/// `UiScale` in it. The two are the same only while `UiScale` is 1, and this
/// used to compare them directly.
///
/// At `UiScale` 2 that told the clamp the screen was twice as wide as the UI
/// actually had room for, so it never fired: a window whose right half was off
/// the edge of the screen was, as far as the clamp could see, comfortably
/// inside it — and the one guarantee this system exists to make, that a window
/// can always be dragged back, quietly did not hold for anyone who had turned
/// their UI size up. Dividing by `UiScale` puts both sides in the floater's own
/// units. Found by the floater registry sweep
/// (`every_floater_survives_both_directions_at_every_ui_scale`).
fn clamp_floaters_on_screen(
    mut floaters: Query<(
        &mut Floater,
        &ComputedNode,
        &UiPanelShown,
        Option<&FloaterParts>,
    )>,
    contents: Query<&ComputedNode, Without<Floater>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    chrome: Query<(&ComputedNode, &UiGlobalTransform), With<sl_viewer_ui_core::ui::ScreenChrome>>,
    ui_scale: Res<UiScale>,
) {
    let Ok(window) = windows.single() else {
        return;
    };
    // A non-positive `UiScale` is not a configuration; treat it as 1 rather than
    // dividing the viewport to infinity and clamping every window to nothing.
    let scale = if ui_scale.0 > 0.0 { ui_scale.0 } else { 1.0 };
    let viewport = Vec2::new(window.width() / scale, window.height() / scale);
    // The screen minus the fixed chrome, measured rather than assumed: each bar
    // is a row of text that reflows with the UI font size and the locale, so a
    // constant would be wrong for everyone who has changed either. A surface
    // with no chrome at all (the gallery, most tests) gets the whole viewport,
    // which is the behaviour that predates this.
    let bands: Vec<Rect> = chrome
        .iter()
        .map(|(computed, transform)| logical_rect(computed, transform))
        .collect();
    let snap = snap_rect_of(&bands, viewport);
    for (mut floater, computed, shown, parts) in &mut floaters {
        if !shown.0 || floater.docked_in.is_some() {
            continue;
        }
        // A window that has never been laid out has no size to keep on screen,
        // and the bounds derived from a zero one are meaningless. Wait for the
        // measurement rather than move it by a frame's worth of nothing.
        let size = logical_size(computed);
        if size.x <= 0.0 || size.y <= 0.0 {
            continue;
        }
        let content = parts
            .and_then(|parts| contents.get(parts.content).ok())
            .map(logical_size);
        if floater.fit_pending && content_laid_out(&floater, content) {
            floater.fit_pending = false;
            fit_floater(&mut floater, size, snap);
            continue;
        }
        let clamped = clamp_position(floater.position, size, snap);
        // Exact inequality is right: `clamp_position` returns the input unchanged
        // when it is already on screen, and a bound otherwise — no epsilon needed,
        // and the whole-`Vec2` subtraction the lint forbids is avoided.
        if clamped != floater.position {
            floater.position = clamped;
        }
    }
}

/// How far a content slot's measured size may stray from the size it was
/// given and still count as laid out at it, in logical pixels: layout rounds
/// to physical pixels, which at a fractional scale factor is most of one.
const CONTENT_SIZE_SLACK: f32 = 1.0;

/// Whether `floater`'s content slot, measured `content` big (logical pixels),
/// has been laid out at the size it asks for, so the window's measured size is
/// the one it opens at.
///
/// A window spawned and shown in one frame is laid out once before
/// `apply_floater_content` has sized its slot, at whatever its content
/// happens to need then — a group profile's loading line, say. Fitting it
/// to the screen at that size moved nothing, and the next frame it grew to its
/// real height with its bottom under the chat bar and the toolbar, where a
/// notice's message field could not be clicked. So the fit waits for the slot.
/// A content-driven window (no `content_size`) and a minimized one, whose
/// slot is hidden, have nothing to wait for.
fn content_laid_out(floater: &Floater, content: Option<Vec2>) -> bool {
    let Some(asked) = floater.content_size.filter(|_| !floater.minimized) else {
        return true;
    };
    let Some(content) = content else {
        return true;
    };
    let wanted = Vec2::new(
        asked.x.max(floater.min_size.x),
        asked.y.max(floater.min_size.y),
    );
    (content.x - wanted.x).abs() <= CONTENT_SIZE_SLACK
        && (content.y - wanted.y).abs() <= CONTENT_SIZE_SLACK
}

/// Apply [`fit_on_open`] to one floater `size` big (logical pixels): its
/// position, and its content size when it can be resized. Shared by the live
/// clamp and [`fit_floaters_onto`].
fn fit_floater(floater: &mut Floater, size: Vec2, snap: Rect) {
    let resizable = floater.caps.resizable && !floater.minimized;
    let (position, content_size) = fit_on_open(
        floater.position,
        size,
        floater.content_size.filter(|_| resizable),
        floater.min_size,
        snap,
    );
    if position != floater.position {
        floater.position = position;
    }
    if resizable && content_size != floater.content_size {
        floater.content_size = content_size;
    }
}

/// Fit every shown, free, laid-out floater onto a `viewport` of logical
/// pixels the way the viewer fits a window as it opens (`fit_on_open`), for a
/// harness that has no `PrimaryWindow` and so no
/// `clamp_floaters_on_screen`.
///
/// [`register_floater_layout`] deliberately leaves that fit out, so a default
/// rect that does not fit is reported rather than repaired. This is for the
/// one case where the live repair is the behaviour to measure: a window grown
/// by [`FloaterSpec::at_font_size`] for a large UI font, which may be larger
/// than the screen at any position.
pub fn fit_floaters_onto(world: &mut World, viewport: Vec2) {
    let snap = Rect::from_corners(Vec2::ZERO, viewport);
    let mut floaters = world.query::<(&mut Floater, &ComputedNode, &UiPanelShown)>();
    for (mut floater, computed, shown) in floaters.iter_mut(world) {
        if !shown.0 || floater.docked_in.is_some() {
            continue;
        }
        let size = logical_size(computed);
        if size.x <= 0.0 || size.y <= 0.0 {
            continue;
        }
        fit_floater(&mut floater, size, snap);
    }
}

// ---------------------------------------------------------------------------
// Registry specimen
// ---------------------------------------------------------------------------

/// Spawn a **static** floater specimen for the gallery / harness: the full chrome
/// (title bar, dock / minimize / close buttons, a content slot with a line of
/// prose, the resize grip) laid out in flow, with no live behaviour.
///
/// In flow (not absolute), so the harness's containment / viewport checks measure
/// it like any other card — the live floater's absolute placement contributes
/// nothing to a parent's content box and would sail past a check unmeasured. Its
/// text is the harness's swept sample, so a long translation or a large font grows
/// the window rather than clipping the title or a button glyph.
pub fn spawn_floater_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    let floater = commands
        .spawn((
            Node {
                ..column(Val::ZERO)
            },
            LogicalBorder(LogicalRect::all(Val::Px(1.0))),
            BorderColor::all(SkinPalette::default().surface_border),
            BackgroundColor(SkinPalette::default().surface_bg),
            ClassList::new_with_classes([FLOATER_CLASS]),
            Name::new("floater"),
            ChildOf(parent),
        ))
        .id();
    let parts = build_floater_chrome(
        commands,
        floater,
        &cx.text("Object properties"),
        cx.font(UiFont::Sans),
        FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: true,
        },
    );
    // Dressed as the front-most window, the look a skin author most needs to
    // see: `highlight_active_floater` gives it to the active floater only, and
    // this specimen is no floater. Every other window in the gallery shows the
    // resting look.
    for (part, class) in [
        (parts.title_bar, FRONTMOST_CLASS),
        (parts.title_text, FRONTMOST_TEXT_CLASS),
    ] {
        commands
            .entity(part)
            .entry::<ClassList>()
            .and_modify(move |mut classes| set_state_class(&mut classes, class, true));
    }
    // A line of content in the slot, so the specimen shows the window around real
    // text rather than an empty frame.
    commands.spawn((
        Text::new(cx.text("A floating window, sized to its content.")),
        cx.font(UiFont::Sans),
        text_role(SkinPalette::default().text_primary),
        Node {
            max_width: Val::Px(360.0),
            ..default()
        },
        Name::new("floater-content-text"),
        ChildOf(parts.content),
    ));
    floater
}

// ---------------------------------------------------------------------------
// The floater registry
// ---------------------------------------------------------------------------

/// A **registered floater**: one of the viewer's real windows, openable with no
/// login, no grid and no world.
///
/// The floater half of [`sl_viewer_ui_core::ui_element::UiElement`], and it
/// exists for the same reason. Floaters are opened imperatively — a menu entry
/// or a toolbar button writes a [`FloaterCommand`] or flips a
/// [`UiPanelShown`] the opener found by id — so until this list existed there
/// was nowhere a sweep or a gallery could learn that a window *is* one. The
/// panels inside them were registered and swept; the windows around them were
/// reachable only by starting the viewer and clicking.
///
/// **A new floater belongs in `FLOATERS`.** That is the whole obligation, and
/// it buys the window every check the harness has now and every one added
/// later, in every script, direction, font size and UI scale.
///
/// # Why a spec function rather than a copy of the spec
///
/// The registry does not restate a window's geometry; it calls the same
/// [`FloaterSpec`] constructor the viewer's own `Startup` system calls. A
/// registry holding its own copy of a position, a default size and a set of
/// [`FloaterCaps`] would be a second opinion about the window, and the moment
/// the two disagree the sweep is checking a floater nobody ships. Two callers,
/// one source.
///
/// The one field a live spawn may legitimately override is
/// [`FloaterSpec::position`] — the minimap and the world map centre themselves
/// on the actual window — and [`FloaterSpec::dock_host`], which is a live
/// entity no `const` can name. Both are stated in the spec function's default
/// form, which is what the sweep measures.
#[derive(Clone, Copy)]
pub struct FloaterElement {
    /// The stable id — the very string the live window carries in
    /// [`Floater::id`], and what a failing check names. Held here as well as in
    /// the spec so the registry reads as a list; `a_registered_floater_agrees_\
    /// with_its_own_spec` holds the two to each other.
    pub id: &'static str,
    /// One line on what this window is, shown beside it in the gallery.
    pub summary: &'static str,
    /// The window's [`FloaterSpec`], shared with the viewer's own spawn.
    pub spec: fn() -> FloaterSpec,
    /// The window's content: the module's own content builder, filled with
    /// fixed sample data, spawned into the content slot exactly as a
    /// registered element is spawned into a gallery card.
    ///
    /// A function rather than a choice between content and a placeholder. The
    /// registry once allowed a line of prose in its place "until someone
    /// writes one", and 43 of 56 windows sat that way — every one showing a
    /// skin author, and the layout sweep, a sentence instead of the window. A
    /// window that registers writes its content.
    pub content: FloaterContentFn,
    /// The reference viewer's window this one ports, which its
    /// [`FloaterCaps`] are checked against.
    pub reference: ReferenceFloater,
}

/// **The reference viewer's window a registered floater ports**, and the one
/// piece of its chrome the registry checks: whether it can be minimized.
///
/// The reference's `LLFloater` takes `can_minimize` from the floater's XUI
/// file and **defaults it to true** (`llfloater.cpp`); 65 of the default
/// skin's 258 `floater_*.xml` files turn it off. A window here offers the
/// minimize box exactly when its reference file does, so a registered
/// floater states which file that is and what it says, and the registry's
/// test holds [`FloaterCaps::minimizable`] to it.
///
/// The authority is the reference's **default** skin
/// (`skins/default/xui/en`): the `firestorm` skin it ships selected
/// overrides no floater file. The Vintage skin turns minimize off on the
/// mini-map, but a skin here restyles chrome, it does not change which
/// buttons a window has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceFloater {
    /// Ported from the reference XUI file `file`.
    Xui {
        /// The file name under `skins/default/xui/en`, e.g.
        /// `floater_about_land.xml`.
        file: &'static str,
        /// That file's `can_minimize`, true when the attribute is absent.
        can_minimize: bool,
    },
    /// The reference has no window of its own for this; it shows the same
    /// content in a panel or a side bar. The window gets `LLFloater`'s
    /// default, minimizable.
    Panel {
        /// Where the reference shows this content instead.
        shown_in: &'static str,
    },
}

impl ReferenceFloater {
    /// Whether the reference's window can be minimized — the value
    /// [`FloaterCaps::minimizable`] must match.
    #[must_use]
    pub const fn can_minimize(self) -> bool {
        match self {
            Self::Xui { can_minimize, .. } => can_minimize,
            Self::Panel { .. } => true,
        }
    }
}

/// A registered floater's content builder: spawns the window's content into the
/// slot `Entity` for the cell's [`ElementCx`], returning its root.
pub type FloaterContentFn = fn(&mut Commands, Entity, ElementCx) -> Entity;

impl core::fmt::Debug for FloaterElement {
    /// Hand-written for the same reason [`UiElement`](sl_viewer_ui_core::ui_element::UiElement)'s
    /// is: a `fn` pointer has no useful `Debug` and the derive would print an
    /// address.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FloaterElement")
            .field("id", &self.id)
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

impl FloaterElement {
    /// **Spawn this floater** under `root`, open, with its content in place.
    ///
    /// The live [`spawn_floater`] — the same chrome, the same absolute
    /// placement, the same observers — and then the one thing the viewer does
    /// separately: it is left **shown**. A floater spawns hidden so its opener
    /// can decide when it appears; a registry consumer has no opener, and a
    /// hidden window lays out at zero size, which would quietly turn every
    /// check below into a check of nothing.
    ///
    /// The cell's [`ElementCx`] reaches the title, so a long translation or a
    /// large UI font grows the title bar here exactly as it does live, and its
    /// font size sizes the window ([`FloaterSpec::at_font_size`]).
    pub fn spawn(&self, commands: &mut Commands, root: Entity, cx: ElementCx) -> FloaterHandle {
        let mut spec = (self.spec)().at_font_size(cx.font_size);
        spec.title = cx.text(&spec.title);
        let handle = spawn_floater(commands, root, spec);
        commands.entity(handle.root).insert(UiPanelShown(true));
        (self.content)(commands, handle.content, cx);
        handle
    }
}

/// Register the floater manager's **layout-affecting** systems into a harness
/// app, for [`sl_viewer_ui_core`]-level tests that lay a registered floater out.
///
/// `sl-viewer-testkit`'s `LayoutTest` installs `bevy_ui` and the
/// scaffold but not this crate's plugin, and three of the plugin's systems are
/// the difference between measuring the window the viewer ships and measuring a
/// different one: `apply_floater_content` is what turns
/// [`FloaterSpec::default_size`] into an actual width and height on the content
/// slot, `apply_floater_inset` writes the position onto the node, and
/// `apply_floater_glyphs` settles the minimize / dock glyphs. Without the
/// first, every sized window would be swept as a content-driven one and the
/// question "does this fit its default rect" would never be asked.
///
/// The rest of [`FloaterPlugin`] is deliberately absent: the command path, the
/// z-order and the highlight change no box, and `clamp_floaters_on_screen`
/// needs a real `PrimaryWindow`. Leaving the clamp out is the point — a sweep
/// that clamped would quietly correct a default position that does not fit and
/// report nothing.
pub fn register_floater_layout(app: &mut App) {
    app.add_systems(
        Update,
        (
            apply_floater_inset,
            apply_floater_content,
            apply_floater_glyphs,
        )
            .chain(),
    );
}

#[cfg(test)]
mod tests {
    use super::{
        ActiveFloater, BOTTOM_BAR_Z, CASCADE_STEP, DefaultDockHost, DeferredFloaterContent,
        FLOATER_Z_CEILING, FLOATER_Z_RENUMBER_AT, Floater, FloaterCaps, FloaterCloseGuard,
        FloaterCloseRequested, FloaterCommand, FloaterHandle, FloaterKey, FloaterOp,
        FloaterOpenRefused, FloaterOpenVeto, FloaterOwner, FloaterParts, FloaterSpec,
        FloaterSystems, FloaterZTop, KeyedFloaterOpen, KeyedFloaters, MIN_VISIBLE, RESIZE_FLOOR,
        apply_floater_commands, apply_floater_content, apply_floater_glyphs, apply_floater_inset,
        build_deferred_floater_content, clamp_floaters_on_screen, clamp_position,
        close_owned_floaters, drag_position, enforce_floater_veto, fit_on_open, floater_panel,
        highlight_active_floater, picker_identity, raise_floaters_on_open, renumber_floater_z,
        resize_size, snap_rect_of, spawn_floater, toggle_floater,
    };
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::PointerId;
    use bevy::prelude::*;
    use bevy::window::PrimaryWindow;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_viewer_ui_core::ui::{UiDirection, UiPanelShown, UiRoot};

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// A headless app with the floater command + reflection systems, a `UiRoot`
    /// to parent to, and a dock host — everything a floater's *behaviour* needs,
    /// minus the picking backend the observers would use (which the tests drive by
    /// writing [`FloaterCommand`]s directly instead).
    fn floater_app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_message::<FloaterCommand>()
            .add_message::<FloaterCloseRequested>()
            .init_resource::<FloaterZTop>()
            .init_resource::<ActiveFloater>()
            .insert_resource(UiDirection::Ltr)
            .add_systems(
                Update,
                (
                    build_deferred_floater_content,
                    // In the set the plugin puts it in, so a test can order
                    // against it exactly as a consumer does — an `.after` on a
                    // set with no members is silently a no-op, which would make
                    // the raise-ordering check pass for the wrong reason.
                    apply_floater_commands.in_set(FloaterSystems::Commands),
                    apply_floater_inset,
                    apply_floater_content,
                    apply_floater_glyphs,
                    highlight_active_floater,
                )
                    .chain(),
            )
            // Where the plugin puts them: the raise must see every `Update`
            // flip, whoever made it, and the owner sweep writes its close for
            // the *next* frame's command pass (see `close_owned_floaters`).
            .init_resource::<FloaterOpenVeto>()
            .add_message::<FloaterOpenRefused>()
            .add_systems(
                PostUpdate,
                (
                    (
                        enforce_floater_veto,
                        raise_floaters_on_open,
                        renumber_floater_z,
                    )
                        .chain(),
                    close_owned_floaters,
                ),
            );
        let root = app.world_mut().spawn(Node::default()).id();
        let host = app.world_mut().spawn(Node::default()).id();
        app.insert_resource(UiRoot(root));
        app.insert_resource(DefaultDockHost(Some(host)));
        (app, root, host)
    }

    /// Spawn a live floater into `app` and settle a frame, returning its root.
    ///
    /// The root comes straight from [`spawn_floater`]'s handle — `Commands`
    /// reserves the entity eagerly, so the id is valid before the queue is applied
    /// — rather than by querying, which could not tell two floaters apart.
    fn spawn_one(app: &mut App, root: Entity) -> Entity {
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let floater = {
            let mut commands = Commands::new(&mut queue, app.world());
            spawn_floater(
                &mut commands,
                root,
                FloaterSpec {
                    id: "test",
                    title: "Test".to_owned(),
                    position: Vec2::new(30.0, 40.0),
                    default_size: None,
                    min_size: None,
                    dock_host: None,
                    caps: FloaterCaps {
                        resizable: true,
                        minimizable: true,
                        closable: true,
                        dockable: true,
                    },
                },
            )
            .root
        };
        queue.apply(app.world_mut());
        app.update();
        floater
    }

    /// The keyed fixture kind's id — a window that opens once per subject.
    const KEYED_ID: &str = "keyed-test";

    /// Where the keyed fixture's first instance opens, in logical pixels.
    const KEYED_POSITION: Vec2 = Vec2::new(60.0, 90.0);

    /// A spec built at a larger font grows its sizes by the font's ratio to
    /// the one specs are written for; a smaller font leaves them alone.
    #[test]
    fn a_spec_at_a_larger_font_grows_its_window() {
        let spec = FloaterSpec {
            default_size: Some(Vec2::new(400.0, 300.0)),
            min_size: Some(Vec2::new(200.0, 100.0)),
            ..keyed_spec()
        };
        let doubled = spec.clone().at_font_size(super::SPEC_FONT_SIZE * 2.0);
        assert_eq!(doubled.default_size, Some(Vec2::new(800.0, 600.0)));
        assert_eq!(doubled.min_size, Some(Vec2::new(400.0, 200.0)));
        let smaller = spec.at_font_size(super::SPEC_FONT_SIZE / 2.0);
        assert_eq!(smaller.default_size, Some(Vec2::new(400.0, 300.0)));
        assert_eq!(smaller.min_size, Some(Vec2::new(200.0, 100.0)));
    }

    /// The keyed fixture's spec — the same for every instance, which is the
    /// point: what differs between two windows is their [`FloaterKey`], not
    /// their spec.
    fn keyed_spec() -> FloaterSpec {
        FloaterSpec {
            id: KEYED_ID,
            title: "Keyed".to_owned(),
            position: KEYED_POSITION,
            default_size: None,
            min_size: None,
            dock_host: None,
            caps: FloaterCaps {
                resizable: true,
                minimizable: false,
                closable: true,
                dockable: false,
            },
        }
    }

    /// Open the keyed fixture on `subject` through [`KeyedFloaters`] — the very
    /// path a consumer's open system takes — and settle a frame.
    ///
    /// Returns the instance root and whether this open *spawned* it, so a test
    /// can tell "opened a second window" from "raised the first".
    fn open_keyed(app: &mut App, subject: &str) -> Result<(Entity, bool), TestError> {
        let world = app.world_mut();
        let mut state = bevy::ecs::system::SystemState::<KeyedFloaters>::new(world);
        let opened = {
            let mut floaters = state.get_mut(world)?;
            let opened = floaters.open(keyed_spec(), FloaterKey::subject(&subject));
            (
                opened.root(),
                matches!(opened, KeyedFloaterOpen::Spawned(_)),
            )
        };
        state.apply(world);
        app.update();
        Ok(opened)
    }

    /// How many live floaters of the keyed fixture's kind there are.
    fn keyed_count(app: &mut App) -> usize {
        app.world_mut()
            .query::<&Floater>()
            .iter(app.world())
            .filter(|floater| floater.id == KEYED_ID)
            .count()
    }

    /// Show a floater — [`spawn_floater`] leaves a singleton hidden until its
    /// opener shows it, and a hidden window is not one anything can close.
    fn show(app: &mut App, floater: Entity) {
        if let Some(mut shown) = app.world_mut().get_mut::<UiPanelShown>(floater) {
            shown.0 = true;
        }
        app.update();
    }

    /// Write a command and run a frame so the systems act on it.
    fn command(app: &mut App, floater: Entity, op: FloaterOp) {
        app.world_mut()
            .resource_mut::<Messages<FloaterCommand>>()
            .write(FloaterCommand { floater, op });
        app.update();
    }

    /// The refusals [`enforce_floater_veto`] reported since the last call.
    fn refusals(app: &mut App) -> Vec<FloaterOpenRefused> {
        app.world_mut()
            .resource_mut::<Messages<FloaterOpenRefused>>()
            .drain()
            .collect()
    }

    /// A vetoed singleton is hidden again the frame it is shown, and reported
    /// as refused; one already open when the veto arrives closes and is
    /// reported as open before; a keyed instance ends; lifting the veto lets
    /// the window open.
    #[test]
    fn a_vetoed_floater_does_not_stay_open() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        let shown = |app: &App| {
            app.world()
                .get::<UiPanelShown>(floater)
                .map(|shown| shown.0)
        };

        // Open before the veto: the veto closes it, as already open.
        show(&mut app, floater);
        assert_eq!(shown(&app), Some(true));
        refusals(&mut app);
        app.world_mut()
            .resource_mut::<FloaterOpenVeto>()
            .set("test", true);
        app.update();
        assert_eq!(shown(&app), Some(false));
        assert_eq!(
            refusals(&mut app),
            vec![FloaterOpenRefused {
                id: "test",
                was_open: true
            }]
        );

        // Opened under the veto: refused, never left shown.
        show(&mut app, floater);
        assert_eq!(shown(&app), Some(false));
        assert_eq!(
            refusals(&mut app),
            vec![FloaterOpenRefused {
                id: "test",
                was_open: false
            }]
        );

        // A keyed instance ends rather than hides.
        app.world_mut()
            .resource_mut::<FloaterOpenVeto>()
            .set(KEYED_ID, true);
        open_keyed(&mut app, "subject")?;
        app.update();
        assert_eq!(keyed_count(&mut app), 0);

        // Lifted: the window opens and stays.
        app.world_mut()
            .resource_mut::<FloaterOpenVeto>()
            .set("test", false);
        show(&mut app, floater);
        assert_eq!(shown(&app), Some(true));
        Ok(())
    }

    /// A drag moves the floater with the pointer under LTR, and mirrors the inline
    /// axis under RTL (the inline-start offset is measured from the right edge
    /// there), leaving the block axis alone in both.
    #[test]
    fn a_drag_moves_with_the_pointer_and_mirrors_under_rtl() {
        let start = Vec2::new(100.0, 50.0);
        let delta = Vec2::new(10.0, 6.0);
        let ltr = drag_position(start, delta, UiDirection::Ltr);
        assert_eq!(ltr, Vec2::new(110.0, 56.0), "LTR follows the pointer");
        let rtl = drag_position(start, delta, UiDirection::Rtl);
        assert_eq!(
            rtl,
            Vec2::new(90.0, 56.0),
            "RTL mirrors the inline axis (rightward drag reduces the offset from the right edge) \
             and leaves the block axis alone"
        );
    }

    /// The grip grows the window toward the trailing edge, mirrored under RTL, and
    /// never below the floor.
    #[test]
    fn the_grip_resizes_toward_the_trailing_edge_and_floors() {
        let size = Vec2::new(300.0, 200.0);
        assert_eq!(
            resize_size(size, Vec2::new(20.0, 10.0), UiDirection::Ltr, RESIZE_FLOOR),
            Vec2::new(320.0, 210.0),
            "a trailing-bottom drag grows both axes under LTR"
        );
        assert_eq!(
            resize_size(size, Vec2::new(-20.0, 10.0), UiDirection::Rtl, RESIZE_FLOOR),
            Vec2::new(320.0, 210.0),
            "under RTL the trailing edge is the left one, so a leftward drag grows the width"
        );
        // A generous floor stops the grip well before the content spills out.
        let floor = Vec2::new(260.0, 200.0);
        assert_eq!(
            resize_size(
                Vec2::new(280.0, 220.0),
                Vec2::new(-100.0, -100.0),
                UiDirection::Ltr,
                floor
            ),
            floor,
            "the content size never drops below the floor the window was given"
        );
    }

    /// The clamp keeps at least `MIN_VISIBLE` of the window on every side, and
    /// leaves a window already on screen untouched.
    #[expect(
        clippy::float_cmp,
        reason = "the clamp produces exact bound values, asserted exactly"
    )]
    #[test]
    fn the_clamp_keeps_a_sliver_on_screen() {
        let size = Vec2::new(300.0, 200.0);
        let viewport = Vec2::new(1000.0, 800.0);
        let screen = Rect {
            min: Vec2::ZERO,
            max: viewport,
        };
        // Well inside: unchanged.
        assert_eq!(
            clamp_position(Vec2::new(100.0, 100.0), size, screen),
            Vec2::new(100.0, 100.0),
        );
        // Dragged far off the trailing / bottom edge: pulled back to the last
        // visible sliver.
        let far = clamp_position(Vec2::new(2000.0, 2000.0), size, screen);
        assert_eq!(far.x, viewport.x - MIN_VISIBLE);
        assert_eq!(far.y, viewport.y - MIN_VISIBLE);
        // Dragged far off the leading / top edge: the trailing sliver still shows,
        // and the top never goes above zero.
        let near = clamp_position(Vec2::new(-2000.0, -2000.0), size, screen);
        assert_eq!(near.x, MIN_VISIBLE - size.x);
        assert_eq!(near.y, 0.0);
    }

    /// **A window opens wholly on screen.** One taller than the room between
    /// the bars gives its content area up to its floor and lands at the top of
    /// the room, so its footer is above the bottom toolbar; one that fits but
    /// hangs off an edge moves in; one already inside stays; and one that
    /// cannot be resized only moves.
    #[expect(
        clippy::float_cmp,
        reason = "the fit produces exact bound values, asserted exactly"
    )]
    #[test]
    fn a_window_opens_wholly_on_screen() {
        // Preferences at 1280×720: a 30 px title bar over a 620 px content
        // area, below a 19 px menu bar and above a toolbar from 640 down.
        let snap = Rect {
            min: Vec2::new(0.0, 19.0),
            max: Vec2::new(1280.0, 640.0),
        };
        let size = Vec2::new(762.0, 651.0);
        let content = Vec2::new(760.0, 620.0);
        let (position, fitted) = fit_on_open(
            Vec2::new(160.0, 80.0),
            size,
            Some(content),
            Vec2::new(560.0, 380.0),
            snap,
        );
        assert_eq!(fitted, Some(Vec2::new(760.0, 590.0)), "30 px given up");
        assert_eq!(
            position,
            Vec2::new(160.0, 19.0),
            "the window fills the room"
        );

        // Never below the floor: the rest stays off screen, the top on it.
        let (position, fitted) = fit_on_open(
            Vec2::new(160.0, 80.0),
            size,
            Some(content),
            Vec2::splat(610.0),
            snap,
        );
        assert_eq!(fitted, Some(Vec2::new(760.0, 610.0)));
        assert_eq!(position.y, 19.0);

        // Fits, but hangs off the trailing and bottom edges: moved in, not
        // resized.
        let small = Vec2::new(300.0, 200.0);
        let (position, fitted) = fit_on_open(
            Vec2::new(1200.0, 600.0),
            small,
            Some(small),
            RESIZE_FLOOR,
            snap,
        );
        assert_eq!(position, Vec2::new(980.0, 440.0));
        assert_eq!(fitted, Some(small));

        // Already inside: untouched.
        assert_eq!(
            fit_on_open(
                Vec2::new(100.0, 100.0),
                small,
                Some(small),
                RESIZE_FLOOR,
                snap
            ),
            (Vec2::new(100.0, 100.0), Some(small))
        );

        // Not resizable: only moved, to the top of the room.
        assert_eq!(
            fit_on_open(Vec2::new(160.0, 80.0), size, None, RESIZE_FLOOR, snap),
            (Vec2::new(160.0, 19.0), None)
        );
    }

    /// **A title bar is never left under the menu bar.**
    ///
    /// The menu bar is opaque and drawn over the floaters, so a window at block
    /// offset zero is on screen and unreachable: its title bar -- the only part
    /// a drag can grab -- is behind the bar, and no amount of dragging can help
    /// because there is nothing left to drag. The clamp that exists to keep a
    /// window reachable has to cover this too.
    ///
    /// The case that found it: the quick-preferences panel had persisted
    /// `[16, 0]` on one grid, so every later session restored it under the bar
    /// and left it there. That is why the floor is applied to a window that is
    /// merely *restored* too, not only to one being dragged -- the clamp runs
    /// every frame, so it repairs geometry saved before the rule existed.
    #[expect(
        clippy::float_cmp,
        reason = "the clamp produces exact bound values, asserted exactly"
    )]
    #[test]
    fn the_clamp_keeps_the_title_bar_below_the_menu_bar() {
        let size = Vec2::new(300.0, 200.0);
        let inset = 24.0;
        let snap = Rect {
            min: Vec2::new(0.0, inset),
            max: Vec2::new(1000.0, 800.0),
        };
        // The persisted position that started this: hard against the top.
        let restored = clamp_position(Vec2::new(16.0, 0.0), size, snap);
        assert_eq!(restored.x, 16.0, "the inline offset is not this rule's");
        assert_eq!(restored.y, inset, "pushed clear of the bar");
        // Dragged up past the bar: same floor.
        assert_eq!(
            clamp_position(Vec2::new(100.0, -2000.0), size, snap).y,
            inset
        );
        // Already below it: untouched.
        assert_eq!(
            clamp_position(Vec2::new(100.0, 100.0), size, snap),
            Vec2::new(100.0, 100.0),
        );
        // A snap rect shorter than the bar cannot satisfy both bounds; the floor
        // wins, because a window below the bar is the one that can be moved.
        let cramped = Rect {
            min: Vec2::new(0.0, inset),
            max: Vec2::new(1000.0, 10.0),
        };
        assert_eq!(
            clamp_position(Vec2::new(100.0, 0.0), size, cramped).y,
            inset
        );
    }

    /// **The bottom toolbar reserves too** — the generalisation the menu bar was
    /// only the first case of. A window dragged to the bottom keeps a grabbable
    /// sliver **above** the toolbar rather than sliding its title bar behind it.
    #[expect(
        clippy::float_cmp,
        reason = "the clamp produces exact bound values, asserted exactly"
    )]
    #[test]
    fn the_clamp_reserves_every_fixed_band() {
        let size = Vec2::new(300.0, 200.0);
        let snap = Rect {
            min: Vec2::new(0.0, 24.0),
            max: Vec2::new(1000.0, 740.0),
        };
        // Dragged off the bottom: held a sliver clear of the toolbar, not of the
        // screen edge.
        assert_eq!(
            clamp_position(Vec2::new(100.0, 2000.0), size, snap).y,
            snap.max.y - MIN_VISIBLE
        );
        // A side bar does the same inline, in whichever direction it sits.
        let with_side = Rect {
            min: Vec2::new(60.0, 24.0),
            max: Vec2::new(940.0, 740.0),
        };
        assert_eq!(
            clamp_position(Vec2::new(-2000.0, 100.0), size, with_side).x,
            with_side.min.x + MIN_VISIBLE - size.x
        );
        assert_eq!(
            clamp_position(Vec2::new(2000.0, 100.0), size, with_side).x,
            with_side.max.x - MIN_VISIBLE
        );
    }

    /// **The snap rect is built from the bands that actually cover an edge.**
    ///
    /// A full-width strip at the top raises the top, one at the bottom lowers the
    /// bottom, and a full-height strip at a side moves that side in. Anything
    /// floating in the middle of the screen reserves nothing, however large — it
    /// is not covering an edge, and a window can always be dragged out from under
    /// it.
    #[expect(
        clippy::float_cmp,
        reason = "the snap rect is assembled from exact edges, asserted exactly"
    )]
    #[test]
    fn the_snap_rect_credits_each_band_to_the_edge_it_covers() {
        let viewport = Vec2::new(1000.0, 800.0);
        let bands = [
            // A menu bar across the top.
            (
                Rect {
                    min: Vec2::new(0.0, 0.0),
                    max: Vec2::new(1000.0, 38.0),
                },
                "top",
            ),
            // A toolbar across the bottom.
            (
                Rect {
                    min: Vec2::new(0.0, 760.0),
                    max: Vec2::new(1000.0, 800.0),
                },
                "bottom",
            ),
            // A side bar down the leading edge.
            (
                Rect {
                    min: Vec2::new(0.0, 38.0),
                    max: Vec2::new(50.0, 760.0),
                },
                "leading",
            ),
            // A big panel in the middle: touches no edge, reserves nothing.
            (
                Rect {
                    min: Vec2::new(200.0, 200.0),
                    max: Vec2::new(900.0, 600.0),
                },
                "middle",
            ),
        ];
        let snap = snap_rect_of(&bands.map(|(rect, _)| rect), viewport);
        assert_eq!(snap.min.y, 38.0, "the top bar raised the top");
        assert_eq!(snap.max.y, 760.0, "the bottom bar lowered the bottom");
        assert_eq!(snap.min.x, 50.0, "the side bar moved the leading edge in");
        assert_eq!(snap.max.x, 1000.0, "nothing covers the trailing edge");
    }

    /// **A band mid-layout reserves nothing.**
    ///
    /// The menu bar is spawned content-sized and stretched to the window width a
    /// frame later, so for exactly one frame it measures as a tall narrow column
    /// — 4x316 in an 800x600 harness whose settled bar is 800x38. Reserving off
    /// that frame shoved every window a third of the way down the screen and
    /// left it there, because the clamp only ever pushes: precisely the
    /// unrecoverable move the snap rect exists to prevent, delivered by the snap
    /// rect. Found by the build-tools tests, whose window silently stopped being
    /// where they clicked.
    #[expect(
        clippy::float_cmp,
        reason = "the snap rect is assembled from exact edges, asserted exactly"
    )]
    #[test]
    fn a_band_that_does_not_span_its_edge_reserves_nothing() {
        let viewport = Vec2::new(800.0, 600.0);
        // The transient box: as tall as a third of the screen, four pixels wide.
        let transient = Rect {
            min: Vec2::ZERO,
            max: Vec2::new(4.0, 316.0),
        };
        assert_eq!(
            snap_rect_of(&[transient], viewport),
            Rect {
                min: Vec2::ZERO,
                max: viewport
            },
            "a column four pixels wide covers neither the top nor a side"
        );
        // The bar it becomes, one frame later, does reserve.
        let settled = Rect {
            min: Vec2::ZERO,
            max: Vec2::new(800.0, 38.0),
        };
        assert_eq!(snap_rect_of(&[settled], viewport).min.y, 38.0);
    }

    /// **A band resting on a reserved band reserves too** — the row of the chat
    /// bar and the media controls on the bottom toolbar — while a full-width
    /// band with room between it and the edge's chrome still does not.
    #[expect(
        clippy::float_cmp,
        reason = "the snap rect is assembled from exact edges, asserted exactly"
    )]
    #[test]
    fn a_band_resting_on_reserved_chrome_reserves_too() {
        let viewport = Vec2::new(1280.0, 720.0);
        let band = |top: f32, bottom: f32| Rect {
            min: Vec2::new(0.0, top),
            max: Vec2::new(1280.0, bottom),
        };
        // Listed row first, so a single pass would miss it.
        let stacked = [band(643.0, 683.0), band(683.0, 720.0), band(0.0, 19.0)];
        let snap = snap_rect_of(&stacked, viewport);
        assert_eq!(snap.max.y, 643.0, "the row on the toolbar is reserved");
        assert_eq!(snap.min.y, 19.0);
        // Floating clear of the toolbar: not anchored, not reserved.
        let floating = [band(500.0, 540.0), band(683.0, 720.0)];
        assert_eq!(snap_rect_of(&floating, viewport).max.y, 683.0);
    }

    /// Chrome that would swallow the screen falls back to the whole viewport: a
    /// rect no window fits in would clamp every window to one point, which is
    /// worse than the overlap it avoids.
    #[test]
    fn chrome_that_swallows_the_screen_reserves_nothing() {
        let viewport = Vec2::new(800.0, 600.0);
        let everything = Rect {
            min: Vec2::ZERO,
            max: viewport,
        };
        assert_eq!(
            snap_rect_of(&[everything], viewport),
            Rect {
                min: Vec2::ZERO,
                max: viewport
            },
        );
    }

    /// The on-screen clamp measures the viewport in the **floater's** units, so
    /// it still fires when the user has turned `UiScale` up.
    ///
    /// The regression for the bug the floater registry sweep found. A
    /// `Window`'s `width()` has no `UiScale` in it, while `Floater::position` is
    /// a `Val::Px` offset that `UiScale` multiplies — so comparing them directly
    /// told the clamp a `UiScale` 2 screen had twice the room the UI really had,
    /// and a window dragged off the right edge was never pulled back.
    ///
    /// Driven through the real system rather than `clamp_position`, because the
    /// unit mix-up was in how the system *derived* the viewport and a test of
    /// the pure helper could not have seen it.
    #[test]
    fn the_clamp_reads_the_viewport_in_ui_scale_units() -> Result<(), TestError> {
        /// The window's width in physical / window-logical pixels; the UI has
        /// half of this in its own units once `UiScale` is 2.
        const WINDOW_WIDTH: u32 = 1000;
        /// The window's height, likewise.
        const WINDOW_HEIGHT: u32 = 800;
        /// A position well past the UI-logical right edge (500) but comfortably
        /// inside the window-logical one (1000) — the gap the bug lived in.
        const OFF_SCREEN_X: f32 = 900.0;

        let mut app = App::new();
        app.insert_resource(UiScale(2.0))
            .add_systems(Update, clamp_floaters_on_screen);
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(WINDOW_WIDTH, WINDOW_HEIGHT),
                ..Window::default()
            },
            PrimaryWindow,
        ));
        let floater = app
            .world_mut()
            .spawn((
                Floater {
                    id: "clamped",
                    key: None,
                    stack_seq: 0,
                    position: Vec2::new(OFF_SCREEN_X, 20.0),
                    content_size: None,
                    minimized: false,
                    docked_in: None,
                    last_host: None,
                    preferred_host: None,
                    min_size: RESIZE_FLOOR,
                    caps: FloaterCaps {
                        resizable: true,
                        minimizable: true,
                        closable: true,
                        dockable: true,
                    },
                    fit_pending: false,
                },
                // A measured box, as the previous frame's layout would leave: 200
                // UI-logical pixels wide at `UiScale` 2 is 400 physical.
                ComputedNode {
                    size: Vec2::new(400.0, 200.0),
                    inverse_scale_factor: 0.5,
                    ..ComputedNode::default()
                },
                UiPanelShown(true),
            ))
            .id();
        app.update();

        let clamped = app
            .world()
            .entity(floater)
            .get::<Floater>()
            .ok_or("the floater lost its state")?
            .position;
        // The UI has 500 of its own pixels of width, so the far bound is
        // 500 - MIN_VISIBLE. Before the fix the clamp compared against 1000 and
        // left the window exactly where it was.
        assert!(
            clamped.x < OFF_SCREEN_X,
            "the clamp did not fire at UiScale 2: the window is still at \
             {clamped:?}, {OFF_SCREEN_X} UI-logical pixels along a screen only \
             500 wide in those units"
        );
        Ok(())
    }

    /// A window spawned and shown in one frame is first laid out before its
    /// content slot has its size; the fit on open waits for the slot rather
    /// than fit that first, smaller box and leave the window's bottom off the
    /// screen once it grows (the group profile, found live: its notice's
    /// message field ended up under the chat bar).
    #[test]
    fn the_fit_on_open_waits_for_the_content_size() -> Result<(), TestError> {
        /// The screen's height, which the window's real height does not fit
        /// below its opening position.
        const SCREEN_HEIGHT: u32 = 800;
        /// The content height the window asks for.
        const CONTENT_HEIGHT: f32 = 700.0;
        /// The title bar's height above it.
        const TITLE_HEIGHT: f32 = 31.0;

        let mut app = App::new();
        app.insert_resource(UiScale(1.0))
            .add_systems(Update, clamp_floaters_on_screen);
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1000, SCREEN_HEIGHT),
                ..Window::default()
            },
            PrimaryWindow,
        ));
        let measured = |height: f32| ComputedNode {
            size: Vec2::new(400.0, height),
            inverse_scale_factor: 1.0,
            ..ComputedNode::default()
        };
        let parts_entity = |world: &mut World| world.spawn(measured(0.0)).id();
        let content = parts_entity(app.world_mut());
        let title_bar = parts_entity(app.world_mut());
        let title_text = parts_entity(app.world_mut());
        let floater = app
            .world_mut()
            .spawn((
                Floater {
                    id: "fitted",
                    key: None,
                    stack_seq: 0,
                    position: Vec2::new(100.0, 200.0),
                    content_size: Some(Vec2::new(400.0, CONTENT_HEIGHT)),
                    minimized: false,
                    docked_in: None,
                    last_host: None,
                    preferred_host: None,
                    min_size: RESIZE_FLOOR,
                    caps: FloaterCaps {
                        resizable: false,
                        minimizable: true,
                        closable: true,
                        dockable: true,
                    },
                    fit_pending: true,
                },
                FloaterParts {
                    title_bar,
                    title_text,
                    content,
                    close_button: None,
                    resize_handle: None,
                    minimize_button: None,
                    minimize_glyph: None,
                    dock_button: None,
                    dock_glyph: None,
                },
                // The first layout: the slot holds a loading line.
                measured(TITLE_HEIGHT + 20.0),
                UiPanelShown(true),
            ))
            .id();
        app.world_mut().entity_mut(content).insert(measured(20.0));
        app.update();
        let first = app
            .world()
            .get::<Floater>(floater)
            .ok_or("the floater lost its state")?;
        assert!(
            first.fit_pending,
            "the window was fitted at its loading size"
        );

        // The next layout, with the slot at the size it asked for.
        app.world_mut()
            .entity_mut(content)
            .insert(measured(CONTENT_HEIGHT));
        app.world_mut()
            .entity_mut(floater)
            .insert(measured(TITLE_HEIGHT + CONTENT_HEIGHT));
        app.update();
        let fitted = app
            .world()
            .get::<Floater>(floater)
            .ok_or("the floater lost its state")?;
        assert!(!fitted.fit_pending, "the window was never fitted");
        let bottom = fitted.position.y + TITLE_HEIGHT + CONTENT_HEIGHT;
        assert!(
            bottom <= f32::from(u16::try_from(SCREEN_HEIGHT)?),
            "the window's bottom is off the screen at {bottom}"
        );
        Ok(())
    }

    /// Bring-to-front hands out strictly increasing z values, so the last-raised
    /// floater is always on top and no raise renumbers the others.
    #[test]
    fn raising_hands_out_increasing_z() {
        let mut top = FloaterZTop::default();
        let first = top.next();
        let second = top.next();
        let third = top.next();
        assert!(
            first < second && second < third,
            "each raise must take a value above the last: {first}, {second}, {third}"
        );
    }

    /// The mark stops under the bars however many raises one frame hands out —
    /// the backstop behind the renumbering, which only runs between frames.
    #[test]
    fn the_mark_never_climbs_over_the_bars() {
        let mut top = FloaterZTop(FLOATER_Z_RENUMBER_AT);
        let highest = core::iter::repeat_with(|| top.next())
            .take(20_000)
            .max()
            .unwrap_or(0);
        assert_eq!(highest, FLOATER_Z_CEILING);
        assert!(
            highest < BOTTOM_BAR_Z,
            "a window at z {highest} paints over the bars at {BOTTOM_BAR_Z}"
        );
    }

    /// **A whole session of raises leaves every window under the planes drawn
    /// over them** ([[viewer-combo-stops-opening]]).
    ///
    /// Every press in a window raises it, so the mark climbs for the whole
    /// session; once it passes the renumbering threshold the free windows are
    /// packed back down to `1..=N`. What must survive the packing is the only
    /// thing a z value means — which window is in front of which — and what must
    /// not be touched is a window that was never raised (0) or a docked one
    /// (its host's plane).
    #[test]
    fn a_long_session_of_raises_is_packed_back_down_in_order() -> Result<(), TestError> {
        let (mut app, root, host) = floater_app();
        let back = spawn_one(&mut app, root);
        let middle = spawn_one(&mut app, root);
        let front = spawn_one(&mut app, root);
        let never_raised = spawn_one(&mut app, root);
        let docked = spawn_one(&mut app, root);
        command(&mut app, docked, FloaterOp::ToggleDock);
        let host_z = 7;
        app.world_mut()
            .entity_mut(host)
            .insert(GlobalZIndex(host_z));
        app.world_mut()
            .entity_mut(docked)
            .insert(GlobalZIndex(host_z));

        // A long session: the mark has just passed the threshold, and the three
        // windows took their places on the way up, gaps and all.
        for (window, z) in [(back, 12), (middle, 3_000), (front, FLOATER_Z_RENUMBER_AT)] {
            app.world_mut().entity_mut(window).insert(GlobalZIndex(z));
        }
        app.world_mut().resource_mut::<FloaterZTop>().0 = FLOATER_Z_RENUMBER_AT.saturating_add(1);
        app.update();

        let z_of = |app: &App, entity: Entity| app.world().get::<GlobalZIndex>(entity).map(|z| z.0);
        let packed = [z_of(&app, back), z_of(&app, middle), z_of(&app, front)];
        assert_eq!(
            packed,
            [Some(1), Some(2), Some(3)],
            "the raised windows are packed to 1..=N, back to front"
        );
        assert_eq!(
            app.world().resource::<FloaterZTop>().0,
            4,
            "the mark follows"
        );
        assert_eq!(
            z_of(&app, never_raised),
            Some(0),
            "an unraised window stays at 0"
        );
        assert_eq!(
            z_of(&app, docked),
            Some(host_z),
            "a docked window keeps its host's plane"
        );

        // And raising after the packing still puts the raised window in front.
        command(&mut app, back, FloaterOp::BringToFront);
        assert!(z_of(&app, back) > z_of(&app, front));
        Ok(())
    }

    /// **Opening a window raises it**, without the feature that opened it
    /// having to ask.
    ///
    /// The shape of the bug this pins: a button in one window opens another,
    /// and the click that pressed the button has already raised the window it
    /// landed in. A feature that only flips the other window's `UiPanelShown`
    /// used to open it *behind* the one that asked for the pick.
    #[test]
    fn showing_a_floater_raises_it_over_the_window_that_opened_it() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let opener = spawn_one(&mut app, root);
        let opened = spawn_one(&mut app, root);
        // The press on the opener's button raises the opener — the root
        // observer's own `BringToFront`, before the feature runs at all.
        command(&mut app, opener, FloaterOp::BringToFront);

        // All the feature does is make its window visible.
        app.world_mut()
            .get_mut::<UiPanelShown>(opened)
            .ok_or("the floater lost its `UiPanelShown`")?
            .0 = true;
        app.update();

        let opener_z = app
            .world()
            .get::<GlobalZIndex>(opener)
            .ok_or("the opener lost its z")?
            .0;
        let opened_z = app
            .world()
            .get::<GlobalZIndex>(opened)
            .ok_or("the opened floater lost its z")?
            .0;
        assert!(
            opened_z > opener_z,
            "a window that just became visible must sit above the one whose              button opened it: opened z {opened_z}, opener z {opener_z}"
        );
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            Some(opened),
            "and it becomes the active window"
        );
        Ok(())
    }

    /// Re-asserting that an already-shown window is shown does **not** raise it
    /// again — the raise is on the hidden → shown *edge*, not on every write.
    ///
    /// Several features mirror a toggle's state into `UiPanelShown` every
    /// frame, which marks it changed every frame. Raising on change rather than
    /// on transition would pin such a window in front of everything for as long
    /// as it stayed open.
    #[test]
    fn re_asserting_shown_does_not_keep_raising() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let first = spawn_one(&mut app, root);
        let second = spawn_one(&mut app, root);
        let show = |app: &mut App, floater: Entity| -> Result<(), TestError> {
            app.world_mut()
                .get_mut::<UiPanelShown>(floater)
                .ok_or("the floater lost its `UiPanelShown`")?
                .0 = true;
            app.update();
            Ok(())
        };
        show(&mut app, first)?;
        show(&mut app, second)?;

        // The first window re-asserts its own visibility, as a toggle-mirroring
        // system does every frame.
        show(&mut app, first)?;

        let first_z = app
            .world()
            .get::<GlobalZIndex>(first)
            .ok_or("the first floater lost its z")?
            .0;
        let second_z = app
            .world()
            .get::<GlobalZIndex>(second)
            .ok_or("the second floater lost its z")?
            .0;
        assert!(
            second_z > first_z,
            "the window opened last must stay on top: first z {first_z},              second z {second_z}"
        );
        Ok(())
    }

    /// Closing a floater hides it (via its `UiPanelShown`, the flag a consumer
    /// keeps its own open state in step with) and clears it as active.
    #[test]
    fn closing_hides_and_clears_active() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        command(&mut app, floater, FloaterOp::BringToFront);
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            Some(floater),
            "a raise makes the floater active"
        );

        command(&mut app, floater, FloaterOp::Close);
        let shown = app
            .world()
            .get::<UiPanelShown>(floater)
            .ok_or("the floater lost its `UiPanelShown`")?;
        assert!(!shown.0, "closing must hide the floater");
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            None,
            "closing the active floater clears it"
        );
        Ok(())
    }

    /// Minimize collapses the content out of the layout (leaving the title bar),
    /// and restore brings it back — with the button glyph swapping either way.
    #[test]
    fn minimize_hides_the_content_and_restore_returns_it() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        let parts = *app
            .world()
            .get::<FloaterParts>(floater)
            .ok_or("the floater has no parts")?;

        command(&mut app, floater, FloaterOp::ToggleMinimize);
        assert_eq!(
            app.world()
                .get::<Node>(parts.content)
                .ok_or("the content lost its `Node`")?
                .display,
            Display::None,
            "minimizing must take the content out of the layout"
        );

        command(&mut app, floater, FloaterOp::ToggleMinimize);
        assert_eq!(
            app.world()
                .get::<Node>(parts.content)
                .ok_or("the content lost its `Node`")?
                .display,
            Display::Flex,
            "restoring must bring the content back"
        );
        Ok(())
    }

    /// Docking reparents the floater into the host and puts it in flow; tearing
    /// off returns it under the UI root as an absolutely-placed free window and
    /// raises it.
    #[test]
    fn docking_reparents_into_the_host_and_tearing_off_restores() -> Result<(), TestError> {
        let (mut app, root, host) = floater_app();
        let floater = spawn_one(&mut app, root);

        command(&mut app, floater, FloaterOp::ToggleDock);
        assert_eq!(
            app.world().get::<ChildOf>(floater).map(ChildOf::parent),
            Some(host),
            "docking must reparent the floater into the host"
        );
        assert_eq!(
            app.world()
                .get::<Node>(floater)
                .ok_or("the floater lost its `Node`")?
                .position_type,
            PositionType::Relative,
            "a docked floater flows in the host, not by absolute inset"
        );

        command(&mut app, floater, FloaterOp::ToggleDock);
        assert_eq!(
            app.world().get::<ChildOf>(floater).map(ChildOf::parent),
            Some(root),
            "tearing off must reparent the floater back under the UI root"
        );
        assert_eq!(
            app.world()
                .get::<Node>(floater)
                .ok_or("the floater lost its `Node`")?
                .position_type,
            PositionType::Absolute,
            "a torn-off floater is placed by absolute inset again"
        );
        Ok(())
    }

    /// Bringing a floater to the front raises it above the others and marks it
    /// active — the front-most concept, driven through the command system.
    #[test]
    fn bringing_to_front_raises_above_the_others() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let first = spawn_one(&mut app, root);
        let second = spawn_one(&mut app, root);

        command(&mut app, first, FloaterOp::BringToFront);
        command(&mut app, second, FloaterOp::BringToFront);

        let first_z = app
            .world()
            .get::<GlobalZIndex>(first)
            .ok_or("the first floater lost its z")?
            .0;
        let second_z = app
            .world()
            .get::<GlobalZIndex>(second)
            .ok_or("the second floater lost its z")?
            .0;
        assert!(
            second_z > first_z,
            "the last floater raised must sit above the earlier one: {second_z} vs {first_z}"
        );
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            Some(second),
            "the last floater raised is the active one"
        );
        Ok(())
    }

    /// Marker the test content builder puts on the one node it spawns.
    #[derive(Component)]
    struct TestContent;

    /// Marker resource the test content builder inserts (standing in for a
    /// module's `XUi`).
    #[derive(Resource)]
    struct TestContentBuilt;

    /// The stand-in for a module's first-open content builder.
    fn build_test_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
        commands.spawn((Node::default(), TestContent, ChildOf(handle.content)));
        commands.insert_resource(TestContentBuilt);
    }

    /// The deferred-content lifecycle: chrome-only while closed (openable by
    /// stable id even though no module resource exists), content built exactly
    /// once on the first open, and kept alive — not rebuilt — across
    /// close/reopen.
    #[test]
    fn deferred_content_builds_once_on_first_open() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        let handle = {
            let world = app.world();
            let parts = world
                .get::<FloaterParts>(floater)
                .ok_or("the floater lost its parts")?;
            FloaterHandle {
                root: floater,
                content: parts.content,
                title_text: parts.title_text,
            }
        };
        let builder = app.world_mut().register_system(build_test_content);
        app.world_mut()
            .entity_mut(floater)
            .insert(DeferredFloaterContent { builder, handle });
        app.update();

        // Closed: chrome only — no content, no resource, but the by-id lookup
        // (the opener's path) finds the panel.
        assert!(!app.world().contains_resource::<TestContentBuilt>());
        {
            let world = app.world_mut();
            let mut state = bevy::ecs::system::SystemState::<(
                Query<(Entity, &Floater)>,
                Query<&mut UiPanelShown>,
            )>::new(world);
            let (floaters_query, mut panels) = state.get_mut(world)?;
            assert_eq!(floater_panel(&floaters_query, "test"), Some(floater));
            // The opener: toggle by id (first open).
            toggle_floater(&floaters_query, &mut panels, "test");
        }
        app.update();

        // Open: built exactly once, deferral marker gone.
        assert!(app.world().contains_resource::<TestContentBuilt>());
        assert!(app.world().get::<DeferredFloaterContent>(floater).is_none());
        let mut content = app.world_mut().query_filtered::<(), With<TestContent>>();
        assert_eq!(content.iter(app.world()).count(), 1);

        // Close and reopen: still exactly one content node (kept alive, not
        // rebuilt).
        for _ in 0..2 {
            let world = app.world_mut();
            let mut state = bevy::ecs::system::SystemState::<(
                Query<(Entity, &Floater)>,
                Query<&mut UiPanelShown>,
            )>::new(world);
            let (floaters_query, mut panels) = state.get_mut(world)?;
            toggle_floater(&floaters_query, &mut panels, "test");
            state.apply(world);
            app.update();
        }
        let mut content = app.world_mut().query_filtered::<(), With<TestContent>>();
        assert_eq!(content.iter(app.world()).count(), 1);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Keyed instances: one window per subject.
    // -----------------------------------------------------------------------

    /// **The bug this scaffold exists for** (`viewer-profile-floater-single-\
    /// instance`): two subjects are two windows, side by side, each showing its
    /// own subject — not one window re-pointed at whoever was opened last.
    #[test]
    fn a_second_subject_opens_its_own_window() -> Result<(), TestError> {
        let (mut app, _root, _host) = floater_app();
        let (first, spawned_first) = open_keyed(&mut app, "resident-a")?;
        let (second, spawned_second) = open_keyed(&mut app, "resident-b")?;

        assert!(spawned_first && spawned_second, "both opens spawned");
        assert!(
            first != second,
            "the second subject reused the first window"
        );
        assert_eq!(keyed_count(&mut app), 2, "two windows of the kind are live");
        let world = app.world();
        let (Some(one), Some(two)) = (world.get::<Floater>(first), world.get::<Floater>(second))
        else {
            return Err("a window lost its state".into());
        };
        assert_eq!(
            one.key().map(FloaterKey::as_str),
            Some("resident-a"),
            "the first window shows the first subject"
        );
        assert_eq!(two.key().map(FloaterKey::as_str), Some("resident-b"));
        // Cascaded, so the second window is reachable rather than exactly
        // behind the first — the reference's `stackWith` offset.
        assert_eq!(one.geometry().position, KEYED_POSITION);
        assert_eq!(
            two.geometry().position,
            Vec2::new(
                KEYED_POSITION.x + CASCADE_STEP,
                KEYED_POSITION.y + CASCADE_STEP
            ),
            "the second window did not cascade off the first"
        );
        // Both open: a second profile must not close the first.
        for window in [first, second] {
            assert_eq!(
                world.get::<UiPanelShown>(window).map(|shown| shown.0),
                Some(true)
            );
        }
        // And the new one is in front of — not behind — the window already up,
        // which is what a raise routed through the manager's command pass would
        // have missed on the frame the window was spawned.
        let z_of = |entity: Entity| world.get::<GlobalZIndex>(entity).map(|index| index.0);
        let (Some(front), Some(back)) = (z_of(second), z_of(first)) else {
            return Err("a window lost its z-index".into());
        };
        assert!(
            front > back,
            "the newly opened window ({front}) is behind the first ({back})"
        );
        assert_eq!(
            world.resource::<ActiveFloater>().0,
            Some(second),
            "the newly opened window is not the active one"
        );
        Ok(())
    }

    /// Re-opening a subject already on screen raises **its** window rather than
    /// spawning a second copy of the same person.
    #[test]
    fn the_same_subject_reuses_its_window() -> Result<(), TestError> {
        let (mut app, _root, _host) = floater_app();
        let (first, _) = open_keyed(&mut app, "resident-a")?;
        let (again, spawned) = open_keyed(&mut app, "resident-a")?;
        assert_eq!(again, first, "the same subject opened a second window");
        assert!(!spawned, "the reopen spawned instead of reusing");
        assert_eq!(keyed_count(&mut app), 1);
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            Some(first),
            "a reopen must bring that subject's window to the front"
        );
        Ok(())
    }

    /// Closing a keyed window **ends** it — the entity and everything on it,
    /// including the per-instance state a consumer hangs there — while the
    /// other subject's window is untouched. A singleton, for contrast, only
    /// hides.
    #[test]
    fn closing_a_keyed_window_ends_it() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let singleton = spawn_one(&mut app, root);
        let (first, _) = open_keyed(&mut app, "resident-a")?;
        let (second, _) = open_keyed(&mut app, "resident-b")?;

        command(&mut app, first, FloaterOp::Close);
        assert!(
            app.world().get_entity(first).is_err(),
            "a closed keyed window must be gone, not hidden"
        );
        assert_eq!(
            keyed_count(&mut app),
            1,
            "the other subject's window went too"
        );
        assert_eq!(
            app.world().get::<UiPanelShown>(second).map(|shown| shown.0),
            Some(true),
            "closing one window closed the other"
        );

        command(&mut app, singleton, FloaterOp::Close);
        assert!(
            app.world().get_entity(singleton).is_ok(),
            "a singleton must survive its close — its content is built once and kept"
        );
        assert_eq!(
            app.world()
                .get::<UiPanelShown>(singleton)
                .map(|shown| shown.0),
            Some(false)
        );
        Ok(())
    }

    /// **Two instances of one window get two pickers**, and the same control
    /// pressed twice gets the one it already has.
    ///
    /// This is the whole of the bug: About Region is one window per region, so
    /// two of them are open after walking across a border, and their Add
    /// buttons carry the same field name. A key made of the field alone gave
    /// them one picker — the second Add restarted the first's — and the pick
    /// then landed on whichever window still held the claim.
    #[test]
    fn a_picker_is_keyed_by_its_opener_as_well_as_its_field() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let (region_a, _) = open_keyed(&mut app, "region-a")?;
        let (region_b, _) = open_keyed(&mut app, "region-b")?;
        let singleton = spawn_one(&mut app, root);
        // One Add button per window, and one loose control in no window at all.
        let add_a = app.world_mut().spawn(ChildOf(region_a)).id();
        let add_b = app.world_mut().spawn(ChildOf(region_b)).id();
        let in_singleton = app.world_mut().spawn(ChildOf(singleton)).id();
        let orphan = app.world_mut().spawn_empty().id();
        app.update();

        let world = app.world_mut();
        let mut state = bevy::ecs::system::SystemState::<(
            Query<&ChildOf>,
            Query<(Entity, &Floater)>,
        )>::new(world);
        let (parents, floaters) = state.get(world)?;
        let identify = |control: Entity| picker_identity(control, "allowed", &parents, &floaters);

        let (owner_a, key_a) = identify(add_a);
        let (owner_b, key_b) = identify(add_b);
        assert_eq!(owner_a, Some(region_a), "the owner is the opening window");
        assert_eq!(owner_b, Some(region_b));
        assert_ne!(
            key_a, key_b,
            "the same field in two instances of one window is two pickers"
        );
        assert_eq!(
            identify(add_a).1,
            key_a,
            "pressing the same control again finds the picker it already has"
        );
        assert_ne!(
            identify(add_a).1,
            picker_identity(add_a, "banned", &parents, &floaters).1,
            "two fields of one window are two pickers"
        );

        let (owner_singleton, key_singleton) = identify(in_singleton);
        assert_eq!(owner_singleton, Some(singleton));
        assert_ne!(
            key_singleton, key_a,
            "a singleton opener is still an opener, and its id is in the key"
        );

        let (owner_orphan, key_orphan) = identify(orphan);
        assert_eq!(
            owner_orphan, None,
            "a control in no window has no owner to close with"
        );
        assert_eq!(
            key_orphan,
            FloaterKey::subject(&"allowed"),
            "and the field alone tells its pickers apart"
        );
        Ok(())
    }

    /// A picker **closes with the window that opened it**, whether that window
    /// was despawned (a keyed opener's Close ends it) or merely hidden (a
    /// singleton's does not).
    ///
    /// The two halves are one test because the failure they guard against is
    /// one bug wearing two hats: a picker that outlives its opener answers for
    /// a window that is gone, and which of the two ways the opener left is an
    /// implementation detail of the opener, not of the picker.
    #[test]
    fn a_picker_closes_with_the_window_that_opened_it() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();

        // A keyed opener: its Close despawns it.
        let (keyed_opener, _) = open_keyed(&mut app, "region-a")?;
        let (keyed_picker, _) = open_keyed(&mut app, "picker-for-region-a")?;
        app.world_mut()
            .entity_mut(keyed_picker)
            .insert(FloaterOwner(keyed_opener));
        app.update();
        assert!(
            app.world().get_entity(keyed_picker).is_ok(),
            "the picker stands while its opener does"
        );

        command(&mut app, keyed_opener, FloaterOp::Close);
        // One more frame: the pass sees the despawn and writes the close, and
        // the command pass carries it out in that same frame.
        app.update();
        assert!(
            app.world().get_entity(keyed_picker).is_err(),
            "a picker whose opener was despawned must go with it"
        );

        // A singleton opener: it spawns hidden, so show it first — its Close
        // only hides it again.
        let singleton_opener = spawn_one(&mut app, root);
        show(&mut app, singleton_opener);
        let (hidden_picker, _) = open_keyed(&mut app, "picker-for-the-singleton")?;
        app.world_mut()
            .entity_mut(hidden_picker)
            .insert(FloaterOwner(singleton_opener));
        app.update();
        assert!(
            app.world().get_entity(hidden_picker).is_ok(),
            "the picker stands while its opener is shown"
        );

        command(&mut app, singleton_opener, FloaterOp::Close);
        app.update();
        assert!(
            app.world().get_entity(hidden_picker).is_err(),
            "a picker whose opener was hidden must go too — hiding is the only signal a \
             singleton can give"
        );
        Ok(())
    }

    /// An **armed close guard** refuses the close and says so; the answer to its
    /// own question goes through, and a disarmed guard is no guard at all.
    #[test]
    fn a_dirty_window_is_asked_about_before_it_closes() -> Result<(), TestError> {
        /// Every held-back close since the last frame, oldest first.
        fn held_back(app: &mut App) -> Vec<Entity> {
            app.world_mut()
                .resource_mut::<Messages<FloaterCloseRequested>>()
                .drain()
                .map(|request| request.floater)
                .collect()
        }

        let (mut app, root, _host) = floater_app();
        let editor = spawn_one(&mut app, root);
        show(&mut app, editor);
        app.world_mut()
            .entity_mut(editor)
            .insert(FloaterCloseGuard::new(true));
        app.update();
        command(&mut app, editor, FloaterOp::BringToFront);

        command(&mut app, editor, FloaterOp::Close);
        assert_eq!(
            app.world().get::<UiPanelShown>(editor).map(|shown| shown.0),
            Some(true),
            "an armed guard leaves the window standing"
        );
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            Some(editor),
            "a close that did not happen must not clear the active floater"
        );
        assert_eq!(
            held_back(&mut app),
            vec![editor],
            "and names it, so whoever armed the guard can ask"
        );

        // The person answered "discard".
        command(&mut app, editor, FloaterOp::CloseNow);
        assert_eq!(
            app.world().get::<UiPanelShown>(editor).map(|shown| shown.0),
            Some(false),
            "the answer to the guard's own question is not asked again"
        );
        assert!(held_back(&mut app).is_empty(), "and asks nothing further");

        // Saved: the guard is disarmed, and an ordinary close is ordinary again.
        app.world_mut()
            .entity_mut(editor)
            .insert((UiPanelShown(true), FloaterCloseGuard::new(false)));
        app.update();
        drop(held_back(&mut app));
        command(&mut app, editor, FloaterOp::Close);
        assert_eq!(
            app.world().get::<UiPanelShown>(editor).map(|shown| shown.0),
            Some(false),
            "a disarmed guard holds nothing back"
        );
        assert!(held_back(&mut app).is_empty());
        Ok(())
    }

    /// An owner that goes away closes its picker **whatever its guard says** —
    /// the question "discard your edits?" is unanswerable once the window those
    /// edits were for is gone, and asking it every frame is what a refusable
    /// close would do here.
    #[test]
    fn a_guard_does_not_outlive_its_owner() -> Result<(), TestError> {
        let (mut app, _root, _host) = floater_app();
        let (opener, _) = open_keyed(&mut app, "region-a")?;
        let (picker, _) = open_keyed(&mut app, "picker-for-region-a")?;
        app.world_mut()
            .entity_mut(picker)
            .insert((FloaterOwner(opener), FloaterCloseGuard::new(true)));
        app.update();

        command(&mut app, opener, FloaterOp::Close);
        app.update();
        assert!(
            app.world().get_entity(picker).is_err(),
            "an armed guard must not keep a picker alive over an owner that is gone"
        );
        Ok(())
    }

    /// **The click that opens a window also raises the window it came from**,
    /// and the new window must still land in front.
    ///
    /// Seen live: double-clicking a group row inside a resident's profile
    /// opened the group's window *behind* the profile, and clicking the row
    /// again just repeated it. Both effects are one press — the row's handler
    /// asks for the new window, and the press bubbles to the profile's root
    /// observer as a `BringToFront` — so whichever raise is applied last wins.
    /// This drives that exact frame: a raise pending for the old window, an
    /// open running after the command pass ([`FloaterSystems::Commands`]).
    #[test]
    fn a_window_opened_by_a_click_lands_above_the_window_clicked() -> Result<(), TestError> {
        /// Set by the test for the frame the fixture should open on.
        #[derive(Resource, Default)]
        struct OpenRequest(Option<FloaterKey>);

        let (mut app, root, _host) = floater_app();
        app.init_resource::<OpenRequest>();
        app.add_systems(
            Update,
            (|mut request: ResMut<OpenRequest>, mut floaters: KeyedFloaters| {
                if let Some(key) = request.0.take() {
                    let _opened = floaters.open(keyed_spec(), key);
                }
            })
            .after(FloaterSystems::Commands),
        );
        let clicked = spawn_one(&mut app, root);

        // One frame carrying both halves of the press.
        app.world_mut().resource_mut::<OpenRequest>().0 = Some(FloaterKey::subject(&"resident-a"));
        app.world_mut()
            .resource_mut::<Messages<FloaterCommand>>()
            .write(FloaterCommand {
                floater: clicked,
                op: FloaterOp::BringToFront,
            });
        app.update();

        let opened = {
            let world = app.world_mut();
            world
                .query::<(Entity, &Floater)>()
                .iter(world)
                .find_map(|(entity, floater)| (floater.id == KEYED_ID).then_some(entity))
                .ok_or("the click opened no window")?
        };
        let world = app.world();
        let z_of = |entity: Entity| world.get::<GlobalZIndex>(entity).map(|index| index.0);
        let (Some(front), Some(back)) = (z_of(opened), z_of(clicked)) else {
            return Err("a window lost its z-index".into());
        };
        assert!(
            front > back,
            "the window the click opened ({front}) is behind the window it was clicked in ({back})"
        );
        Ok(())
    }

    /// A keyed kind has no singleton for the by-id openers to find, however
    /// many of its instances are open — so a menu entry or `SL_VIEWER_OPEN_\
    /// FLOATER` cannot half-open one without a subject.
    #[test]
    fn a_keyed_kind_has_no_singleton_to_find() -> Result<(), TestError> {
        let (mut app, _root, _host) = floater_app();
        let _open = open_keyed(&mut app, "resident-a")?;
        let world = app.world_mut();
        let mut state = bevy::ecs::system::SystemState::<Query<(Entity, &Floater)>>::new(world);
        let floaters = state.get(world)?;
        assert_eq!(floater_panel(&floaters, KEYED_ID), None);
        Ok(())
    }

    /// What each kind of window stores its geometry under: a singleton its bare
    /// id, a keyed instance nothing at all — the reference's `getControlName`
    /// for a `UUID` key, and the reason a session of browsing residents does
    /// not grow the settings file by one rect per resident.
    #[test]
    fn only_a_singleton_gets_a_settings_key() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let singleton = spawn_one(&mut app, root);
        let (first, _) = open_keyed(&mut app, "resident-a")?;
        let (second, _) = open_keyed(&mut app, "about-region/handle/7/experience-allowed")?;
        let world = app.world();
        let persist_id =
            |entity: Entity| world.get::<Floater>(entity).and_then(Floater::persist_id);
        assert_eq!(persist_id(singleton), Some("test".to_owned()));
        assert_eq!(persist_id(first), None);
        assert_eq!(
            persist_id(second),
            None,
            "a picker keyed on the window that opened it persists nothing either — an entry \
             per region ever visited is what `FloaterKey` exists to avoid"
        );
        Ok(())
    }

    // -----------------------------------------------------------------------
    // The disabled state: the chrome gestures, refused.
    // -----------------------------------------------------------------------

    /// Trigger a primary press on `entity` and settle a frame — the observer
    /// call a real click makes, without a picking backend to aim one.
    fn press(app: &mut App, entity: Entity) {
        let event = PointerPress {
            entity,
            pointer: Pointer::new(PointerId::Mouse, pointer_location()),
            button: PointerButton::Primary,
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            count: 1,
        };
        app.world_mut().trigger(event);
        app.update();
    }

    /// Trigger a primary drag of `delta` on `entity` and settle a frame.
    fn drag(app: &mut App, entity: Entity, delta: Vec2) {
        let event = PointerDrag {
            entity,
            pointer: Pointer::new(PointerId::Mouse, pointer_location()),
            button: PointerButton::Primary,
            distance: delta,
            delta,
        };
        app.world_mut().trigger(event);
        app.update();
    }

    /// A pointer location on no render target — the events are triggered by
    /// hand, so nothing reads it.
    fn pointer_location() -> bevy::picking::pointer::Location {
        bevy::picking::pointer::Location {
            target: bevy::camera::NormalizedRenderTarget::None {
                width: 800,
                height: 600,
            },
            position: Vec2::ZERO,
        }
    }

    /// A floater's chrome parts.
    fn parts_of(app: &App, floater: Entity) -> Option<FloaterParts> {
        app.world().get::<FloaterParts>(floater).copied()
    }

    /// A floater's live position, size and minimized flag.
    fn state_of(app: &App, floater: Entity) -> Option<(Vec2, Option<Vec2>, bool)> {
        app.world()
            .get::<Floater>(floater)
            .map(|state| (state.position, state.content_size, state.minimized))
    }

    /// A floater wearing [`InteractionDisabled`](bevy::ui::InteractionDisabled)
    /// does not move, resize or minimize — but a press still raises it, because
    /// bringing a window to the front is not a change to it.
    #[test]
    fn a_disabled_floater_refuses_its_chrome() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        let parts = parts_of(&app, floater).ok_or("the floater has no chrome")?;
        let grip = parts
            .resize_handle
            .ok_or("a resizable floater has a grip")?;
        let minimize = parts
            .minimize_button
            .ok_or("a minimizable floater has one")?;
        let before = state_of(&app, floater).ok_or("the floater lost its state")?;

        app.world_mut()
            .entity_mut(floater)
            .insert(bevy::ui::InteractionDisabled);
        app.update();

        drag(&mut app, parts.title_bar, Vec2::new(25.0, 15.0));
        drag(&mut app, grip, Vec2::new(40.0, 30.0));
        press(&mut app, minimize);

        assert_eq!(
            state_of(&app, floater),
            Some(before),
            "position, size and the minimized flag all held"
        );
        assert_eq!(
            app.world().resource::<ActiveFloater>().0,
            Some(floater),
            "the press still raised it to the front"
        );
        Ok(())
    }

    /// The marker on **one button** takes away that one affordance: a floater
    /// whose close button is disabled still minimizes. The enabled halves are
    /// asserted too, so the refusals above are a rule and not a dead observer.
    #[test]
    fn one_disabled_button_leaves_the_rest_live() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        let parts = parts_of(&app, floater).ok_or("the floater has no chrome")?;
        let close = parts.close_button.ok_or("a closable floater has a close")?;
        let minimize = parts
            .minimize_button
            .ok_or("a minimizable floater has one")?;
        // Open it, so a refused close is visible as "still shown".
        {
            let mut shown = app
                .world_mut()
                .get_mut::<UiPanelShown>(floater)
                .ok_or("the floater has no panel flag")?;
            shown.0 = true;
        }
        app.update();

        app.world_mut()
            .entity_mut(close)
            .insert(bevy::ui::InteractionDisabled);
        app.update();

        press(&mut app, close);
        assert_eq!(
            app.world()
                .get::<UiPanelShown>(floater)
                .map(|shown| shown.0),
            Some(true),
            "the disabled close button did not close the window"
        );

        press(&mut app, minimize);
        assert_eq!(
            state_of(&app, floater).map(|(_, _, minimized)| minimized),
            Some(true),
            "its neighbour still minimizes"
        );

        // Re-enabled, the close works — the same press, a different answer.
        app.world_mut()
            .entity_mut(close)
            .remove::<bevy::ui::InteractionDisabled>();
        app.update();
        press(&mut app, close);
        assert_eq!(
            app.world()
                .get::<UiPanelShown>(floater)
                .map(|shown| shown.0),
            Some(false),
            "an enabled close button closes it"
        );
        Ok(())
    }

    /// The title bar drags the window when nothing is disabled — the baseline
    /// the refusal above is measured against.
    #[test]
    fn an_enabled_floater_still_drags_and_resizes() -> Result<(), TestError> {
        let (mut app, root, _host) = floater_app();
        let floater = spawn_one(&mut app, root);
        let parts = parts_of(&app, floater).ok_or("the floater has no chrome")?;
        let grip = parts
            .resize_handle
            .ok_or("a resizable floater has a grip")?;

        drag(&mut app, parts.title_bar, Vec2::new(25.0, 15.0));
        assert_eq!(
            state_of(&app, floater).map(|(position, _, _)| position),
            Some(Vec2::new(55.0, 55.0)),
            "the title drag moved the window"
        );
        drag(&mut app, grip, Vec2::new(40.0, 30.0));
        assert!(
            state_of(&app, floater).is_some_and(|(_, size, _)| size.is_some()),
            "the grip drag gave the window a manual size"
        );
        Ok(())
    }

    /// **The window, driven** (`viewer-ui-widget-interaction-suite`): the title
    /// bar dragged, the grip dragged, the close button clicked — by a pointer
    /// that has to find each of them where it is drawn.
    ///
    /// The tests above are split between the pure geometry functions
    /// (`drag_position`, `resize_size`) and hand-triggered `PointerDrag`s
    /// aimed at an entity looked up through [`parts_of`]. What neither reaches
    /// is the chrome's **layout**: the grip is an absolutely-positioned node
    /// pinned to the trailing-bottom corner through a logical inset, drawn over
    /// the content and blocking it, and the title bar is stretched across a
    /// window whose width is its content's. A grip that mirrored to the wrong
    /// corner, or a title bar that stopped filling the header, would pass every
    /// test above and be un-grabbable in the viewer.
    mod scenarios {
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;

        use super::{Floater, FloaterZTop, TestError};
        use crate::floater::{
            DefaultDockHost, FloaterCaps, FloaterCommand, FloaterOp, FloaterPlugin, FloaterSpec,
            spawn_floater,
        };
        use crate::ui_combo::{ComboSelection, ComboSpec, ComboWidgetPlugin, spawn_combo};
        use crate::ui_test::interact::{self, InteractionTest, centre_of};
        use crate::ui_test::{find_by_name, settle};
        use bevy_flair::style::components::ClassList;
        use sl_viewer_ui_core::skin::FRONTMOST_CLASS;
        use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems};

        /// Where the fixture floater opens, in logical pixels.
        const START_POSITION: Vec2 = Vec2::new(120.0, 90.0);

        /// The fixture floater's content area, in logical pixels — a definite
        /// size, because the grip adjusts the *content* size and a purely
        /// content-driven window has none to adjust.
        const START_SIZE: Vec2 = Vec2::new(320.0, 220.0);

        /// One resizable floater under the real pointer stack.
        fn floater_app() -> App {
            let mut app = InteractionTest::new().build();
            app.add_plugins(FloaterPlugin);
            app.add_systems(
                Startup,
                (|mut commands: Commands, root: Res<UiRoot>| {
                    spawn_floater(
                        &mut commands,
                        root.0,
                        FloaterSpec {
                            id: "scenario",
                            title: "Scenario".to_owned(),
                            position: START_POSITION,
                            default_size: Some(START_SIZE),
                            min_size: None,
                            dock_host: None,
                            caps: FloaterCaps {
                                resizable: true,
                                minimizable: true,
                                closable: true,
                                dockable: false,
                            },
                        },
                    );
                })
                .after(UiScaffoldSystems::SpawnRoot),
            );
            settle(&mut app);
            // A floater spawns **hidden** — its opener shows it — and a
            // `Display::None` window has no box for a pointer to find, so the
            // fixture is its own opener.
            let root = find_by_name(&mut app, "floater:scenario").unwrap_or(Entity::PLACEHOLDER);
            if let Some(mut shown) = app.world_mut().get_mut::<UiPanelShown>(root) {
                shown.0 = true;
            }
            settle(&mut app);
            app
        }

        /// The floater's root entity.
        fn floater(app: &mut App) -> Option<Entity> {
            find_by_name(app, "floater:scenario")
        }

        /// Its remembered position and content size.
        fn geometry(app: &mut App) -> Option<(Vec2, Option<Vec2>)> {
            let root = floater(app)?;
            app.world()
                .get::<Floater>(root)
                .map(|state| (state.position, state.content_size))
        }

        /// The fixture window with a combo in its content area — a combo's list
        /// is a child of its window, but paints on a fixed plane of its own.
        fn combo_in_floater_app() -> App {
            let mut app = InteractionTest::new().build();
            app.add_plugins((FloaterPlugin, ComboWidgetPlugin));
            app.add_systems(
                Startup,
                (|mut commands: Commands, root: Res<UiRoot>| {
                    let handle = spawn_floater(
                        &mut commands,
                        root.0,
                        FloaterSpec {
                            id: "scenario",
                            title: "Scenario".to_owned(),
                            position: START_POSITION,
                            default_size: Some(START_SIZE),
                            min_size: None,
                            dock_host: None,
                            caps: FloaterCaps {
                                resizable: true,
                                minimizable: true,
                                closable: true,
                                dockable: false,
                            },
                        },
                    );
                    commands.entity(handle.root).insert(UiPanelShown(true));
                    let labels = ["Low".to_owned(), "Medium".to_owned(), "High".to_owned()];
                    spawn_combo(
                        &mut commands,
                        handle.content,
                        &ComboSpec {
                            element: "session-combo",
                            labels: &labels,
                            active: 0,
                            tab_index: 1,
                            font_size: 14.0,
                            translate_labels: false,
                        },
                    );
                })
                .after(UiScaffoldSystems::SpawnRoot),
            );
            settle(&mut app);
            app
        }

        /// **A combo in a window the whole session has been raising still drops
        /// its list down over that window** ([[viewer-combo-stops-opening]]).
        ///
        /// Every press in a window raises it, and the mark used to climb without
        /// end, while the list paints on a fixed plane. Past that plane the
        /// window painted over its own combo's list: the press opened a list
        /// nobody could see, the next press closed it, and the combo read as
        /// dead for the rest of the session — and fine again after a restart.
        /// The pick goes through hit-testing, so a list drawn under its window
        /// fails here however it is laid out.
        #[test]
        fn a_combo_list_opens_over_a_window_raised_all_session() -> Result<(), TestError> {
            let mut app = combo_in_floater_app();
            // Where a long session of presses left the mark: above the combo
            // lists' plane.
            app.world_mut().resource_mut::<FloaterZTop>().0 = 9_600;
            interact::click_node(&mut app, "floater-title-bar")?;
            settle(&mut app);

            interact::click_node(&mut app, "session-combo:combo")?;
            settle(&mut app);
            interact::click_node(&mut app, "combo-option:2")?;
            settle(&mut app);

            let anchor = find_by_name(&mut app, "session-combo:combo").ok_or("no combo")?;
            assert_eq!(
                app.world()
                    .get::<ComboSelection>(anchor)
                    .map(|selection| selection.active),
                Some(2),
                "the option under the pointer was the one picked"
            );
            Ok(())
        }

        /// Dragging the title bar moves the window by what the pointer
        /// travelled — and the grip, which sits on the opposite corner, moves
        /// with it.
        #[test]
        fn a_title_bar_drag_moves_the_window() -> Result<(), TestError> {
            const TRAVEL: Vec2 = Vec2::new(60.0, 40.0);

            let mut app = floater_app();
            assert_eq!(
                geometry(&mut app).map(|(position, _size)| position),
                Some(START_POSITION)
            );
            let grip_before = centre_of(&mut app, "floater-resize").ok_or("no grip")?;

            let bar = centre_of(&mut app, "floater-title-bar").ok_or("no title bar")?;
            // Component-wise `f32` throughout: the workspace's
            // `arithmetic_side_effects` lint fires on `glam`'s operators.
            let to = Vec2::new(bar.x + TRAVEL.x, bar.y + TRAVEL.y);
            interact::drag(&mut app, bar, to, 4, MouseButton::Left);
            settle(&mut app);

            let (position, size) = geometry(&mut app).ok_or("the floater lost its state")?;
            let wanted = Vec2::new(START_POSITION.x + TRAVEL.x, START_POSITION.y + TRAVEL.y);
            assert!(
                position.distance(wanted) < 1.0,
                "the window follows the pointer: {position:?} vs {wanted:?}"
            );
            assert_eq!(size, Some(START_SIZE), "moving a window does not resize it");

            let grip_after =
                centre_of(&mut app, "floater-resize").ok_or("the grip went missing")?;
            let grip_wanted = Vec2::new(grip_before.x + TRAVEL.x, grip_before.y + TRAVEL.y);
            assert!(
                grip_after.distance(grip_wanted) < 2.0,
                "the chrome travelled with the window: {grip_before:?} -> {grip_after:?}"
            );
            Ok(())
        }

        /// Dragging the grip resizes the content area, and the window's own box
        /// grows with it — the grip is on the corner the drag pushes.
        #[test]
        fn a_grip_drag_resizes_the_content_area() -> Result<(), TestError> {
            const TRAVEL: Vec2 = Vec2::new(50.0, 30.0);

            let mut app = floater_app();
            let root = floater(&mut app).ok_or("no floater")?;
            let width_before = app
                .world()
                .get::<ComputedNode>(root)
                .map(|node| node.size().x)
                .ok_or("the floater never laid out")?;

            let grip = centre_of(&mut app, "floater-resize").ok_or("no grip")?;
            let to = Vec2::new(grip.x + TRAVEL.x, grip.y + TRAVEL.y);
            interact::drag(&mut app, grip, to, 4, MouseButton::Left);
            settle(&mut app);

            let size = geometry(&mut app)
                .and_then(|(_position, size)| size)
                .ok_or("the floater lost its size")?;
            let wanted = Vec2::new(START_SIZE.x + TRAVEL.x, START_SIZE.y + TRAVEL.y);
            assert!(
                size.distance(wanted) < 1.5,
                "the content area follows the grip: {size:?} vs {wanted:?}"
            );
            let width_after = app
                .world()
                .get::<ComputedNode>(root)
                .map(|node| node.size().x)
                .ok_or("the floater lost its box")?;
            assert!(
                width_after > width_before,
                "and the window grew with it: {width_before} -> {width_after}"
            );
            Ok(())
        }

        /// The close button closes the window it is drawn on.
        #[test]
        fn the_close_button_closes_the_window() -> Result<(), TestError> {
            let mut app = floater_app();
            let root = floater(&mut app).ok_or("no floater")?;
            assert_eq!(
                app.world().get::<UiPanelShown>(root).map(|shown| shown.0),
                Some(true),
                "the fixture opens shown"
            );

            interact::click_node(&mut app, "floater-button:close")?;
            settle(&mut app);

            assert_eq!(
                app.world().get::<UiPanelShown>(root).map(|shown| shown.0),
                Some(false),
                "the × closed it"
            );
            Ok(())
        }

        // -------------------------------------------------------------------
        // Two windows, and one docked: the parts of the manager a single free
        // floater cannot show.
        // -------------------------------------------------------------------

        /// Where the two-window fixture opens its pair, far enough apart that
        /// neither window's chrome sits under the other's — the pointer has to
        /// be able to reach *both* title bars for the z-order to mean anything.
        const PAIR_POSITIONS: [Vec2; 2] = [Vec2::new(60.0, 60.0), Vec2::new(700.0, 60.0)];

        /// The pair's content size, in logical pixels: small enough that the two
        /// windows cannot overlap at [`PAIR_POSITIONS`].
        const PAIR_SIZE: Vec2 = Vec2::new(240.0, 140.0);

        /// Two live windows, side by side, under the real pointer stack.
        fn two_floater_app() -> App {
            let mut app = InteractionTest::new().build();
            app.add_plugins(FloaterPlugin);
            app.add_systems(
                Startup,
                (|mut commands: Commands, root: Res<UiRoot>| {
                    for (id, position) in ["lower", "upper"].into_iter().zip(PAIR_POSITIONS) {
                        let handle = spawn_floater(
                            &mut commands,
                            root.0,
                            FloaterSpec {
                                id,
                                title: id.to_owned(),
                                position,
                                default_size: Some(PAIR_SIZE),
                                min_size: None,
                                dock_host: None,
                                caps: FloaterCaps {
                                    resizable: false,
                                    minimizable: false,
                                    closable: false,
                                    dockable: true,
                                },
                            },
                        );
                        commands
                            .entity(handle.root)
                            .insert(super::UiPanelShown(true));
                    }
                })
                .after(UiScaffoldSystems::SpawnRoot),
            );
            settle(&mut app);
            app
        }

        /// One of the pair's roots.
        fn window(app: &mut App, id: &str) -> Option<Entity> {
            find_by_name(app, &format!("floater:{id}"))
        }

        /// That window's title bar — through [`FloaterParts`], because both
        /// windows carry a node named `floater-title-bar` and a name lookup
        /// would always return the same one.
        fn title_bar_of(app: &App, root: Entity) -> Option<Entity> {
            app.world()
                .get::<super::FloaterParts>(root)
                .map(|parts| parts.title_bar)
        }

        /// The window's paint order.
        fn z_of(app: &App, root: Entity) -> Option<i32> {
            app.world().get::<GlobalZIndex>(root).map(|index| index.0)
        }

        /// **A press brings its window to the front**, and the front-most one is
        /// the one whose title bar is lit.
        ///
        /// The ordering half of `FloaterZTop`, which needs two windows to be
        /// visible at all: the counter's own test proves the values increase,
        /// and this proves the increase lands on the window that was pressed —
        /// through a pointer that had to find each title bar where it is drawn.
        #[test]
        fn pressing_a_window_raises_it_above_the_other() -> Result<(), TestError> {
            let mut app = two_floater_app();
            let lower = window(&mut app, "lower").ok_or("no lower window")?;
            let upper = window(&mut app, "upper").ok_or("no upper window")?;
            let lower_bar = title_bar_of(&app, lower).ok_or("the lower window has no title bar")?;
            let upper_bar = title_bar_of(&app, upper).ok_or("the upper window has no title bar")?;

            let at = interact::centre_of_entity(&app, upper_bar).ok_or("it never laid out")?;
            interact::click(&mut app, at, MouseButton::Left);
            settle(&mut app);
            assert!(
                z_of(&app, upper) > z_of(&app, lower),
                "the pressed window is not on top: {:?} vs {:?}",
                z_of(&app, upper),
                z_of(&app, lower)
            );

            // The other one, pressed, takes the front — a raise hands out a new
            // value rather than swapping two fixed planes.
            let at = interact::centre_of_entity(&app, lower_bar).ok_or("it never laid out")?;
            interact::click(&mut app, at, MouseButton::Left);
            settle(&mut app);
            assert!(
                z_of(&app, lower) > z_of(&app, upper),
                "the second press did not raise its window: {:?} vs {:?}",
                z_of(&app, lower),
                z_of(&app, upper)
            );

            // And the highlight follows the front, on both windows at once:
            // the active one carries the class the skin washes it with, the
            // other does not. The colour itself is the cascade's
            // (`.sk-floater-title-bar.sk-frontmost`) and this world has no
            // stylesheet, so the class is both what is observable here and
            // exactly what the rule selects on.
            let lit = |app: &App, bar: Entity| {
                app.world()
                    .get::<ClassList>(bar)
                    .is_some_and(|classes| classes.contains(FRONTMOST_CLASS))
            };
            assert!(lit(&app, lower_bar), "the active window is not highlighted");
            assert!(
                !lit(&app, upper_bar),
                "the window behind is still wearing the active highlight"
            );
            Ok(())
        }

        /// **A window without a close button ends only by its feature's word.**
        #[test]
        fn an_unclosable_window_closes_only_for_its_feature() -> Result<(), TestError> {
            let mut app = two_floater_app();
            let root = window(&mut app, "lower").ok_or("no window")?;
            for (op, shown) in [(FloaterOp::Close, true), (FloaterOp::CloseNow, false)] {
                app.world_mut()
                    .resource_mut::<Messages<FloaterCommand>>()
                    .write(FloaterCommand { floater: root, op });
                settle(&mut app);
                assert_eq!(
                    app.world()
                        .get::<super::UiPanelShown>(root)
                        .map(|panel| panel.0),
                    Some(shown),
                    "{op:?}"
                );
            }
            Ok(())
        }

        /// **A docked window tears off only once the drag means it.**
        ///
        /// The reference's undock slop, and the one path in the manager that a
        /// hand-written `PointerDrag` cannot honestly exercise: it is a
        /// function of how far the pointer has travelled *since the press*, so
        /// a single synthetic event with a made-up `distance` would be pinning
        /// the number rather than the gesture.
        #[test]
        fn a_docked_window_tears_off_past_the_slop() -> Result<(), TestError> {
            /// A nudge well inside the slop.
            const NUDGE: f32 = 4.0;
            /// A drag well past it.
            const PULL: f32 = 60.0;

            let mut app = two_floater_app();
            let root = window(&mut app, "lower").ok_or("no window")?;
            let host = app
                .world()
                .resource::<DefaultDockHost>()
                .0
                .ok_or("the plugin spawned no dock host")?;
            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: root,
                    op: FloaterOp::ToggleDock,
                });
            settle(&mut app);
            assert_eq!(
                app.world().get::<ChildOf>(root).map(ChildOf::parent),
                Some(host),
                "the window did not dock"
            );

            let bar = title_bar_of(&app, root).ok_or("the docked window has no title bar")?;
            let at = interact::centre_of_entity(&app, bar).ok_or("it never laid out")?;
            interact::drag(
                &mut app,
                at,
                Vec2::new(at.x + NUDGE, at.y + NUDGE),
                2,
                MouseButton::Left,
            );
            settle(&mut app);
            assert_eq!(
                app.world().get::<ChildOf>(root).map(ChildOf::parent),
                Some(host),
                "a {NUDGE} px nudge tore the window off its host"
            );

            let at = interact::centre_of_entity(&app, bar).ok_or("the title bar went missing")?;
            interact::drag(
                &mut app,
                at,
                Vec2::new(at.x + PULL, at.y + PULL),
                4,
                MouseButton::Left,
            );
            settle(&mut app);
            let root_entity = app.world().resource::<UiRoot>().0;
            assert_eq!(
                app.world().get::<ChildOf>(root).map(ChildOf::parent),
                Some(root_entity),
                "a {PULL} px pull left the window docked"
            );
            Ok(())
        }
    }
}
