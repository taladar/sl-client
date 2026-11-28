//! The headless half of the UI test harness (`viewer-ui-test-harness`): enough
//! of `bevy_ui` to run **real layout, with real fonts, in `cargo test`** — no
//! window, no renderer, no GPU, no login, no world.
//!
//! Its own crate because the widget crates and the binary both test against it,
//! and a harness living in any one of them could not be reached from the
//! others. It depends only on the UI vocabulary, never on the widgets it is
//! used to test: a widget whose placement taffy cannot express supplies its own
//! layout system through [`LayoutTest::with_widget_layout`].
//!
//! # Why
//!
//! The bugs this UI cluster will actually ship are the ones that only appear in
//! a particular font, script, translation or UI scale. That space is
//! combinatorial, and a human logging into a grid and pressing a key cannot walk
//! it. `viewer-text-node-padding-measure` is the proof: a text node laid out
//! one line shorter than the text it drew, diagnosed through a login to OpenSim,
//! a temporary debug key, and six rounds of a human reporting numbers back. It
//! is a pure function of a font, a string and an available width — and once it
//! was one, it turned out to be two bugs wearing one description, both fixed in
//! the Bevy fork and both now held down by this crate's own `measure_tests` in a
//! fifth of a second.
//!
//! So the **matrix lives here**, not in the gallery (`gallery`). The
//! gallery is for what only an eye can judge — *does this look right*. Whether a
//! layout is *correct* is machine-checkable, and a machine should check it,
//! across every cell.
//!
//! # What was reachable, and the task's stale premise
//!
//! `bevy_ui`'s own layout tests (`bevy_ui-0.19.0/src/layout/mod.rs`,
//! `setup_ui_test_app`) drive layout headlessly, and the roadmap task recorded
//! that they do it through `pub(crate)` internals unreachable from a downstream
//! crate — so that the first job might be **upstreaming a public headless-layout
//! harness to Bevy**.
//!
//! That is not so in 0.19. Every piece is `pub`:
//! [`propagate_ui_target_cameras`], [`ui_layout_system`], [`UiSurface`],
//! [`ComputedCameraValues`] / [`RenderTargetInfo`], and the `bevy_transform`
//! systems. Nothing had to be *reached for* — this module is ordinary downstream
//! code. (Bevy's own harness omits `measure_text_system`, because none of its
//! fixtures carry text. Ours cannot omit it: text *measurement* is the thing
//! most worth testing, and the padding bug lived precisely there. Fixing that
//! bug did take the fork, but only to change what the measure computes — not to
//! reach it.)
//!
//! # What it is not
//!
//! Layout only. Nothing here rasterises a glyph, so this cannot answer "did the
//! right pixels light up" — no `text_system`, no font atlas, no images. It
//! answers "is every box the right size and in the right place", which is where
//! the bugs have actually been.
//!
//! [`viewer-text-node-padding-measure`]: ../../../roadmap/done/viewer-text-node-padding-measure.md

pub mod baseline;
pub mod interact;

use std::sync::LazyLock;

use bevy::app::{HierarchyPropagatePlugin, PropagateSet};
use bevy::camera::{ComputedCameraValues, RenderTargetInfo, Viewport};
use bevy::ecs::observer::ObservedBy;
use bevy::ecs::system::SystemState;
use bevy::input_focus::tab_navigation::{NavAction, TabIndex, TabNavigation};
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx, ScaleCx, TextPipeline};
use bevy::transform::systems::{
    mark_dirty_trees, propagate_parent_transforms, sync_simple_transforms,
};
use bevy::ui::UiSystems;
use bevy::ui::ui_layout_system;
use bevy::ui::ui_surface::UiSurface;
use bevy::ui::update::{propagate_ui_target_cameras, update_clipping_system};
use bevy::ui::widget::measure_text_system;
use bevy::ui_widgets::popover::Popover;
use bevy::ui_widgets::{Activate, Button};
use bevy_flair::style::components::ClassList;

use sl_viewer_ui_core::ui::{
    UiDirection, UiRoot, UiScaffoldSystems, apply_panel_visibility, apply_ui_direction,
    invalidate_logical_boxes, park_new_tab_stops_in_hidden_subtrees, resolve_logical_boxes,
    spawn_ui_root,
};
use sl_viewer_ui_core::ui_element::{
    AlignEdge, AlignmentGroup, ContentMayOverflow, ElementCx, RadialCentre, RadialPlacement,
    TextMayClip, UiAction, UiElement,
};
use sl_viewer_ui_core::ui_ellipsis::apply_reveal_ellipsis;
use sl_viewer_ui_core::ui_font::register_ui_fonts;

/// A boxed error, so a test can use `?` rather than the workspace-denied
/// `unwrap` / `expect`.
pub type TestError = Box<dyn core::error::Error>;

/// Compute [`InheritedVisibility`] down every hierarchy, as `VisibilityPlugin`
/// does for a real app. Public for fixtures that do not use [`LayoutTest`].
pub fn propagate_inherited_visibility(
    roots: Query<Entity, Without<ChildOf>>,
    children: Query<&Children>,
    mut nodes: Query<(&Visibility, &mut InheritedVisibility)>,
) {
    let mut pending: Vec<(Entity, bool)> = roots.iter().map(|root| (root, true)).collect();
    while let Some((entity, parent_visible)) = pending.pop() {
        let visible =
            nodes
                .get_mut(entity)
                .map_or(parent_visible, |(visibility, mut inherited)| {
                    let visible = match visibility {
                        Visibility::Visible => true,
                        Visibility::Hidden => false,
                        Visibility::Inherited => parent_visible,
                    };
                    inherited.set_if_neq(if visible {
                        InheritedVisibility::VISIBLE
                    } else {
                        InheritedVisibility::HIDDEN
                    });
                    visible
                });
        if let Ok(kids) = children.get(entity) {
            pending.extend(kids.iter().map(|kid| (kid, visible)));
        }
    }
}

/// A node's border box, in physical pixels, from its computed size and where the
/// layout put it.
///
/// Public because it is the harness's one answer to *where did this end up*, and
/// a widget's own test asking that question (which side of its anchor a drop-down
/// opened on) should not reinvent the centre-plus-half-size arithmetic — see
/// [`box_of`], which is this plus the lookup.
///
/// Built per-component in plain `f32` rather than with the `glam` operators, per
/// the convention the viewer follows (`ik`, `camera`):
/// the workspace's `arithmetic_side_effects` lint fires on `glam`'s overloaded
/// operators but not on plain floating-point arithmetic.
#[must_use]
pub fn border_box(computed: &ComputedNode, transform: &UiGlobalTransform) -> Rect {
    let centre = transform.translation;
    let (half_x, half_y) = (computed.size.x / 2.0, computed.size.y / 2.0);
    Rect {
        min: Vec2::new(centre.x - half_x, centre.y - half_y),
        max: Vec2::new(centre.x + half_x, centre.y + half_y),
    }
}

/// How much a node may exceed its box before it counts as a violation, in
/// **logical** pixels.
///
/// This is **not** a rounding allowance, and it is worth being exact about why,
/// because "it's just rounding" is the comfortable answer and it has been wrong
/// twice now for two different reasons.
///
/// Rounding is real but sub-pixel, twice over: `bevy_ui` rounds a node's `size`
/// to whole physical pixels (hence `unrounded_size` beside it) while
/// `content_size` comes back from `taffy` unrounded, and the text measure `ceil`s
/// its own result. **2** logical px is the worst those can do together at scale
/// factor 1, and less above it.
///
/// It was 6 to absorb the upstream measure error of
/// `viewer-text-node-padding-measure` — a hanging space counted as content, worth
/// about a quarter em on every wrapping label. That is fixed, and
/// `measure_tests::a_wrapped_text_node_is_never_wider_than_its_box` holds it
/// fixed with **no** allowance at all, across a sweep of widths.
///
/// Bringing it down from 6 to 2 made the element and floater sweeps report a set
/// of small **real** overflows the old allowance had been covering — rows shorter
/// than one line of their own text at 22 px, and nodes placed a few pixels
/// outside their parent at fractional `UiScale`. Those were fixed rather than
/// tolerated (`viewer-ui-rows-shorter-than-their-text`), which is what the
/// tightening was for.
///
/// It is a ceiling on how fine a finding can be, not a licence. The failure this
/// harness exists to catch overshoots by a whole **line** — 18 px at the demo
/// panel's font size — and anything structural is line-scale or larger.
const OVERFLOW_EPSILON: f32 = 2.0;

/// How far a box may move or resize between two settles of the same tree before
/// it counts as unstable, in **logical** pixels.
///
/// Sub-pixel, because there is nothing here for a tolerance to absorb: the same
/// tree laid out twice takes the same path through taffy and parley, so it either
/// reproduces its boxes exactly or something wrote between the two passes. The
/// allowance is for float arithmetic, not for disagreement.
const STABILITY_EPSILON: f32 = 0.5;

/// A headless `bevy_ui` layout app, configured and then [`build`](Self::build).
///
/// The defaults are the interesting-but-boring case: a roomy viewport at scale
/// factor 1, `UiScale` 1, left-to-right. Each `with_*` method moves one axis of
/// the matrix.
#[derive(Debug, Clone, Copy)]
pub struct LayoutTest {
    /// The window's size in **logical** pixels — the room the UI actually has.
    ///
    /// Logical rather than physical, and it matters: a user on a 2x display has
    /// the same size window and more pixels in it, not half the room. Holding the
    /// *physical* size constant across the scale-factor axis would shrink the
    /// logical window to a quarter at scale 2 and overflow every element for a
    /// reason that has nothing to do with the element — a whole column of the
    /// matrix failing to say anything.
    logical_viewport: UVec2,
    /// The window scale factor — the display's own DPI scaling, as `bevy_winit`
    /// would report it. The padding bug was first measured at 1.5.
    scale_factor: f32,
    /// The `UiScale` resource: the user's UI size preference, which multiplies
    /// on top of [`Self::scale_factor`] and is a *separate* way for the same
    /// class of bug to surface.
    ui_scale: f32,
    /// The inline direction the tree lays out in.
    direction: UiDirection,
    /// Extra layout systems to register, for widgets whose placement taffy
    /// cannot express. See the note in [`Self::app`].
    widget_layout: &'static [fn(&mut App)],
}

impl Default for LayoutTest {
    fn default() -> Self {
        Self {
            // Generous, because the checks are about whether an element fits the
            // box it asked for — not about whether it fits a window nobody would
            // use. A cramped default would make every check a window-size check.
            logical_viewport: UVec2::new(1600, 1200),
            scale_factor: 1.0,
            ui_scale: 1.0,
            direction: UiDirection::Ltr,
            widget_layout: &[],
        }
    }
}

/// The font context every test app starts from.
///
/// `FontCx::default()` scans the system's fonts through fontconfig, and a
/// `ui_contract` sweep builds hundreds of apps: the scans were a third or more
/// of its time. Clones of a fontique collection share one scan, so each app
/// takes a clone of this one. Faces registered later, the viewer's own
/// ([`register_ui_fonts`]), stay in that app's clone.
static FONT_CX_PROTOTYPE: LazyLock<FontCx> = LazyLock::new(FontCx::default);

impl LayoutTest {
    /// A test at the default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the window's size in logical pixels.
    #[must_use]
    pub const fn with_viewport(mut self, width: u32, height: u32) -> Self {
        self.logical_viewport = UVec2::new(width, height);
        self
    }

    /// Set the window scale factor (the display's DPI scaling).
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: f32) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    /// Set the `UiScale` (the user's UI size preference).
    #[must_use]
    pub const fn with_ui_scale(mut self, ui_scale: f32) -> Self {
        self.ui_scale = ui_scale;
        self
    }

    /// Register extra layout systems for widgets taffy cannot place — the
    /// harness runs each after `UiSystems::Layout`.
    #[must_use]
    pub const fn with_widget_layout(mut self, widget_layout: &'static [fn(&mut App)]) -> Self {
        self.widget_layout = widget_layout;
        self
    }

    /// Set the inline layout direction.
    #[must_use]
    pub const fn with_direction(mut self, direction: UiDirection) -> Self {
        self.direction = direction;
        self
    }

    /// This configuration's viewport in **physical** pixels — the logical window
    /// scaled by the display's scale factor, and what [`viewport_violations`]
    /// measures a tree against (`ComputedNode` is physical throughout).
    #[must_use]
    pub const fn scale_factor(self) -> f32 {
        self.scale_factor
    }

    /// The physical viewport, in pixels.
    #[must_use]
    pub fn viewport(self) -> UVec2 {
        self.logical_viewport
            .as_vec2()
            .mul_add(Vec2::splat(self.scale_factor), Vec2::ZERO)
            .as_uvec2()
    }

    /// This configuration's inline direction — what [`alignment_violations`]
    /// resolves a logical edge against.
    #[must_use]
    pub const fn direction(self) -> UiDirection {
        self.direction
    }

    /// Build the app: the layout pipeline, the viewer's font stack, the
    /// scaffold's own systems, and a [`sl_viewer_ui_core::ui::UiRoot`] to parent fixtures to.
    ///
    /// The app is returned **un-run**, so a test can add its own `Startup`
    /// fixture system (ordered `.after(UiScaffoldSystems::SpawnRoot)`, exactly as
    /// a real panel does) before the first `update`.
    pub fn build(self) -> App {
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            // `measure_text_system` reads `Assets<Font>`, so the collection has
            // to exist even though the viewer's faces are registered into
            // parley's `FontCx` rather than loaded as Bevy assets.
            AssetPlugin::default(),
        ));
        self.install(&mut app, UiHost::Bare);
        app
    }

    /// Add the same UI layer to an app that already exists — a fixture world
    /// standing the viewer's world fold up, which needs the UI on top of it to
    /// drive a menu or a floater ([[viewer-world-test-harness]]).
    ///
    /// Everything [`Self::build`] does bar creating the app and adding the task
    /// pool and asset plugins, which any host has already. `host` says what the
    /// host brings of its own, because the two pieces that would otherwise be
    /// installed twice — transform propagation and the UI's target camera — are
    /// not detectable at build time: a world app's cameras are spawned by its
    /// own `Startup` systems, long after this runs.
    pub fn install(self, app: &mut App, host: UiHost) {
        app.init_asset::<Font>();

        // The two hierarchy propagations `UiPlugin` would install: which camera a
        // node targets, and that target's size / scale factor. Layout reads the
        // latter for every percentage and every `Val::Px` -> physical conversion,
        // so without them nothing resolves.
        app.add_plugins((
            HierarchyPropagatePlugin::<ComputedUiTargetCamera>::new(PostUpdate),
            HierarchyPropagatePlugin::<ComputedUiRenderTargetInfo>::new(PostUpdate),
        ));

        app.insert_resource(UiScale(self.ui_scale))
            .insert_resource(self.direction)
            .init_resource::<UiSurface>()
            .init_resource::<TextPipeline>()
            .init_resource::<ScaleCx>()
            .init_resource::<LayoutCx>()
            .init_resource::<RemSize>()
            // `apply_panel_visibility` takes focus off a panel it closes.
            .init_resource::<InputFocus>()
            .init_resource::<StaticTransformOptimizations>();
        if !app.world().contains_resource::<FontCx>() {
            app.insert_resource(FONT_CX_PROTOTYPE.clone());
        }

        app.add_systems(
            Startup,
            (
                register_ui_fonts,
                spawn_ui_root.in_set(UiScaffoldSystems::SpawnRoot),
            ),
        );

        // Mirror `UiPlugin`'s own set structure rather than hand-chaining the
        // systems. It is not ceremony: the scaffold's `resolve_logical_boxes` /
        // `apply_ui_direction` order themselves `.before(UiSystems::Layout)`, and
        // if `ui_layout_system` were not *in* that set those orderings would
        // silently evaporate — the harness would run the scaffold's writes and
        // the layout in an arbitrary order and produce results the viewer never
        // would.
        app.configure_sets(
            PostUpdate,
            (
                UiSystems::Prepare,
                UiSystems::Propagate,
                UiSystems::Content,
                UiSystems::Layout,
                UiSystems::PostLayout,
            )
                .chain(),
        );
        app.configure_sets(
            PostUpdate,
            (
                PropagateSet::<ComputedUiTargetCamera>::default(),
                PropagateSet::<ComputedUiRenderTargetInfo>::default(),
            )
                .in_set(UiSystems::Propagate),
        );
        app.add_systems(
            PostUpdate,
            (
                propagate_ui_target_cameras.in_set(UiSystems::Prepare),
                measure_text_system.in_set(UiSystems::Content),
                ui_layout_system.in_set(UiSystems::Layout),
                // Computes each node's `CalculatedClip`, without which
                // `clipping_violations` has nothing to read.
                update_clipping_system.in_set(UiSystems::PostLayout),
            ),
        );
        // Transform propagation. `TransformPlugin`'s own copies run in
        // `PostUpdate` too, so a host that has it must not get a second set:
        // they would race the first over the very components they write.
        if host == UiHost::Bare {
            app.add_systems(
                PostUpdate,
                (
                    mark_dirty_trees,
                    sync_simple_transforms,
                    propagate_parent_transforms,
                )
                    .chain()
                    .in_set(UiSystems::PostLayout)
                    .before(update_clipping_system),
            );
            // Tab navigation skips what is not inherited-visible, and a bare
            // harness has no `VisibilityPlugin` to compute it.
            app.add_systems(
                PostUpdate,
                propagate_inherited_visibility
                    .after(apply_panel_visibility)
                    .before(UiSystems::Layout),
            );
        }

        // The scaffold's own half, in the order `ViewerUiPlugin` gives it.
        app.add_systems(
            PostUpdate,
            (
                apply_panel_visibility,
                park_new_tab_stops_in_hidden_subtrees,
                invalidate_logical_boxes,
                resolve_logical_boxes,
                apply_ui_direction,
            )
                .chain()
                .before(UiSystems::Layout),
        );
        // The scaffold's after-layout half, likewise: a clipped value's `…`
        // marker is revealed from the box layout just gave it, so a fixture that
        // clips is laid out here exactly as it is live.
        app.add_systems(PostUpdate, apply_reveal_ellipsis.after(UiSystems::Layout));

        // **Widget layout systems**: a registered element whose placement is not
        // pure taffy needs its own system run, or the harness lays it out
        // differently from the viewer and every check reasons about a widget that
        // does not exist. The pie menu is the example — its labels are placed by
        // polar coordinate, which no flexbox can express.
        //
        // The caller supplies them ([`Self::with_widget_layout`]) rather than
        // this harness naming them: it sits below the widgets, so it cannot see
        // them, and a widget that needs one knows it does. They run after layout,
        // because such a system reads each label's *measured* size and writes
        // next frame's placement exactly as it does live; hence [`settle`] taking
        // two frames matters here too.
        for register in self.widget_layout {
            register(app);
        }

        // The camera and its dummy render target: no window and no renderer, so
        // the target info a real `Camera` would compute is supplied directly.
        //
        // A host brings its own, and a second one here would be worse than
        // redundant: `DefaultUiCamera` picks the highest-order camera on the
        // primary window, so which one the UI landed on would depend on entity
        // order. The viewer answers this by marking one `IsDefaultUiCamera`
        // (the HUD camera, the topmost), and a hosted UI targets that one.
        if host == UiHost::Bare {
            app.world_mut().spawn((
                Camera2d,
                Camera {
                    computed: ComputedCameraValues {
                        target_info: Some(RenderTargetInfo {
                            physical_size: self.viewport(),
                            scale_factor: self.scale_factor,
                        }),
                        ..default()
                    },
                    viewport: Some(Viewport {
                        physical_size: self.viewport(),
                        ..default()
                    }),
                    ..default()
                },
            ));
        }
    }
}

/// What the app a [`LayoutTest`] is [installed](LayoutTest::install) into
/// already provides.
///
/// Only two pieces are in question, and both are ones the harness cannot
/// detect at build time because a host spawns them from its own `Startup`
/// systems: transform propagation and the camera the UI targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiHost {
    /// Nothing — the harness owns the app, as under [`LayoutTest::build`]. It
    /// installs transform propagation and a dummy UI camera of its own.
    Bare,
    /// A world app: `TransformPlugin` already propagates, and the viewer's own
    /// cameras — the world one, and the `IsDefaultUiCamera` HUD one above it —
    /// are what the UI targets, exactly as in the running viewer.
    Hosted,
}

/// Run the app until layout has settled.
///
/// Two updates, not one, and the reason is load-bearing for every text fixture:
/// `measure_text_system` installs a node's measure function on the frame its
/// `Text` first appears, and `ui_layout_system` consumes it on the *next* one. A
/// single update therefore lays every text node out at zero size and quietly
/// passes every invariant below — the failure mode where the harness reports
/// success because it measured nothing at all.
pub fn settle(app: &mut App) {
    app.update();
    app.update();
}

/// [`settle`], and then keep running while any box still moves — up to
/// `max_frames` more frames.
///
/// For a tree whose after-layout passes **chain**: each reads the boxes layout
/// just produced and writes what the next layout reads, so a chain of three
/// needs a frame each. The one that exposed it: a list's scrollbar appears,
/// which narrows its rows, which tips a cell's value into overflow, which
/// reveals the cell's `…` — converged on the fourth frame from spawn, which
/// [`stability_violations`] reported as a layout with no resting state.
///
/// Converging is what a panel does at open, invisibly; never converging is the
/// bug [`stability_violations`] exists for, and this cannot hide one: a tree
/// that is still moving after `max_frames` is handed back moving, and the check
/// sees it move.
pub fn settle_until_still(app: &mut App, max_frames: usize) {
    settle(app);
    let mut previous = laid_out_boxes(app);
    for _frame in 0..max_frames {
        app.update();
        let current = laid_out_boxes(app);
        if current == previous {
            return;
        }
        previous = current;
    }
}

/// How a node is named in a violation message: its [`Name`], if a fixture gave
/// it one, else its entity id.
fn describe(name: Option<&Name>, entity: Entity) -> String {
    name.map_or_else(|| format!("{entity}"), |name| format!("`{name}`"))
}

/// [`describe`], and for a node with no [`Name`] of its own, the nearest named
/// ancestor as well.
///
/// A bare entity id says nothing about *where* a failure is: most of a real
/// window's nodes are anonymous (a table cell's clip, a row's label), and
/// `113v0: content width … exceeds …` sends the reader to a debugger rather
/// than to a file. The same line naming the row it sits in sends them to the
/// widget.
fn describe_in(world: &World, name: Option<&Name>, entity: Entity) -> String {
    if name.is_some() {
        return describe(name, entity);
    }
    let named = core::iter::successors(
        world.get::<ChildOf>(entity).map(ChildOf::parent),
        |current| world.get::<ChildOf>(*current).map(ChildOf::parent),
    )
    .find_map(|ancestor| world.get::<Name>(ancestor));
    named.map_or_else(
        || format!("{entity}"),
        |ancestor| format!("{entity} in `{ancestor}`"),
    )
}

/// The [`Popover`] nodes that are actually **up** — laid out with a box, rather
/// than merely resident in the tree.
///
/// The distinction exists because the two ways a viewer widget owns a drop-down
/// disagree about it. A menu or a combo spawns its popover on open and despawns
/// it on close, so carrying the component and being open are the same thing; the
/// chat volume select builds its panel once and toggles `Display::None`, so its
/// popover is in the tree whether or not it is showing.
///
/// A closed popover floats over nothing and must exempt nothing — otherwise one
/// resident-but-hidden panel would silently retire the overflow check for its
/// whole ancestor chain, for every cell of the sweep, forever. A `Display::None`
/// node lays out at zero size, which is exactly the question being asked, and is
/// the same test [`viewport_violations`] uses to skip a closed panel.
fn open_popovers(app: &mut App) -> HashSet<Entity> {
    let mut popovers = app
        .world_mut()
        .query_filtered::<(Entity, &ComputedNode), With<Popover>>();
    popovers
        .iter(app.world())
        .filter(|(_entity, computed)| !computed.size.cmple(Vec2::ZERO).any())
        .map(|(entity, _computed)| entity)
        .collect()
}

/// Every node with an open [`Popover`] somewhere beneath it, plus the popovers
/// themselves.
///
/// A popover is a **floating layer**: `bevy_ui_widgets`' positioner writes its
/// `UiGlobalTransform` directly, forces `PositionType::Absolute` and places it
/// *outside* the anchor it is a child of — `PopoverSide::Bottom` starts it
/// exactly where the anchor's box ends. Escaping the parent is the widget's
/// definition, not its failure, and the widgets already declare it by carrying
/// this component; nothing new has to be remembered on the next popover.
///
/// The set is the whole ancestor chain rather than the popover alone because the
/// escape propagates: taffy adds the popover's box to `content_size` at every
/// level, so an open menu makes its host, the menu bar and the panel around them
/// all report content bigger than their boxes.
///
/// Only the **open** ones count — see [`open_popovers`].
fn popover_ancestors(app: &mut App) -> HashSet<Entity> {
    let roots: Vec<Entity> = open_popovers(app).into_iter().collect();
    let world = app.world_mut();
    let mut parents = world.query::<&ChildOf>();
    let mut hosting = HashSet::new();
    for popover in roots {
        let mut node = popover;
        // `insert` returning false means this chain has already been walked, so
        // a menu with three open submenus costs one walk, not three.
        while hosting.insert(node) {
            let Ok(parent) = parents.get(world, node) else {
                break;
            };
            node = parent.parent();
        }
    }
    hosting
}

/// **The invariant.** Every node's content must fit inside the box the node was
/// given for it.
///
/// Content spilling out of its own content box is never intentional in this UI,
/// and it is exactly what a wrongly measured text node looks like: the measure
/// resolves too much available width, fits one more word per line, arrives at one
/// fewer line, and the node is laid out shorter than the text it draws — whose
/// last line then hangs out of the bottom of whatever contains it.
///
/// Checked against **`size`** — the border box — and not, as looks tempting,
/// against the narrower content box. `content_size` is measured in border-box
/// space and **already includes the node's own padding**: a 400 px container
/// with 32 px of padding around a 364 px child reports `content_size` 400, not
/// 368. Comparing that against the 364 px content box would report a 36 px
/// overflow on a node that is laid out perfectly, and the check would fire on
/// every padded container in the viewer — which is exactly what it did before
/// this was measured rather than assumed.
///
/// The narrower comparison loses nothing: the failure this exists to catch shows
/// up on the block axis, where a text node reports a content **taller** than its
/// own border box, and no amount of padding can explain that away.
///
/// An axis set to [`OverflowAxis::Scroll`] is skipped: content larger than the
/// box is that widget's entire purpose (`viewer-ui-virtualized-list`), and it is
/// the one case where the overflow is a decision rather than a bug.
///
/// **An ancestor of an open [`Popover`] is skipped too**, and the reason is the
/// whole of `popover_ancestors`: taffy folds an absolutely-positioned
/// popover's box into every ancestor's `content_size`, so the moment a drop-down
/// opens, each box between it and the root reports content it does not have to
/// hold. That is not the check failing to see a bug — it is the check being
/// asked a question that stops having an answer while a floating layer is up.
///
/// **A node that declares [`ContentMayOverflow`] is skipped**, for the same
/// reason and with the same evidence as the popover case: its children are
/// absolutely positioned by something other than taffy — a rich-text field's
/// inline objects are placed by the text engine — so taffy's `content_size` for
/// it is an answer to a question nobody asked. Unlike the popover skip, which
/// the harness works out for itself, this one is a declaration the widget makes
/// and carries a reason.
///
/// Returns one message per breach, so a caller can assert the whole tree at once
/// and see everything wrong with it rather than the first thing.
pub fn overflow_violations(app: &mut App) -> Vec<String> {
    let hosting = popover_ancestors(app);
    let mut query = app.world_mut().query::<(
        Entity,
        &ComputedNode,
        &Node,
        Option<&Name>,
        Option<&ContentMayOverflow>,
    )>();
    let mut violations = Vec::new();
    for (entity, computed, node, name, declared) in query.iter(app.world()) {
        if hosting.contains(&entity) || declared.is_some() {
            continue;
        }
        let available = computed.size;
        let content = computed.content_size;
        for (axis, content, available, overflow) in [
            ("width", content.x, available.x, node.overflow.x),
            ("height", content.y, available.y, node.overflow.y),
        ] {
            if overflow == OverflowAxis::Scroll {
                continue;
            }
            // Compared in logical pixels — see `OVERFLOW_EPSILON`.
            let overshoot = (content - available) * computed.inverse_scale_factor;
            if overshoot > OVERFLOW_EPSILON {
                violations.push(format!(
                    "{}: content {axis} {content} exceeds its own box {available} by \
                     {overshoot} logical px",
                    describe_in(app.world(), name, entity),
                ));
            }
        }
    }
    violations
}

/// Every node must lie within the viewport.
///
/// A panel laid out off the edge of the screen is unreachable, and it is the
/// other way a translation that runs long fails: not by overflowing its own box
/// but by pushing the box it is in past the window. Zero-sized nodes are skipped
/// — a closed panel (`Display::None`) is legitimately nowhere.
///
/// What is measured is the part of the node that **reaches the screen**: its
/// box cut by its [`CalculatedClip`], when an ancestor clips or scrolls. The
/// fourteenth page of a license text lies far below the window, and is meant
/// to — it is inside a scroll area, which is itself held to the viewport here,
/// and which is the thing a person scrolls to reach it. A node clipped away
/// entirely is skipped for the same reason [`clipping_violations`] skips it:
/// hidden is a state, not a place.
pub fn viewport_violations(app: &mut App, viewport: UVec2) -> Vec<String> {
    let mut query = app.world_mut().query::<(
        Entity,
        &ComputedNode,
        &UiGlobalTransform,
        Option<&CalculatedClip>,
        Option<&Name>,
    )>();
    let mut violations = Vec::new();
    let bounds = viewport.as_vec2();
    for (entity, computed, transform, clip, name) in query.iter(app.world()) {
        if computed.size.cmple(Vec2::ZERO).any() {
            continue;
        }
        let node_box = border_box(computed, transform);
        let shown = clip.map_or(node_box, |clip| {
            node_box.intersect(sl_viewer_ui_core::clip::visible_rect(clip))
        });
        if shown.is_empty() || shown.size().cmple(Vec2::ZERO).any() {
            continue;
        }
        let (min, max) = (shown.min, shown.max);
        if min.x < -OVERFLOW_EPSILON
            || min.y < -OVERFLOW_EPSILON
            || max.x > bounds.x + OVERFLOW_EPSILON
            || max.y > bounds.y + OVERFLOW_EPSILON
        {
            violations.push(format!(
                "{}: laid out at {min}..{max}, outside the {bounds} viewport",
                describe_in(app.world(), name, entity),
            ));
        }
    }
    violations
}

/// Whether `node` is allowed to have its text sliced by a clip.
///
/// Two ways to earn it, and both are **declarations** rather than guesses:
///
/// - an ancestor with `Overflow::Scroll` — `bevy_ui`'s own structural statement
///   that content is clipped here and reached by scrolling;
/// - an ancestor carrying [`TextMayClip`] — the element saying so in as many
///   words, with a reason, for the cases the tree cannot show: a single-line
///   field scrolling horizontally, a non-wrapping editor, chat.
///
/// Walks the ancestry rather than checking the node itself: the text of an
/// editor is a child of the editor, and a row inside a list inside a scroll area
/// is three levels below the thing that scrolls. Stopping at either end would
/// report a whole widget's worth of correct text as broken.
fn may_be_clipped(world: &World, node: Entity) -> bool {
    core::iter::successors(Some(node), |current| {
        world.get::<ChildOf>(*current).map(ChildOf::parent)
    })
    .any(|ancestor| {
        if world.get::<TextMayClip>(ancestor).is_some() {
            return true;
        }
        world.get::<Node>(ancestor).is_some_and(|ancestor| {
            ancestor.overflow.x == OverflowAxis::Scroll
                || ancestor.overflow.y == OverflowAxis::Scroll
        })
    })
}

/// **Universal.** No node's box may escape its parent's box.
///
/// The direct reading of "no pixel an element renders lands outside its parent":
/// a child laid out past its parent's edge is either drawn over whatever is next
/// to the parent, or clipped away and unreachable. Either way nobody asked for
/// it.
///
/// This overlaps [`overflow_violations`] for ordinary flow children — `taffy`'s
/// `content_size` is the union of their boxes — but only partly, and the part it
/// adds is the part that bites: a child placed by **inset** rather than by flow
/// (a floater, a menu, a tooltip) contributes nothing to `content_size` and can
/// sail straight out of its parent with the content check none the wiser.
///
/// The one legitimate escapee is an **open** [`Popover`], which is *defined* by
/// sitting outside the anchor it is a child of — see `open_popovers` and
/// `popover_ancestors`. It is skipped here, and its ancestors are skipped by
/// [`overflow_violations`], but
/// **not** by [`viewport_violations`]: a drop-down is allowed to leave its
/// parent and never allowed to leave the window, and that division is what keeps
/// the exemption from covering the bug it would otherwise hide.
///
/// A parent that clips or scrolls the axis is skipped: escaping is that widget's
/// purpose there, and [`clipping_violations`] takes over the question of whether
/// the result is *readable*. So is a parent declaring [`ContentMayOverflow`].
pub fn containment_violations(app: &mut App) -> Vec<String> {
    let popovers = open_popovers(app);
    let world = app.world_mut();
    let mut query = world.query::<(
        Entity,
        &ComputedNode,
        &UiGlobalTransform,
        &ChildOf,
        Option<&Name>,
    )>();
    let boxes: Vec<(Entity, Rect, Entity, Option<String>)> = query
        .iter(world)
        .map(|(entity, computed, transform, parent, name)| {
            (
                entity,
                border_box(computed, transform),
                parent.parent(),
                name.map(|name| name.to_string()),
            )
        })
        .collect();
    let mut parent_boxes = world.query::<(
        &ComputedNode,
        &UiGlobalTransform,
        &Node,
        Option<&ContentMayOverflow>,
    )>();

    let mut violations = Vec::new();
    for (entity, child_box, parent, name) in boxes {
        if popovers.contains(&entity) {
            // A floating layer, by its own declaration — see `popover_ancestors`.
            continue;
        }
        let Ok((parent_computed, parent_transform, parent_node, declared)) =
            parent_boxes.get(world, parent)
        else {
            // No parent node: the `UiRoot` itself, which `viewport_violations`
            // measures against the window instead.
            continue;
        };
        if declared.is_some() {
            // The parent has said its content may exceed its box — the same
            // statement as "a child may lie outside me", made once for both
            // checks rather than twice. See `ContentMayOverflow`.
            continue;
        }
        if child_box.size().cmple(Vec2::ZERO).any() {
            continue;
        }
        let parent_box = border_box(parent_computed, parent_transform);
        for (axis, clipped, child_min, child_max, parent_min, parent_max) in [
            (
                "inline",
                parent_node.overflow.x != OverflowAxis::Visible,
                child_box.min.x,
                child_box.max.x,
                parent_box.min.x,
                parent_box.max.x,
            ),
            (
                "block",
                parent_node.overflow.y != OverflowAxis::Visible,
                child_box.min.y,
                child_box.max.y,
                parent_box.min.y,
                parent_box.max.y,
            ),
        ] {
            if clipped {
                continue;
            }
            if child_min < parent_min - OVERFLOW_EPSILON
                || child_max > parent_max + OVERFLOW_EPSILON
            {
                violations.push(format!(
                    "{}: {axis} extent {child_min}..{child_max} escapes its parent's \
                     {parent_min}..{parent_max}",
                    name.unwrap_or_else(|| describe_in(world, None, entity)),
                ));
                break;
            }
        }
    }
    violations
}

/// **Universal, with a declared exception.** No text may be *partially* hidden
/// by a clip.
///
/// A label sliced in half is unreadable, and — unlike a box that is merely the
/// wrong size — it looks deliberate on screen, so it survives review. It is
/// exactly what a translation that runs long does inside a container someone gave
/// a fixed size in English.
///
/// The rule is *partially*, and the precision is the point. Fully clipped is not
/// reported: a row scrolled out of view is entirely legitimate, and a check that
/// called it a bug would be noise nobody keeps. Sliced is the bug; hidden is a
/// state.
///
/// Plenty of correct widgets slice text on purpose, though — a single-line field
/// scrolling past its end, a non-wrapping editor, a scroll area's boundary row —
/// so the strict rule holds only where the element has not declared otherwise.
/// See `may_be_clipped` and [`TextMayClip`]: the exception is opt-in, carries a
/// reason, and is greppable, rather than being a silent special case in here.
pub fn clipping_violations(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut query = world.query_filtered::<(
        Entity,
        &ComputedNode,
        &UiGlobalTransform,
        &CalculatedClip,
        Option<&Name>,
    ), With<Text>>();
    let clipped: Vec<(Entity, Rect, Rect, Option<String>)> = query
        .iter(world)
        .map(|(entity, computed, transform, clip, name)| {
            (
                entity,
                border_box(computed, transform),
                sl_viewer_ui_core::clip::visible_rect(clip),
                name.map(|name| name.to_string()),
            )
        })
        .collect();
    let mut violations = Vec::new();
    for (entity, text_box, clip, name) in clipped {
        if text_box.size().cmple(Vec2::ZERO).any() {
            continue;
        }
        let visible = text_box.intersect(clip);
        let fully_visible = visible
            .size()
            .abs_diff_eq(text_box.size(), OVERFLOW_EPSILON);
        let fully_hidden = visible.is_empty() || visible.size().cmple(Vec2::ZERO).any();
        if fully_visible || fully_hidden {
            continue;
        }
        if may_be_clipped(world, entity) {
            continue;
        }
        violations.push(format!(
            "{}: text {text_box:?} is sliced by the clip rect {clip:?} — it is neither fully \
             visible nor fully hidden, so it renders as a cut-off label",
            name.unwrap_or_else(|| describe_in(world, None, entity)),
        ));
    }
    violations
}

/// One declared alignment group, gathered from the tree: the edge its members
/// must share, and where each of them actually landed.
///
/// A named type rather than the tuple it started as, because the tuple was three
/// levels deep and said nothing about what any of it meant.
#[derive(Debug, Clone)]
struct GatheredGroup {
    /// The group's name, as the element declared it.
    group: &'static str,
    /// The edge its members must agree on.
    edge: AlignEdge,
    /// Each member: how to name it in a failure, and its edge in physical pixels.
    members: Vec<(String, f32)>,
}

/// **Declared.** Every node in an [`AlignmentGroup`] must share the edge it
/// names.
///
/// See [`AlignmentGroup`] for why this tier exists at all: nothing in a tree says
/// whether two boxes *ought* to line up, so the element declares it and this
/// holds it to the declaration in every cell of the matrix — which is where the
/// failure actually is. A column of fields is straight in English because the
/// labels beside it happen to be the same width, and ragged in the first
/// language where they are not.
///
/// The edge is resolved **logically**: `InlineStart` is the left edge under LTR
/// and the right edge under RTL, so a group declared once holds in both
/// directions without the element saying anything about sides.
pub fn alignment_violations(app: &mut App, direction: UiDirection) -> Vec<String> {
    let world = app.world_mut();
    let mut query = world.query::<(
        Entity,
        &ComputedNode,
        &UiGlobalTransform,
        &AlignmentGroup,
        Option<&Name>,
    )>();
    // Grouped by name, keeping insertion order so a failure message reads in the
    // order the element spawned its rows rather than an arbitrary one.
    let mut groups: Vec<GatheredGroup> = Vec::new();
    for (entity, computed, transform, group, name) in query.iter(world) {
        let node_box = border_box(computed, transform);
        let (min, max) = (node_box.min.x, node_box.max.x);
        // The logical edge, resolved against the live direction: the leading
        // inline edge is the left one under LTR and the right one under RTL.
        let edge = match (group.edge, direction.is_rtl()) {
            (AlignEdge::InlineStart, false) | (AlignEdge::InlineEnd, true) => min,
            (AlignEdge::InlineStart, true) | (AlignEdge::InlineEnd, false) => max,
        };
        let label = name.map_or_else(|| format!("{entity}"), |name| name.to_string());
        if let Some(existing) = groups
            .iter_mut()
            .find(|gathered| gathered.group == group.group)
        {
            existing.members.push((label, edge));
        } else {
            groups.push(GatheredGroup {
                group: group.group,
                edge: group.edge,
                members: vec![(label, edge)],
            });
        }
    }

    let mut violations = Vec::new();
    for gathered in groups {
        let GatheredGroup {
            group,
            edge,
            members,
        } = gathered;
        let Some((_, first)) = members.first() else {
            continue;
        };
        let ragged = members
            .iter()
            .any(|(_, position)| (position - first).abs() > OVERFLOW_EPSILON);
        if ragged {
            violations.push(format!(
                "alignment group `{group}` ({edge:?}) is ragged: {members:?} — these were \
                 declared to share an edge and do not",
            ));
        }
    }
    violations
}

/// **Declared.** Every node with a [`RadialPlacement`] must actually lie in the
/// direction it names, from its group's [`RadialCentre`].
///
/// The tier that exists because the box vocabulary runs out. See
/// [`RadialPlacement`] for the argument in full: a radial menu's slices are
/// angular sectors drawn by a shader, so there is no node for a harness to
/// measure, and every box in the widget can be legal while the thing lies about
/// what it will do. The element states the direction it means and this holds it
/// to it — in every script, at every scale, in both directions.
///
/// Measured to each node's **box centre**, because that is what a person aims
/// at, and in the y-up frame the angles are declared in.
pub fn radial_violations(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut centres_query = world.query::<(&RadialCentre, &UiGlobalTransform)>();
    let centres: Vec<(&'static str, Vec2)> = centres_query
        .iter(world)
        .map(|(centre, transform)| (centre.group, transform.translation))
        .collect();
    let mut placed = world.query::<(Entity, &RadialPlacement, &UiGlobalTransform, Option<&Name>)>();
    let mut violations = Vec::new();
    for (entity, placement, transform, name) in placed.iter(world) {
        let Some((_, centre)) = centres.iter().find(|(group, _)| *group == placement.group) else {
            violations.push(format!(
                "{}: declares a radial placement in group `{}`, which has no `RadialCentre` — \
                 the claim cannot be checked, so it is not a claim",
                describe(name, entity),
                placement.group,
            ));
            continue;
        };
        // The y-up frame the angles are declared in: `bevy_ui`'s y grows downward.
        let offset = Vec2::new(
            transform.translation.x - centre.x,
            -(transform.translation.y - centre.y),
        );
        if offset.length() < f32::EPSILON {
            continue;
        }
        let actual = offset.to_angle();
        let strayed = angular_difference(actual, placement.angle);
        if strayed > placement.tolerance {
            violations.push(format!(
                "{}: declared at {:.1}° from the centre of `{}` but laid out at {:.1}°, which \
                 is {:.1}° away — more than the {:.1}° it is allowed. A pointer aimed at this \
                 lands in a different slice than the one it names.",
                describe(name, entity),
                placement.angle.to_degrees(),
                placement.group,
                actual.to_degrees(),
                strayed.to_degrees(),
                placement.tolerance.to_degrees(),
            ));
        }
    }
    violations
}

/// **Declared.** No two nodes placed in a radial group may overlap **each
/// other**.
///
/// The radial counterpart of [`clipping_violations`], and it is a *counterpart*
/// rather than a duplicate — the harm is the same, the cause is not.
///
/// [`clipping_violations`] catches text made unreadable by a **clip**. A pie has
/// no clip: its labels are bounded by `max_width`, which *wraps* text rather than
/// hiding it, so no label ever gets a `CalculatedClip` and that check is silent
/// here. Correctly silent — nothing is hidden.
///
/// A pie's labels are made unreadable a different way: by landing **on top of
/// each other**. Two overlapping boxes are each individually legal — inside their
/// parent, content inside themselves, nothing clipped — so every box check in this
/// file passes while two labels are an unreadable pile. That is the same blind
/// spot [`radial_violations`] covers for direction, on the other axis, and this is
/// exactly what found the day the labels wrapped taller than the row they were in
/// and dropped onto their neighbours.
///
/// It is **label against label only**, deliberately. The labels sit *inside* the
/// ring — that is the whole point of the polar layout, they are drawn over the
/// wedges they name — so a label's box overlapping the ring's box is not a defect,
/// it is the design. The [`RadialCentre`] is the frame the directions are measured
/// from ([`radial_violations`]); it is not a thing the labels must avoid.
pub fn radial_overlap_violations(app: &mut App) -> Vec<String> {
    let world = app.world_mut();
    let mut members = world.query::<(
        Entity,
        &RadialPlacement,
        &ComputedNode,
        &UiGlobalTransform,
        Option<&Name>,
    )>();
    let boxes: Vec<(&'static str, String, Rect)> = members
        .iter(world)
        .map(|(entity, placement, computed, transform, name)| {
            (
                placement.group,
                describe(name, entity),
                border_box(computed, transform),
            )
        })
        .collect();

    let mut violations = Vec::new();
    for (index, (group, name, rect)) in boxes.iter().enumerate() {
        for (other_group, other_name, other_rect) in boxes.iter().skip(index.saturating_add(1)) {
            if group != other_group {
                continue;
            }
            if rect.size().cmple(Vec2::ZERO).any() || other_rect.size().cmple(Vec2::ZERO).any() {
                continue;
            }
            let shared = rect.intersect(*other_rect);
            // A shared edge is not an overlap; a shared *area* is. The epsilon is
            // the same tolerance every other check here uses.
            if shared.size().x > OVERFLOW_EPSILON && shared.size().y > OVERFLOW_EPSILON {
                violations.push(format!(
                    "{name} and {other_name} overlap by {} px in radial group `{group}` — \
                     they are drawn on top of each other, so at least one is unreadable",
                    shared.size(),
                ));
            }
        }
    }
    violations
}

/// **Universal.** A settled layout must stay settled: laying the *same* tree out
/// again has to reproduce the same boxes.
///
/// Every other check here asks whether one settled layout is right. This one asks
/// whether there **is** one — whether the tree has a resting state at all, or
/// merely two it alternates between. A layout that flips frame after frame
/// satisfies every box-shaped invariant on whichever frame it is looked at, and
/// on screen it is a row that will not stop moving.
///
/// The shape to catch is a **feedback loop**: a pass that measures the layout and
/// then writes something the next layout measures differently. The viewer has two
/// such passes by construction — the `…` reveal
/// ([`sl_viewer_ui_core::ui_ellipsis`]) and the widget layout systems
/// ([`LayoutTest::with_widget_layout`]) — and both are *meant* to converge within
/// the two frames [`settle`] runs. This is the check that they did:
/// `viewer-inventory-permission-suffix-layout` was an inventory row where the
/// reveal did not, because more than one part of the row could shrink, so showing
/// the marker took only part of its width out of the clip it was measuring
/// against and the answer changed every frame.
///
/// Compared **frame to frame**, twice, rather than across a pair of updates:
/// a layout that flips every frame is back where it started after two, so
/// sampling a settled tree two updates apart is blind to precisely the
/// oscillation this looks for — which is how the first draft of this check
/// passed a fixture built to flicker.
///
/// The tolerance is a sub-pixel `STABILITY_EPSILON` and not the `OVERFLOW_EPSILON` the
/// box-shaped checks use: those compare a text measurement against a laid-out
/// box, two numbers that disagree in the last pixel by construction, while this
/// compares one layout against another of the same tree, where any difference at
/// all is the loop this exists to find.
///
/// **This check advances the app** — it is the one here that does. It therefore
/// runs last in [`layout_violations`], and a caller that wants to look at the
/// tree afterwards is looking at a tree two frames on (which, if this check
/// passes, is the same tree).
pub fn stability_violations(app: &mut App) -> Vec<String> {
    let mut violations = Vec::new();
    let mut reported: HashSet<Entity> = HashSet::new();
    let mut previous = laid_out_boxes(app);
    // **Frame by frame, not two at a time.** A layout that flips every frame is
    // back where it started after two, so comparing a settled tree against
    // itself two updates later is blind to exactly the oscillation this exists
    // to find. Two single-frame comparisons see a period of one and a period of
    // two alike.
    //
    // A settled tree may be compared frame to frame at all because that is what
    // settled *means*: the after-layout passes are write-guarded, so once they
    // agree with the boxes they read, they write nothing and the next frame
    // reproduces the last. (`settle` takes two frames for a different reason —
    // reaching that state from a tree that was only just spawned.)
    for _frame in 0..2 {
        app.update();
        let current = laid_out_boxes(app);
        compare_settles(app, &previous, &current, &mut reported, &mut violations);
        previous = current;
    }
    violations
}

/// Report every node that moved, resized, appeared or vanished between two
/// consecutive frames of an untouched tree — each node at most once, however
/// many of the comparisons it fails.
///
/// The snapshots carry boxes and nothing else, and a node's name is looked up
/// only for a node that is actually being reported: this runs over every node of
/// every element in every cell of the matrix, where formatting a name per node
/// per frame is pure cost on the overwhelmingly common path where there is
/// nothing to say.
fn compare_settles(
    app: &App,
    before: &HashMap<Entity, Rect>,
    after: &HashMap<Entity, Rect>,
    reported: &mut HashSet<Entity>,
    violations: &mut Vec<String>,
) {
    for (entity, first) in before {
        let Some(second) = after.get(entity) else {
            if reported.insert(*entity) {
                violations.push(format!(
                    "{}: drawn at {first:?}, and not drawn at all on the very next frame — \
                     nothing touched the tree in between",
                    name_of(app, *entity),
                ));
            }
            continue;
        };
        // Compared in logical pixels, like every other check here, and
        // per-component in plain `f32` rather than with `glam`'s operators, for
        // the reason `border_box` gives: the workspace's
        // `arithmetic_side_effects` lint fires on the overloads and not on
        // floating-point arithmetic.
        let scale = app
            .world()
            .get::<ComputedNode>(*entity)
            .map_or(1.0, |computed| computed.inverse_scale_factor);
        let (first_size, second_size) = (first.size(), second.size());
        let drift = [
            (first.min.x - second.min.x).abs(),
            (first.min.y - second.min.y).abs(),
            (first_size.x - second_size.x).abs(),
            (first_size.y - second_size.y).abs(),
        ]
        .into_iter()
        .fold(0.0_f32, f32::max)
            * scale;
        if drift > STABILITY_EPSILON && reported.insert(*entity) {
            violations.push(format!(
                "{}: settled at {first:?} and then at {second:?} — the layout has no resting \
                 state, it alternates between two",
                name_of(app, *entity),
            ));
        }
    }
    // The other direction as well, because the flip that motivated this check is
    // a node *appearing*: an `…` marker toggling `Display` is hidden — and so
    // unlaid-out — on one of the two frames, and would slip through a comparison
    // that only walked the frame it was drawn on.
    for (entity, second) in after {
        if !before.contains_key(entity) && reported.insert(*entity) {
            violations.push(format!(
                "{}: not drawn, and drawn at {second:?} on the very next frame — nothing touched \
                 the tree in between",
                name_of(app, *entity),
            ));
        }
    }
}

/// How a node is named in a stability violation — the same rule as
/// [`describe`], read straight from the world.
fn name_of(app: &App, entity: Entity) -> String {
    describe(app.world().get::<Name>(entity), entity)
}

/// Every laid-out node's border box, by entity.
///
/// A `Display::None` subtree lays out at zero on both axes, which would compare
/// equal however it moved; skipping it keeps the comparison to nodes that are
/// actually drawn, and makes a node that appears or disappears between two
/// frames visible as a key that is in one snapshot and not the other.
fn laid_out_boxes(app: &mut App) -> HashMap<Entity, Rect> {
    let mut query = app
        .world_mut()
        .query::<(Entity, &ComputedNode, &UiGlobalTransform)>();
    query
        .iter(app.world())
        .filter(|(_entity, computed, _transform)| !computed.size.cmple(Vec2::ZERO).all())
        .map(|(entity, computed, transform)| (entity, border_box(computed, transform)))
        .collect()
}

/// The absolute angular difference between two angles, wrapped into `0..=PI`.
fn angular_difference(left: f32, right: f32) -> f32 {
    let raw = (left - right).rem_euclid(core::f32::consts::TAU);
    if raw > core::f32::consts::PI {
        core::f32::consts::TAU - raw
    } else {
        raw
    }
}

/// **Universal.** A text field must be tall enough to show a line of its text.
///
/// The check the gallery's eye caught before the harness did. A field sized in
/// *visible lines* that is allowed to yield height to a short container (see
/// `ui_text_input`'s `fill`) has a floor, and the floor is the whole point: put
/// the same field in a container that wants more room than it has — a scrolling
/// page holding more cards than fit — and without one it is squashed to nothing.
/// Every other check in this list is happy with that. The box is inside its
/// parent, inside the viewport, aligned correctly and overflowing nothing; it
/// simply shows no text.
///
/// Measured against the field's own **font size** rather than its shaped line
/// height, which nothing here can ask parley for: a field shorter than one em
/// cannot be showing a line, whatever the face does with leading. So it is a
/// floor under the floor — it does not police a field that is merely *tight*,
/// only one that has collapsed.
///
/// A field that is not laid out at all (a `Display::None` subtree lays out at
/// zero on **both** axes) is skipped; a collapsed one keeps its width, which is
/// what tells the two apart. So is a field whose size is declared relative to
/// the viewport or the rem rather than in pixels — every field in this UI
/// declares [`FontSize::Px`], and evaluating the others here would be inventing
/// a viewport the check does not have.
///
/// **Only meaningful where the editable-text stack is installed**, which is why
/// this is not in [`layout_violations`] but in [`interaction_violations`]. A
/// field's height is a `ContentSize` measure that
/// `update_editable_text_content_size` installs
/// ([`interact::install_text_editing`]); in a plain [`LayoutTest`] app that
/// system is absent, every field lays out at its own padding, and this would be
/// reporting the harness rather than the UI.
pub fn field_violations(app: &mut App) -> Vec<String> {
    let mut query = app
        .world_mut()
        .query_filtered::<(Entity, &ComputedNode, &TextFont, Option<&Name>), With<EditableText>>();
    let mut violations = Vec::new();
    for (entity, computed, font, name) in query.iter(app.world()) {
        if computed.size.x <= 0.0 && computed.size.y <= 0.0 {
            continue;
        }
        let FontSize::Px(font_size) = font.font_size else {
            continue;
        };
        let height = computed.size.y * computed.inverse_scale_factor;
        if height < font_size {
            violations.push(format!(
                "{}: laid out {height} logical px tall, less than the {font_size} px font it \
                 draws — the field is collapsed and shows no text at all",
                describe(name, entity),
            ));
        }
    }
    violations
}

/// Every check, over the whole tree, as one list.
///
/// The shape every matrix cell uses: assert the result is empty and print it on
/// failure, so one run reports everything wrong with the fixture rather than the
/// first thing.
///
/// **A new check belongs here.** That is what makes it retroactive: the moment it
/// is in this list it runs against every registered element, in every cell,
/// including the elements written before the check existed and the ones written
/// after.
pub fn layout_violations(app: &mut App, test: LayoutTest) -> Vec<String> {
    let mut violations = overflow_violations(app);
    violations.extend(containment_violations(app));
    violations.extend(clipping_violations(app));
    violations.extend(viewport_violations(app, test.viewport()));
    violations.extend(alignment_violations(app, test.direction()));
    violations.extend(radial_violations(app));
    violations.extend(radial_overlap_violations(app));
    // Not a layout question, but it belongs to the same sweep for the same
    // reason the others do: it has to run against what the viewer *spawns*,
    // over every element and floater, or it is a check somebody has to remember
    // to point at the panel that broke.
    violations.extend(unskinned_button_violations(app));
    // Last, because it is the one check that advances the app: everything above
    // reads the layout the caller settled, and this one asks whether settling it
    // again changes it.
    violations.extend(stability_violations(app));
    violations
}

/// Every check for an app built by [`interact::InteractionTest`]: the whole of
/// [`layout_violations`] plus the ones that need a stack the layout harness
/// deliberately does without.
///
/// The split is not tidiness. A check that cannot run in a plain
/// [`LayoutTest`] app must not be in that app's list, because "the harness left
/// the system out" and "the widget is broken" look identical from inside the
/// check — [`field_violations`] would fail every text field in the viewer for
/// the want of `update_editable_text_content_size`.
///
/// **A new check that needs the pointer or the text stack belongs here**, and
/// gets the same retroactive reach over the interaction sweeps that
/// [`layout_violations`] has over the layout matrix.
pub fn interaction_violations(app: &mut App, test: LayoutTest) -> Vec<String> {
    let mut violations = layout_violations(app, test);
    violations.extend(field_violations(app));
    violations.extend(orphan_root_violations(app));
    violations
}

// ---------------------------------------------------------------------------
// Driving input, so behaviour is checkable and not just the resting state.
// ---------------------------------------------------------------------------

/// Spawn one element from the registry into a fresh app, and settle it.
///
/// The whole of a matrix cell's setup. Returns the app and the element's root
/// entity, so a check can look at the tree and a behaviour test can click it.
/// Wire up [`UiAction`] recording on `app`, so [`activate`] / [`drain_actions`]
/// can read what an element's click meant.
///
/// Shared by [`spawn_element`] and any test that builds its own app rather than
/// going through the registry (a widget checked directly, like the pie), so the
/// action-recording machinery lives in one place.
pub fn enable_action_recording(app: &mut App) {
    app.add_message::<UiAction>()
        .init_resource::<RecordedActions>()
        .add_systems(Update, record_actions);
}

/// Build an app and spawn one registered element into it, ready to settle.
///
/// The element is spawned under the scaffold's UI root, so it lays out exactly
/// where it would live in the viewer.
pub fn spawn_element(test: LayoutTest, element: &UiElement, cx: ElementCx) -> App {
    let mut app = test.build();
    spawn_element_into(&mut app, element, cx);
    settle(&mut app);
    app
}

/// Wire one registered element's spawn into an app that is built but not yet
/// run, and turn on [`UiAction`] recording.
///
/// The half of [`spawn_element`] that is not "build a [`LayoutTest`] app", split
/// out so a host that builds its own app — the contract sweep, over
/// [`interact::InteractionTest`] — spawns the element exactly the same way
/// rather than a way of its own.
pub fn spawn_element_into(app: &mut App, element: &UiElement, cx: ElementCx) {
    enable_action_recording(app);
    // `Startup`, ordered after the root exists, because that is how a real panel
    // spawns — testing it any other way would be testing a different thing.
    let spawn = element.spawn;
    app.add_systems(
        Startup,
        (move |mut commands: Commands, root: Res<UiRoot>| {
            spawn(&mut commands, root.0, cx);
        })
        .after(UiScaffoldSystems::SpawnRoot),
    );
}

/// Spawn a fixture node **under the scaffold's UI root**, and hand back its
/// entity — the way every node in the viewer is born, and the only way a
/// hit-tested one may be born here.
///
/// A `Node` spawned with no parent is not merely "a node at the top level": it
/// is a **second UI root**, a sibling of [`spawn_ui_root`]'s. Two sibling roots
/// have no defined order in the UI stack, and the scaffold's root is
/// deliberately `Pickable { should_block_lower: false }` (so a click on empty UI
/// space reaches the world behind it). Put those together and a click on the
/// fixture node lands on **both** roots about half the time, in an order decided
/// by the hover map's hash: `bevy_input_focus`' `click_to_focus` then raises one
/// `AcquireFocus` per hit, the fixture's focuses it, and the scaffold root's —
/// carrying no `TabIndex` — bubbles all the way to the window, where
/// `acquire_focus` **clears the focus the fixture just gained**. Which one lands
/// last is a coin flip on entity ids, so the click-to-focus check that stands on
/// it passes or fails depending on how many entities the app happened to spawn
/// first ([[viewer-testkit-click-focus-resource-sensitive]]).
///
/// The registry's own fixtures never had this problem — [`spawn_element_into`]
/// has always spawned under `UiRoot` — so this is the same guarantee for a
/// hand-built fixture, and [`orphan_root_violations`] is the check that says so.
///
/// The root is spawned at `Startup`, so an app that has not run a frame yet has
/// none. Rather than make every caller remember that, this runs one frame first
/// when the root is missing.
pub fn spawn_under_root(app: &mut App, bundle: impl Bundle) -> Entity {
    if !app.world().contains_resource::<UiRoot>() {
        app.update();
    }
    let root = app.world().get_resource::<UiRoot>().map(|root| root.0);
    let entity = app.world_mut().spawn(bundle).id();
    if let Some(root) = root {
        app.world_mut().entity_mut(root).add_child(entity);
    }
    entity
}

/// Every UI node that is a **root of its own** other than the scaffold's.
///
/// A fixture that spawns a `Node` without a parent gets a second UI root, whose
/// stacking order against the scaffold's is undefined — see [`spawn_under_root`]
/// for what that costs a click. Nothing in the viewer produces one: every panel,
/// floater and widget is spawned into [`UiRoot`], so a second root here means the
/// fixture is shaped like nothing the viewer ever runs, and any hit-test over it
/// is answering about a tree that does not exist.
///
/// **Only meaningful where the pointer is installed**, which is why this is in
/// [`interaction_violations`] rather than [`layout_violations`]: a pure layout
/// fixture has no hit-testing for the second root to disturb, and several of them
/// legitimately lay a bare node out on its own.
pub fn orphan_root_violations(app: &mut App) -> Vec<String> {
    let scaffold = app.world().get_resource::<UiRoot>().map(|root| root.0);
    let mut query = app
        .world_mut()
        .query_filtered::<(Entity, Option<&Name>), (With<Node>, Without<ChildOf>)>();
    let mut violations = Vec::new();
    for (entity, name) in query.iter(app.world()) {
        if Some(entity) == scaffold {
            continue;
        }
        violations.push(format!(
            "{}: a `Node` with no parent is a second UI root, and its stacking against the \
             scaffold's root is undefined — spawn it with `spawn_under_root` so a click on it \
             cannot also land on the root behind it",
            describe(name, entity),
        ));
    }
    violations
}

/// Every named node that can **react** to input, in a stable order.
///
/// The address space a contract sweep aims at. A node qualifies when it carries
/// any of the four things that make a `Node` answer a gesture:
///
/// - `ObservedBy` — something is watching it, which is how every `.observe`-wired
///   widget in this viewer takes its click;
/// - `Button` — `bevy_ui_widgets`' own state machine;
/// - `TabIndex` — it is a keyboard stop;
/// - `EditableText` — it takes text.
///
/// The alternative, every named node, is mostly labels and backdrops: it costs a
/// whole app per gesture to re-prove that a caption ignores the mouse. Anything
/// that *could* react is here, so the sweep's coverage claim survives.
///
/// Sorted and deduplicated because a name is an *address* — a repeated one (a
/// table's rows, say) resolves through [`find_by_name`] to the first of them, so
/// the sweep gets one row for it rather than one per occurrence.
#[must_use]
pub fn interactive_nodes(app: &mut App) -> Vec<String> {
    let mut query = app.world_mut().query_filtered::<&Name, (
        With<Node>,
        Or<(
            With<ObservedBy>,
            With<Button>,
            With<TabIndex>,
            With<EditableText>,
        )>,
    )>();
    let mut names: Vec<String> = query
        .iter(app.world())
        .map(|name| name.as_str().to_owned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Every **button that paints a box no stylesheet can reach**.
///
/// The check `viewer-ui-button-widget` was written around, and the one whose
/// absence let the gap sit: the skin tests all spawned their own `.sk-button`
/// node and asked whether the cascade painted it, so they proved the *rule*
/// worked and never asked whether the viewer's own buttons wore the class. They
/// mostly did not — `ButtonSpec::class` was an `Option` that began at `None`,
/// and 14 of the 30 call sites, plus every hand-rolled box, left it there. It
/// took a live look at a theme that dresses `.sk-button` in nine-sliced art to
/// notice that the panels had not changed.
///
/// A node is in violation when it carries a button component **and** paints a
/// visible box, but no class beginning `sk-`. Both halves are load-bearing:
///
/// - *a button component*, either kind — `bevy_ui`'s own marker or
///   `bevy_ui_widgets`' headless one — because those are what the viewer's two
///   press idioms are built on;
/// - *and it paints a box*, because a button that paints nothing has nothing for
///   a skin to restate. A link run and a tab scroll arrow are buttons with no
///   surface of their own; demanding a class of them would be demanding a look
///   they deliberately do not have.
///
/// **"Paints" is a question about the values, not about the components.** `Node`
/// *requires* `BackgroundColor` and `BorderColor`, so every UI node in the world
/// carries both and their presence says nothing at all — asking for it flagged
/// every button in the viewer, the boxless ones included. What a skin can
/// restate is an actually visible surface: a background with some alpha, or a
/// border that is both coloured and non-zero-width.
#[must_use]
pub fn unskinned_button_violations(app: &mut App) -> Vec<String> {
    let mut query = app.world_mut().query_filtered::<(
        Entity,
        Option<&Name>,
        Option<&ClassList>,
        &Node,
        &BackgroundColor,
        &BorderColor,
    ), With<Button>>();
    let mut violations = Vec::new();
    for (entity, name, classes, node, background, border) in query.iter(app.world()) {
        let paints_background = background.0.alpha() > 0.0;
        let has_border_width = node.border != UiRect::ZERO;
        let paints_border = has_border_width
            && [border.top, border.right, border.bottom, border.left]
                .iter()
                .any(|side| side.alpha() > 0.0);
        if !paints_background && !paints_border {
            continue;
        }
        let skinned = classes.is_some_and(|classes| {
            classes
                .to_string()
                .split_whitespace()
                .any(|class| class.starts_with("sk-"))
        });
        if skinned {
            continue;
        }
        violations.push(format!(
            "{}: a button that paints its own box carries no `sk-` class, so no stylesheet can \
             reach it — spawn it through `ui_spawn::spawn_button`, which puts `.sk-button` on by \
             default, or name the class its family wears",
            describe(name, entity),
        ));
    }
    violations
}

/// Every named node that is a keyboard **stop**, in a stable order.
///
/// A stop is a node carrying a live [`TabIndex`]. "Live" is the whole subtlety
/// and it is already handled for us: the scaffold parks a hidden subtree's
/// `TabIndex` into `ParkedTabIndex`, so after [`settle`] the nodes this returns
/// are exactly the ones `Tab` can reach — see
/// [[viewer-audit-tab-panel-focus-order]].
///
/// A stop with no [`Name`] is skipped, because a contract addresses a node by
/// name and there is nothing to write in the table for an anonymous one.
#[must_use]
pub fn focusable_nodes(app: &mut App) -> Vec<String> {
    let mut query = app.world_mut().query_filtered::<&Name, With<TabIndex>>();
    let mut names: Vec<String> = query
        .iter(app.world())
        .map(|name| name.as_str().to_owned())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Find one node of the spawned tree by its [`Name`].
///
/// Elements name the nodes worth addressing, so a behaviour test can say "the
/// Cancel button" rather than reaching for an entity id it has no way to know.
pub fn find_by_name(app: &mut App, name: &str) -> Option<Entity> {
    let mut query = app.world_mut().query::<(Entity, &Name)>();
    query
        .iter(app.world())
        .find(|(_, node_name)| node_name.as_str() == name)
        .map(|(entity, _)| entity)
}

/// Where a named node ended up: its [`border_box`], in physical pixels.
///
/// The question a placement test asks — did the drop-down open above or below,
/// and did it stay inside the window — in the one form the harness measures
/// everything else in, so a widget's own test and [`viewport_violations`] cannot
/// disagree about what "outside" means. `None` when nothing carries the name, or
/// when it does but is not a laid-out node.
pub fn box_of(app: &mut App, name: &str) -> Option<Rect> {
    let entity = find_by_name(app, name)?;
    let world = app.world();
    let computed = world.get::<ComputedNode>(entity)?;
    let transform = world.get::<UiGlobalTransform>(entity)?;
    Some(border_box(computed, transform))
}

/// Activate a widget as a click or `Enter` would, and settle.
///
/// `bevy_ui_widgets` routes both a pointer click and a keyboard activation to the
/// same `Activate` event, so triggering it directly exercises the element's real
/// observer — the one the viewer runs — without a pointer, a window, or a
/// picking backend. What it deliberately does *not* cover is the hit-testing:
/// whether the button is where the user thinks it is. That is what
/// [`containment_violations`] and [`viewport_violations`] are for, and the two
/// together are the claim.
///
/// The `Activate` it raises carries no pointer button, which is what a keyboard
/// activation looks like — a pointer one says `Some(PointerButton::Primary)`,
/// the only button any `bevy_ui_widgets` widget answers for. An observer that
/// reads the button therefore needs a real gesture, which
/// [`crate::interact`] drives.
pub fn activate(app: &mut App, entity: Entity) {
    app.world_mut().trigger(Activate {
        entity,
        button: None,
    });
    settle(app);
}

/// Move keyboard focus one stop, as `Tab` (or `Shift+Tab`) would, and settle.
///
/// Goes through `bevy_input_focus`'s real navigation rather than setting
/// [`InputFocus`] directly, so what is tested is the thing the user drives: the
/// order, the wrap-around, and whether a node is reachable at all.
pub fn navigate(app: &mut App, action: NavAction) -> Option<Entity> {
    let focus = app.world().resource::<InputFocus>().clone();
    let mut navigation = SystemState::<TabNavigation>::new(app.world_mut());
    // `SystemState::get` is fallible and `expect` is denied workspace-wide, so
    // a navigation that cannot run reports "nowhere to go" rather than panicking.
    let next = navigation
        .get(app.world())
        .ok()
        .and_then(|navigation| navigation.navigate(&focus, action).ok());
    if let Some(next) = next {
        app.world_mut()
            .resource_mut::<InputFocus>()
            .set(next, FocusCause::Navigated);
    }
    settle(app);
    next
}

/// Every message of type `M` seen since the last [`drain`], kept across frames.
///
/// A Bevy message lives two frames and [`settle`] runs two updates, so reading
/// the queue directly races the swap; a copying system does not. The generic
/// form of [`RecordedActions`], for the interaction tier's other outputs
/// (floater commands, world commands, menu opens).
#[derive(Resource)]
pub struct Recorded<M: Message>(Vec<M>);

impl<M: Message> core::fmt::Debug for Recorded<M> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // `M` need not be `Debug`; the count is the useful part.
        f.debug_struct("Recorded")
            .field("len", &self.0.len())
            .finish()
    }
}

impl<M: Message> Default for Recorded<M> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

/// Start recording every `M`: registers the message (idempotent) and the
/// copying system.
pub fn record<M: Message + Clone>(app: &mut App) {
    if app.world().get_resource::<Recorded<M>>().is_some() {
        return;
    }
    app.add_message::<M>();
    app.init_resource::<Recorded<M>>();
    app.add_systems(Update, copy_recorded::<M>);
}

/// The copying system behind [`record`].
fn copy_recorded<M: Message + Clone>(
    mut messages: MessageReader<M>,
    mut recorded: ResMut<Recorded<M>>,
) {
    for message in messages.read() {
        recorded.0.push(message.clone());
    }
}

/// Every `M` recorded since the last call, oldest first.
pub fn drain<M: Message + Clone>(app: &mut App) -> Vec<M> {
    core::mem::take(&mut app.world_mut().resource_mut::<Recorded<M>>().0)
}

/// Every [`UiAction`] emitted since the last [`drain_actions`], kept across
/// frames — see there for why the message queue itself will not do.
#[derive(Resource, Debug, Clone, Default)]
pub struct RecordedActions(Vec<UiAction>);

/// Copy this frame's [`UiAction`]s into [`RecordedActions`] before the message
/// queue drops them.
fn record_actions(mut actions: MessageReader<UiAction>, mut recorded: ResMut<RecordedActions>) {
    recorded.0.extend(actions.read().copied());
}

/// Every [`UiAction`] the app has emitted since this was last called.
///
/// The assertion surface the registry's no-wiring rule buys: an element's button
/// is driven for real and what it *meant* is read off a queue, with nothing
/// behind it that could teleport an avatar or spend money.
///
/// Read from [`RecordedActions`] rather than straight from `Messages<UiAction>`:
/// a `Message` lives two frames and [`settle`] runs two updates, so draining the
/// queue directly races the buffer swap and reports an empty list for an action
/// that fired perfectly well. That is a false *negative* in a test whose whole
/// job is to notice that a button did something, which is the worst direction for
/// one to fail in.
pub fn drain_actions(app: &mut App) -> Vec<UiAction> {
    core::mem::take(&mut app.world_mut().resource_mut::<RecordedActions>().0)
}

#[cfg(test)]
mod stability_tests {
    //! Teeth for [`stability_violations`]: a check that never fires is
    //! indistinguishable from a UI that never flickers, and the whole of this
    //! one is the difference.

    use super::{LayoutTest, TestError, settle, spawn_under_root, stability_violations};
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    /// A settled tree that nothing writes to reports nothing.
    #[test]
    fn a_tree_at_rest_is_not_a_violation() {
        let mut app = LayoutTest::new().build();
        app.add_systems(
            Startup,
            (|mut commands: Commands, root: Res<crate::UiRoot>| {
                commands.spawn((
                    Node {
                        width: Val::Px(120.0),
                        height: Val::Px(40.0),
                        ..default()
                    },
                    Name::new("at-rest"),
                    ChildOf(root.0),
                ));
            })
            .after(crate::UiScaffoldSystems::SpawnRoot),
        );
        settle(&mut app);
        assert_eq!(stability_violations(&mut app), Vec::<String>::new());
    }

    /// A node whose width is rewritten from its own laid-out width — the shape
    /// of every feedback loop in this UI, reduced to four lines — is caught,
    /// and the message names it.
    #[test]
    fn a_node_that_flips_between_two_widths_is_caught() -> Result<(), TestError> {
        let mut app = LayoutTest::new().build();
        let flipper = spawn_under_root(
            &mut app,
            (
                Node {
                    width: Val::Px(120.0),
                    height: Val::Px(40.0),
                    ..default()
                },
                Name::new("flipper"),
            ),
        );
        // The loop: wide one frame, narrow the next, forever — a layout whose
        // output decides the next layout's input.
        app.add_systems(
            Update,
            move |mut nodes: Query<&mut Node>, computed: Query<&ComputedNode>| {
                let Ok(measured) = computed.get(flipper) else {
                    return;
                };
                let wanted = if measured.size.x > 100.0 { 60.0 } else { 120.0 };
                if let Ok(mut node) = nodes.get_mut(flipper) {
                    node.width = Val::Px(wanted);
                }
            },
        );
        settle(&mut app);
        let violations = stability_violations(&mut app);
        let reported = violations
            .first()
            .ok_or("the flipping node was not caught")?;
        assert!(
            reported.contains("flipper"),
            "the violation names the wrong node: {reported}",
        );
        Ok(())
    }
}

#[cfg(test)]
mod measure_tests {
    //! Teeth for the **text measure**, which everything else here stands on: a
    //! box that is the wrong size makes every check above it answer a question
    //! about a layout the viewer never performs.
    //!
    //! Two of these are `viewer-text-node-padding-measure`, in the shape it
    //! turned out to have once it was measured rather than described — a wrap
    //! width taken from the border box, and a hanging space counted as content.
    //! Both are fixed in the Bevy fork; these are what stops them coming back.
    //! The last three are `viewer-grid-row-height-from-unwrapped-text`, a
    //! column bounded by `max_width` that came out one line tall: two `taffy`
    //! defects, fixed in the taffy fork.

    use super::{LayoutTest, TestError, overflow_violations, settle, spawn_under_root};
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_viewer_ui_core::ui_font::UiFont;

    /// Prose long enough to wrap several times at every width used below, and
    /// ordinary enough that the wrap points are plain spaces — which is the
    /// point of the hanging-whitespace half.
    const PROSE: &str = "A much longer label, of the length a translated string reaches when \
                         the original was written in English and measured once, which is \
                         exactly the case a fixed pixel rect gets wrong.";

    /// [`PROSE`] in a column, with `text_padding` of its own on the text node's
    /// inline axis: the app, the text entity and the column entity.
    ///
    /// Under the scaffold root, never as a root of its own: a bare root is a
    /// grid item of `bevy_ui`'s implicit viewport node, and would test that
    /// path as well as the text measure.
    fn fixture(text_padding: f32) -> (App, Entity, Entity) {
        let mut app = LayoutTest::new().build();
        let text = app
            .world_mut()
            .spawn((
                Text::new(PROSE),
                UiFont::Sans.at(15.0),
                Node {
                    padding: UiRect::horizontal(Val::Px(text_padding)),
                    ..default()
                },
                Name::new("text"),
            ))
            .id();
        let column = spawn_under_root(
            &mut app,
            (
                Node {
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Name::new("column"),
            ),
        );
        app.world_mut().entity_mut(column).add_child(text);
        (app, text, column)
    }

    /// Set the column's width, settle, and give back the text node's `size` and
    /// `content_size`.
    ///
    /// Re-laying out one app rather than building one per width: the fixture is
    /// cheap but the font stack behind it is not, and the sweep below walks 150
    /// widths.
    fn measure_at(
        app: &mut App,
        text: Entity,
        column: Entity,
        column_width: f32,
    ) -> Result<(Vec2, Vec2), TestError> {
        let mut node = app
            .world_mut()
            .entity_mut(column)
            .into_mut::<Node>()
            .ok_or("the column is not a node")?;
        node.width = Val::Px(column_width);
        settle(app);
        let computed = app
            .world()
            .entity(text)
            .get::<ComputedNode>()
            .ok_or("the text node has no layout")?;
        Ok((computed.size, computed.content_size))
    }

    /// One layout: [`fixture`] plus a single [`measure_at`].
    fn measured(column_width: f32, text_padding: f32) -> Result<(Vec2, Vec2), TestError> {
        let (mut app, text, column) = fixture(text_padding);
        measure_at(&mut app, text, column, column_width)
    }

    /// A `Text` node carrying **its own** padding is wrapped at its **content
    /// box**, not at its border box.
    ///
    /// The bug this replaced: `TextMeasure::measure` preferred taffy's
    /// `known_width` — a *border box* width — over the `available_width` taffy
    /// had already subtracted the node's padding and border from. The text was
    /// measured at a width the renderer never wraps at, so the node came out
    /// short by however many lines the extra width saved, and the last ones
    /// hung out of the bottom of it.
    ///
    /// Written as three layouts rather than a pixel count, so it says what it
    /// means at any font: the padded node must match the *narrow* reference (the
    /// wrap it actually gets) and not the *wide* one (the wrap its border box
    /// would give) — and the two references must differ, or the comparison is
    /// vacuous.
    #[test]
    fn a_text_node_wraps_at_its_content_box() -> Result<(), TestError> {
        // 150 px of padding a side inside a 600 px column: a 300 px content box.
        let (padded, _) = measured(600.0, 150.0)?;
        let (narrow, _) = measured(300.0, 0.0)?;
        let (wide, _) = measured(600.0, 0.0)?;
        assert!(
            narrow.y > wide.y,
            "the two references wrap to the same height ({} vs {}), so this test could not tell \
             the two widths apart — lengthen `PROSE` or widen the gap",
            narrow.y,
            wide.y,
        );
        // Bit-exact, not a tolerance: the two go through the same layout at the
        // same width, so they are the same number or the wrap was not the same.
        assert_eq!(
            padded.y.to_bits(),
            narrow.y.to_bits(),
            "a `Text` node with 150 px of padding a side in a 600 px column is {} px tall; it \
             must match the same text wrapped at 300 px ({}), not at 600 ({})",
            padded.y,
            narrow.y,
            wide.y,
        );
        Ok(())
    }

    /// A wrapping text node is **never wider than the box it was measured
    /// into** — at any width, including the ones where the wrap lands badly.
    ///
    /// The space a soft wrap breaks at *hangs* past the wrap width, in parley as
    /// in CSS. Sizing the node from `Layout::full_width`, which counts that
    /// space, gave every wrapping label a content width up to one space advance
    /// — about a quarter em — wider than the box it had just been fitted to, and
    /// every ancestor inherited the error. It is invisible in English at most
    /// widths, which is why this sweeps widths rather than checking one: at 15 px
    /// text it showed at a 388 px box and not at a 384 px one.
    #[test]
    fn a_wrapped_text_node_is_never_wider_than_its_box() -> Result<(), TestError> {
        let (mut app, text, column) = fixture(0.0);
        let mut worst: Option<(f32, f32, f32)> = None;
        let mut width = 300.0_f32;
        while width <= 600.0 {
            let (size, content) = measure_at(&mut app, text, column, width)?;
            if content.x > size.x && worst.is_none_or(|(_, s, c)| content.x - size.x > c - s) {
                worst = Some((width, size.x, content.x));
            }
            width += 2.0;
        }
        assert_eq!(
            worst, None,
            "a wrapped text node measured wider than the box it was wrapped into: (column width, \
             box, content). That is hanging whitespace being counted as content — see \
             `viewer-text-node-padding-measure`",
        );
        Ok(())
    }

    /// A **shrink-to-fit run that ends in a space stays one line**.
    ///
    /// The other half of the hanging-space question, and the reason the fix is
    /// *count the hanging space where it fits the bounds* rather than the
    /// simpler *never count it*. A run sized to its own ink and then laid out
    /// again at exactly that width breaks at the space it can no longer hold,
    /// and takes a second line it draws nothing on.
    ///
    /// This is the real shape of `linkified-text`, whose every plain segment
    /// between two links ends in one: it went two lines tall in **every** cell of
    /// the matrix the first time this was fixed the simple way, which is how the
    /// simple way was caught.
    #[test]
    fn a_shrink_to_fit_run_ending_in_a_space_stays_one_line() -> Result<(), TestError> {
        let mut app = LayoutTest::new().build();
        let run = app
            .world_mut()
            .spawn((
                Text::new("See "),
                UiFont::Sans.at(15.0),
                // What a linkified segment carries: a bound, not a width, so the
                // run shrinks to its own content inside the wrapping row.
                Node {
                    max_width: Val::Percent(100.0),
                    ..default()
                },
                Name::new("run"),
            ))
            .id();
        let row = spawn_under_root(
            &mut app,
            (
                Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    align_items: AlignItems::Center,
                    width: Val::Percent(100.0),
                    ..default()
                },
                Name::new("wrapping-row"),
            ),
        );
        app.world_mut().entity_mut(row).add_child(run);
        settle(&mut app);
        let computed = app
            .world()
            .entity(run)
            .get::<ComputedNode>()
            .ok_or("the run has no layout")?;
        assert_eq!(
            computed.content_size.y.to_bits(),
            computed.size.y.to_bits(),
            "a run ending in a space took a line it does not draw: its box is {} tall and its \
             content {} — see `viewer-text-node-padding-measure`",
            computed.size.y,
            computed.content_size.y,
        );
        Ok(())
    }

    /// A column bounded by `max_width: 560` holding [`PROSE`], which wraps at
    /// that width, placed in `container` (or as a root of its own when that is
    /// `None`), then settled.
    ///
    /// The column is shrink-to-fit in every placement below, so its width is
    /// never definite beforehand: it is **measured** with no known width and
    /// clamped afterwards, which is the path the bug lived on.
    fn clamped_column_in(container: Option<Node>) -> App {
        let mut app = LayoutTest::new().build();
        let text = app
            .world_mut()
            .spawn((Text::new(PROSE), UiFont::Sans.at(15.0), Name::new("text")))
            .id();
        let column = app
            .world_mut()
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    max_width: Val::Px(560.0),
                    ..default()
                },
                Name::new("clamped-column"),
            ))
            .id();
        app.world_mut().entity_mut(column).add_child(text);
        if let Some(container) = container {
            let container = spawn_under_root(&mut app, (container, Name::new("container")));
            app.world_mut().entity_mut(container).add_child(column);
        }
        settle(&mut app);
        app
    }

    /// Assert `app` lays out with no overflow, naming the column's `placement`.
    fn assert_no_overflow(app: &mut App, placement: &str) {
        let violations = overflow_violations(app);
        assert!(
            violations.is_empty(),
            "a `max_width` column {placement} is shorter than the text it wraps; see \
             `viewer-grid-row-height-from-unwrapped-text`: {violations:#?}",
        );
    }

    /// A `max_width` column **as a grid item** is as tall as its wrapped text.
    ///
    /// A grid measures its items with no known width, and taffy's flexbox
    /// offered such a column's children the whole grid area rather than the
    /// 560 px the column can have. The text was measured as one line, the column
    /// took that height, and the text, laid out at 560 px in the end, wrapped to
    /// three lines and hung two of them out of the bottom.
    #[test]
    fn a_max_width_column_in_a_grid_is_as_tall_as_its_text() {
        let mut app = clamped_column_in(Some(Node {
            display: Display::Grid,
            align_items: AlignItems::Start,
            justify_items: JustifyItems::Start,
            width: Val::Px(1600.0),
            height: Val::Px(1200.0),
            ..default()
        }));
        assert_no_overflow(&mut app, "in a grid");
    }

    /// The same column **as a flex row item**, which reached the same symptom by
    /// another route: the row asks for the column's height at its clamped width,
    /// and taffy's measure cache answered from a measure made with *no* known
    /// width whose result merely came out clamped to that width, i.e. from a
    /// layout of the text as one line.
    #[test]
    fn a_max_width_column_in_a_flex_row_is_as_tall_as_its_text() {
        let mut app = clamped_column_in(Some(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Start,
            width: Val::Px(1600.0),
            height: Val::Px(1200.0),
            ..default()
        }));
        assert_no_overflow(&mut app, "in a flex row");
    }

    /// The same column **as a root of its own**: the shape the bug was first
    /// seen in, a bounded panel spawned without a parent. `bevy_ui` parents every
    /// root to an implicit viewport node that is a grid, so this is the grid case
    /// reached without anyone writing a grid.
    #[test]
    fn a_max_width_column_as_a_root_is_as_tall_as_its_text() {
        let mut app = clamped_column_in(None);
        assert_no_overflow(&mut app, "as a root node");
    }
}
