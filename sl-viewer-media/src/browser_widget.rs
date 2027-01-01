//! The reusable embedded-browser UI widget (`viewer-media-prim-browser`, UI
//! half): a `bevy_ui` node that renders one offscreen web-media surface
//! ([`crate::media_engine`]) and routes pointer + keyboard input to it — the
//! equivalent of the reference viewer's `LLMediaCtrl` (`web_browser` XUI
//! widget).
//!
//! Interaction model (the reference's):
//! - **Click to focus**: a press on the view focuses it (`bevy_input_focus`),
//!   which suppresses world keys via `input_context`, and forwards
//!   the click to the page.
//! - **Keys while focused** arrive as `FocusedInput<KeyboardInput>` on the
//!   node: navigation keys travel as portable VK codes
//!   ([`crate::media_keys`]), committed text as character input — never raw
//!   native key blobs.
//! - **`Escape`** releases focus (the scaffold's standard release), and
//!   **`Tab`** stays with the UI's focus navigation rather than the page — a
//!   deliberate divergence from the reference (`LLMediaCtrl` gives the plugin
//!   first refusal) so the widget can never become a focus trap.
//! - The pointer position reaches the page in surface pixels via
//!   [`RelativeCursorPosition`]; the surface itself is sized from the node's
//!   laid-out physical size, so page pixels are 1:1 with screen pixels.
//! - **A non-interactive view** — [`InteractionDisabled`](bevy::ui::InteractionDisabled)
//!   on the node, the reference's media that may be watched but not driven —
//!   forwards no press, release, hover or keystroke, and never takes focus.
//!   Scrolling and the mouse-leave notice stay live: a page the agent may not
//!   *drive* is still one they must be able to *read* to the bottom.
//! - **A link that opens a window** — `target="name"`, `target="_blank"`, a
//!   clicked `window.open` — is suppressed by the engine and left on the
//!   surface as a [`PopupRequest`]; `route_browser_popups` takes it from every
//!   view, whichever panel holds it, and routes it the way the reference's
//!   `LLMediaCtrl` routes `MEDIA_EVENT_CLICK_LINK_HREF` (`popup_route`).

use bevy::input::keyboard::KeyboardInput;
use bevy::input_focus::{FocusCause, FocusedInput, InputFocus};
use bevy::prelude::*;
use bevy::ui::RelativeCursorPosition;
use sl_viewer_ui_core::semantic::{Busy, Role, Semantic, SemanticValue};

use crate::media_engine::{MediaEngine, MediaEngineSystems, MediaSurfaceId, MediaSurfaces};
use crate::media_ime::{MediaIme, MediaImePlugin, MediaImeSystems};
use crate::media_keys::{current_modifiers, is_printable_text, vk_for_key_code};
use sl_cef::{KeyInput, MouseButton as MediaMouseButton, PopupRequest, SurfaceConfig};
use sl_viewer_intents::{DispatchSlurl, OpenWebBrowser, SlurlOrigin, WebTarget};
use sl_viewer_platform::system_browser::{ExternalUrl, open_in_system_browser};
use sl_viewer_platform::url_linkify::{LinkTarget, TextRun, linkify};
// Re-exported: they are part of this widget's public API
// ([`BrowserViewSpec`]), so a caller spawning a view need not also depend on
// the engine crate.
pub use sl_cef::{SurfaceTrust, ValidatedMediaUrl};

/// Pixels of page scroll per scroll-wheel line (Chromium's usual notch).
const WHEEL_PIXELS_PER_LINE: f32 = 40.0;

/// A view smaller than this on either axis is treated as not laid out yet.
const MIN_VIEW_PIXELS: f32 = 8.0;

/// One embedded browser view. Spawn with [`spawn_browser_view`]; the systems
/// here create its engine surface once the node has a laid-out size.
#[derive(Component, Debug)]
pub struct BrowserView {
    /// The URL the surface loads on creation (scheme-checked: see
    /// [`ValidatedMediaUrl`]).
    pub initial_url: ValidatedMediaUrl,
    /// Who wrote the page: decides both the request context (the shared one
    /// for trusted UI panels, so logins persist) and the capabilities the
    /// engine grants it.
    pub trust: SurfaceTrust,
    /// The live engine surface, once created.
    pub surface: Option<MediaSurfaceId>,
}

/// What [`spawn_browser_view`] needs to know.
#[derive(Debug, Clone)]
pub struct BrowserViewSpec {
    /// The URL to load (scheme-checked: see [`ValidatedMediaUrl`]).
    pub initial_url: ValidatedMediaUrl,
    /// Who wrote the page: in-world (isolated, hardened) or the viewer
    /// itself (shared request context, full capabilities).
    pub trust: SurfaceTrust,
    /// The tab order slot of the view.
    pub tab_index: i32,
    /// `None`: the view stretches to fill its parent (`flex_grow`). `Some`: a
    /// fixed height in logical pixels (width still fills).
    pub fixed_height: Option<f32>,
}

/// Entity → surface, mirrored into a `Send` resource so the despawn-cleanup
/// system can close surfaces without the (already despawned) component.
#[derive(Resource, Default)]
struct BrowserViewIndex(std::collections::HashMap<Entity, MediaSurfaceId>);

/// The browser view that held focus last frame, to notify the engine on
/// focus loss.
#[derive(Resource, Default)]
struct FocusedBrowserView(Option<Entity>);

/// The system that turns the views' popup requests into messages
/// (`route_browser_popups`): a reader that wants a popup's window in the
/// same frame orders itself after it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BrowserPopupSystems;

/// The embedded-browser widget plugin.
#[derive(Debug)]
pub struct BrowserWidgetPlugin;

impl Plugin for BrowserWidgetPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<MediaImePlugin>() {
            app.add_plugins(MediaImePlugin);
        }
        app.init_resource::<BrowserViewIndex>()
            .init_resource::<FocusedBrowserView>()
            .add_message::<OpenWebBrowser>()
            .add_message::<DispatchSlurl>()
            .add_systems(
                Update,
                (
                    create_browser_surfaces,
                    resize_browser_surfaces,
                    sync_browser_focus,
                    close_removed_browser_views,
                    describe_browser_views,
                )
                    .chain()
                    .after(MediaEngineSystems::Pump),
            )
            .add_systems(
                Update,
                route_browser_popups
                    .in_set(BrowserPopupSystems)
                    .after(MediaEngineSystems::Pump),
            )
            .add_systems(
                Update,
                route_browser_ime
                    .after(MediaEngineSystems::Pump)
                    .before(MediaImeSystems),
            );
    }
}

/// Spawn an embedded browser view under `parent`. The engine surface is
/// created lazily once layout gives the node a size; until then (or with the
/// engine disabled) the view is a dark placeholder.
pub fn spawn_browser_view(
    commands: &mut Commands,
    parent: Entity,
    spec: &BrowserViewSpec,
) -> Entity {
    let mut node = Node {
        width: Val::Percent(100.0),
        ..default()
    };
    match spec.fixed_height {
        Some(height) => node.height = Val::Px(height),
        None => {
            node.flex_grow = 1.0;
            node.min_height = Val::Px(64.0);
        }
    }
    commands
        .spawn((
            node,
            BrowserView {
                initial_url: spec.initial_url.clone(),
                trust: spec.trust,
                surface: None,
            },
            BackgroundColor(Color::srgb(0.08, 0.09, 0.11)),
            RelativeCursorPosition::default(),
            bevy::input_focus::tab_navigation::TabIndex(spec.tab_index),
            Pickable::default(),
            // A page, named by its title once it has one and by what it is
            // until then; its address is its value.
            Semantic::new(Role::Document).name_key("browser-view-name"),
            SemanticValue::default(),
            Name::new("browser-view"),
            ChildOf(parent),
        ))
        .observe(on_browser_press)
        .observe(on_browser_release)
        .observe(on_browser_move)
        .observe(on_browser_out)
        .observe(on_browser_scroll)
        .observe(on_browser_key)
        .id()
}

/// What [`describe_browser_views`] reads and writes of one view: its entity,
/// the view, its reported value, its label and whether it is [`Busy`].
type DescribedView = (
    Entity,
    &'static BrowserView,
    &'static mut SemanticValue,
    Option<&'static AccessibleLabel>,
    Has<Busy>,
);

/// Keep what each view reports to the automation and screen-reader model in
/// step with its page: the title as its name (none until the page states one),
/// the address as its value, and [`Busy`] until the document it is at has
/// presented. Written only on a change, so an idle page marks nothing
/// changed.
fn describe_browser_views(
    mut commands: Commands,
    mut views: Query<DescribedView>,
    surfaces: NonSend<MediaSurfaces>,
) {
    for (entity, view, mut value, label, busy) in &mut views {
        let slot = view.surface.and_then(|id| surfaces.get(id));
        // No surface yet is a page still to come; the placeholder of a viewer
        // without the engine never draws one, and is nothing to wait for.
        let wants_busy = match (view.surface, slot) {
            (None, _) => true,
            (Some(_), Some(slot)) => !slot.status.presented,
            (Some(_), None) => false,
        };
        if wants_busy != busy {
            if wants_busy {
                commands.entity(entity).insert(Busy);
            } else {
                commands.entity(entity).remove::<Busy>();
            }
        }
        let Some(slot) = slot else {
            continue;
        };
        let status = &slot.status;
        value.set_if_neq(SemanticValue(status.url.clone()));
        let named = label.map(|label| label.0.as_str());
        match (status.title.is_empty(), named) {
            (true, Some(_)) => {
                commands.entity(entity).remove::<AccessibleLabel>();
            }
            (false, current) if current != Some(status.title.as_str()) => {
                commands
                    .entity(entity)
                    .insert(AccessibleLabel(status.title.clone()));
            }
            _ => {}
        }
    }
}

/// Where a page's popup goes ([`popup_route`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum PopupRoute {
    /// A SLURL: to the SLURL dispatcher, as a clicked link if it was one.
    Slurl(String, SlurlOrigin),
    /// `target="_external"`: to the system browser.
    External(String),
    /// Anything else: to a web browser window.
    Window(OpenWebBrowser),
}

/// Route one popup the way the reference's `LLMediaCtrl` routes
/// `MEDIA_EVENT_CLICK_LINK_HREF`: a SLURL (`secondlife://…`, a
/// `maps.secondlife.com` link) is dispatched rather than browsed
/// (`LLURLDispatcher::dispatch` first), and the rest goes to `LLWeb::loadURL`
/// with the page's target — `_external` to the system browser, `_internal`
/// (like `_blank` or no target) to a new window, any other name to that name's
/// window.
fn popup_route(popup: PopupRequest) -> PopupRoute {
    let slurl = matches!(
        linkify(&popup.url).first(),
        Some(TextRun::Link(link)) if !matches!(link.target, LinkTarget::Web { .. })
    );
    if slurl {
        let origin = if popup.clicked {
            SlurlOrigin::Agent
        } else {
            SlurlOrigin::Page
        };
        return PopupRoute::Slurl(popup.url, origin);
    }
    let target = match popup.target.as_deref() {
        Some("_external") => return PopupRoute::External(popup.url),
        None | Some("_internal") => WebTarget::New,
        Some(name) => WebTarget::Named(name.to_owned()),
    };
    PopupRoute::Window(OpenWebBrowser {
        url: Some(popup.url),
        target,
    })
}

/// Take every view's popup request and route it ([`popup_route`]) — the
/// search tab's, a profile's, the media preview's and a browser window's
/// alike. The URL is the page's choice, not the agent's: the browser window
/// and the dispatcher validate it as they would any link.
fn route_browser_popups(
    views: Query<&BrowserView>,
    surfaces: Option<NonSend<MediaSurfaces>>,
    mut windows: MessageWriter<OpenWebBrowser>,
    mut slurls: MessageWriter<DispatchSlurl>,
) {
    let Some(surfaces) = surfaces else {
        return;
    };
    for view in &views {
        let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
            continue;
        };
        let Some(popup) = slot.surface.take_popup_request() else {
            continue;
        };
        match popup_route(popup) {
            PopupRoute::Slurl(url, origin) => {
                slurls.write(DispatchSlurl { url, origin });
            }
            PopupRoute::External(url) => match ExternalUrl::parse(&url) {
                Ok(url) => open_in_system_browser(&url),
                Err(error) => warn!("page popup {url} not opened externally: {error}"),
            },
            PopupRoute::Window(request) => {
                windows.write(request);
            }
        }
    }
}

/// The pointer position of `relative` in surface pixels, given the surface
/// size. `RelativeCursorPosition::normalized` is `(-0.5, -0.5)` at the
/// top-left corner and `(0.5, 0.5)` at the bottom-right.
fn surface_pixel(relative: &RelativeCursorPosition, size: UVec2) -> Option<(i32, i32)> {
    let normalized = relative.normalized?;
    let width = u16::try_from(size.x).unwrap_or(u16::MAX);
    let height = u16::try_from(size.y).unwrap_or(u16::MAX);
    let x = ((normalized.x + 0.5) * f32::from(width)).round();
    let y = ((normalized.y + 0.5) * f32::from(height)).round();
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    // The i32 range is far wider than any surface; f32→i32 via the checked
    // helper below keeps the cast lints happy.
    Some((float_to_pixel(x), float_to_pixel(y)))
}

/// A finite `f32` pixel coordinate as `i32`, saturating.
#[must_use]
pub fn float_to_pixel(value: f32) -> i32 {
    if value >= 2_147_483_000.0 {
        i32::MAX
    } else if value <= -2_147_483_000.0 {
        i32::MIN
    } else {
        // Truncation is fine for a rounded, range-checked pixel coordinate.
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "value is rounded and range-checked just above"
        )]
        {
            value as i32
        }
    }
}

/// The engine mouse button for a picking pointer button.
const fn media_button(button: PointerButton) -> MediaMouseButton {
    match button {
        PointerButton::Primary => MediaMouseButton::Left,
        PointerButton::Secondary => MediaMouseButton::Right,
        PointerButton::Middle => MediaMouseButton::Middle,
    }
}

/// Pointer press on a view: focus it (click-to-focus) and forward the press.
fn on_browser_press(
    event: On<PointerPress>,
    views: Query<(&BrowserView, &RelativeCursorPosition)>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    surfaces: NonSend<MediaSurfaces>,
    mut focus: ResMut<InputFocus>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    let entity = event.entity;
    let Ok((view, relative)) = views.get(entity) else {
        return;
    };
    // A non-interactive view (media the agent may watch but not drive) neither
    // takes focus nor forwards the click: taking focus would send the page every
    // subsequent keystroke through `on_browser_key`.
    if disabled.contains(entity) {
        return;
    }
    focus.set(entity, FocusCause::Pressed);
    let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
        return;
    };
    let Some((x, y)) = surface_pixel(relative, slot.size) else {
        return;
    };
    slot.surface.set_focus(true);
    slot.surface.mouse_button(
        x,
        y,
        media_button(event.button),
        true,
        event.count.clamp(1, 2),
        current_modifiers(&keyboard, &mouse),
    );
}

/// Pointer release on a view: forward the button up.
fn on_browser_release(
    event: On<PointerRelease>,
    views: Query<(&BrowserView, &RelativeCursorPosition)>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    surfaces: NonSend<MediaSurfaces>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    let Ok((view, relative)) = views.get(event.entity) else {
        return;
    };
    if disabled.contains(event.entity) {
        return;
    }
    let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
        return;
    };
    let Some((x, y)) = surface_pixel(relative, slot.size) else {
        return;
    };
    slot.surface.mouse_button(
        x,
        y,
        media_button(event.button),
        false,
        1,
        current_modifiers(&keyboard, &mouse),
    );
}

/// Pointer motion over a view: forward the hover position.
fn on_browser_move(
    event: On<PointerMove>,
    views: Query<(&BrowserView, &RelativeCursorPosition)>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    surfaces: NonSend<MediaSurfaces>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    let Ok((view, relative)) = views.get(event.entity) else {
        return;
    };
    // Hover is forwarded only where the click that follows it would be: a page
    // lighting its links up under a pointer that can never click them lies about
    // what the view will do.
    if disabled.contains(event.entity) {
        return;
    }
    let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
        return;
    };
    let Some((x, y)) = surface_pixel(relative, slot.size) else {
        return;
    };
    slot.surface
        .mouse_move(x, y, current_modifiers(&keyboard, &mouse));
}

/// Pointer leaving a view: tell the page.
fn on_browser_out(
    event: On<PointerOut>,
    views: Query<&BrowserView>,
    surfaces: NonSend<MediaSurfaces>,
) {
    let Ok(view) = views.get(event.entity) else {
        return;
    };
    if let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) {
        slot.surface.mouse_leave();
    }
}

/// Scroll over a view: forward as pixel deltas and keep it from also
/// scrolling an enclosing UI scroll container.
fn on_browser_scroll(
    mut event: On<PointerScroll>,
    views: Query<(&BrowserView, &RelativeCursorPosition)>,
    surfaces: NonSend<MediaSurfaces>,
) {
    let Ok((view, relative)) = views.get(event.entity) else {
        return;
    };
    let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
        return;
    };
    let Some((x, y)) = surface_pixel(relative, slot.size) else {
        return;
    };
    slot.surface.mouse_wheel(
        x,
        y,
        float_to_pixel(event.x * WHEEL_PIXELS_PER_LINE),
        float_to_pixel(event.y * WHEEL_PIXELS_PER_LINE),
    );
    event.propagate(false);
}

/// Keys while a view holds focus: navigation keys as portable VK events,
/// committed text as character input. `Tab` is left to the scaffold's focus
/// navigation and `Escape` to its focus release (see the module docs).
fn on_browser_key(
    event: On<FocusedInput<KeyboardInput>>,
    views: Query<&BrowserView>,
    disabled: Query<(), With<bevy::ui::InteractionDisabled>>,
    surfaces: NonSend<MediaSurfaces>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    ime: Option<Res<MediaIme>>,
) {
    let Ok(view) = views.get(event.focused_entity) else {
        return;
    };
    // While the IME composes, the keys are the IME's (see `crate::media_ime`).
    if ime.is_some_and(|ime| ime.composing()) {
        return;
    }
    // A view disabled *while* it held focus keeps that focus until the next
    // navigation, so the keystrokes are refused here rather than only at the
    // click that would have granted it.
    if disabled.contains(event.focused_entity) {
        return;
    }
    let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
        return;
    };
    let input = &event.input;
    if matches!(input.key_code, KeyCode::Tab | KeyCode::Escape) {
        return;
    }
    let modifiers = current_modifiers(&keyboard, &mouse);
    let down = input.state.is_pressed();
    if let Some(vk) = vk_for_key_code(input.key_code) {
        slot.surface.key(KeyInput {
            down,
            vk,
            modifiers,
        });
    }
    if down
        && let Some(text) = &input.text
        && is_printable_text(text)
    {
        slot.surface.insert_text(text);
    }
}

/// Hand the window's IME messages to the browser view holding the input focus,
/// and ask for the window's IME while one does ([`crate::media_ime`]). A
/// non-interactive view takes no text, so it neither asks nor receives.
fn route_browser_ime(
    focus: Res<InputFocus>,
    views: Query<&BrowserView, Without<bevy::ui::InteractionDisabled>>,
    surfaces: NonSend<MediaSurfaces>,
    mut events: MessageReader<bevy::window::Ime>,
    mut ime: ResMut<MediaIme>,
) {
    let slot = focus
        .get()
        .and_then(|entity| views.get(entity).ok())
        .and_then(|view| view.surface)
        .and_then(|id| surfaces.get(id));
    let Some(slot) = slot else {
        events.clear();
        return;
    };
    ime.request();
    for event in events.read() {
        ime.forward(slot.surface.as_ref(), event);
    }
}

/// Create the engine surface for every view whose node has a laid-out size,
/// and bind its image to the node.
fn create_browser_surfaces(
    mut views: Query<(Entity, &mut BrowserView, &ComputedNode)>,
    mut engine: NonSendMut<MediaEngine>,
    mut surfaces: NonSendMut<MediaSurfaces>,
    mut images: ResMut<Assets<Image>>,
    mut index: ResMut<BrowserViewIndex>,
    mut commands: Commands,
) {
    for (entity, mut view, computed) in &mut views {
        if view.surface.is_some() {
            continue;
        }
        let size = computed.size();
        if size.x < MIN_VIEW_PIXELS || size.y < MIN_VIEW_PIXELS {
            continue;
        }
        let config = SurfaceConfig {
            width: pixel_dimension(size.x),
            height: pixel_dimension(size.y),
            initial_url: view.initial_url.clone(),
            trust: view.trust,
            max_fps: 30,
            muted: false,
            loop_media: false,
        };
        let Some(id) = surfaces.create(&mut engine, &mut images, &config) else {
            // No engine: leave the placeholder and stop retrying.
            view.surface = Some(MediaSurfaceId::PLACEHOLDER);
            continue;
        };
        view.surface = Some(id);
        index.0.insert(entity, id);
        if let Some(slot) = surfaces.get(id) {
            commands
                .entity(entity)
                .insert(ImageNode::new(slot.image.clone()));
        }
    }
}

/// A positive `f32` pixel dimension as `u32` for the engine.
fn pixel_dimension(value: f32) -> u32 {
    if value <= 1.0 {
        1
    } else if value >= 8192.0 {
        8192
    } else {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "value is range-checked to [1, 8192] just above"
        )]
        {
            value as u32
        }
    }
}

/// Keep each surface sized to its node's laid-out physical size.
fn resize_browser_surfaces(
    views: Query<(&BrowserView, &ComputedNode), Changed<ComputedNode>>,
    surfaces: NonSend<MediaSurfaces>,
) {
    for (view, computed) in &views {
        let Some(slot) = view.surface.and_then(|id| surfaces.get(id)) else {
            continue;
        };
        let size = computed.size();
        if size.x < MIN_VIEW_PIXELS || size.y < MIN_VIEW_PIXELS {
            // Collapsed (hidden) views idle at 1 fps rather than resize to
            // nothing.
            slot.surface.set_max_fps(1);
            continue;
        }
        slot.surface.set_max_fps(30);
        slot.surface
            .resize(pixel_dimension(size.x), pixel_dimension(size.y));
    }
}

/// Mirror `bevy_input_focus` onto the engine: the view under focus gets
/// engine focus, the one that lost it gives it up.
///
/// Deliberately no `InputContext` parameter: this system also runs in the
/// gallery, which has no input-context resource — an unused `Res<InputContext>`
/// here failed Bevy's parameter validation and panicked the gallery at startup
/// (found during the R28 caret verification).
fn sync_browser_focus(
    focus: Res<InputFocus>,
    mut last: ResMut<FocusedBrowserView>,
    views: Query<&BrowserView>,
    surfaces: NonSend<MediaSurfaces>,
) {
    let current = focus.get().filter(|entity| views.contains(*entity));
    if current == last.0 {
        return;
    }
    if let Some(previous) = last.0
        && let Ok(view) = views.get(previous)
        && let Some(slot) = view.surface.and_then(|id| surfaces.get(id))
    {
        slot.surface.set_focus(false);
    }
    if let Some(next) = current
        && let Ok(view) = views.get(next)
        && let Some(slot) = view.surface.and_then(|id| surfaces.get(id))
    {
        slot.surface.set_focus(true);
    }
    last.0 = current;
}

/// Close the engine surface of every despawned view.
fn close_removed_browser_views(
    mut removed: RemovedComponents<BrowserView>,
    mut index: ResMut<BrowserViewIndex>,
    mut surfaces: NonSendMut<MediaSurfaces>,
) {
    for entity in removed.read() {
        if let Some(id) = index.0.remove(&entity) {
            surfaces.close(id);
        }
    }
}

/// The offline page a specimen's browser view shows: a `data:` URL headed by
/// `heading`, so a gallery / sweep run never touches the network. Shared by
/// this widget's specimen and the web floater's.
#[must_use]
pub fn specimen_page_url(heading: &str) -> ValidatedMediaUrl {
    let url = format!(
        "data:text/html,<body style='background:%23202430;color:%23e8e8f0;\
         font-family:sans-serif'><h2>{}</h2><p>offline specimen page</p></body>",
        heading.replace(' ', "%20")
    );
    // The one `data:` URL in the viewer, and the reason
    // `ValidatedMediaUrl::viewer_authored` exists: the page is composed right
    // here from a translated label, never from grid data. An unparsable one
    // (impossible for this literal) falls back to the empty page.
    ValidatedMediaUrl::viewer_authored(&url).unwrap_or_else(|error| {
        warn!("specimen page URL rejected ({error}); showing the empty page");
        ValidatedMediaUrl::blank()
    })
}

/// The offline gallery / test specimen: a bordered, fixed-size browser view
/// on a data URL (no network), or the dark placeholder when the media engine
/// is not running.
pub fn spawn_browser_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: sl_viewer_ui_core::ui_element::ElementCx,
) -> Entity {
    let frame = commands
        .spawn((
            Node {
                width: Val::Px(480.0),
                height: Val::Px(320.0),
                border: UiRect::all(Val::Px(1.0)),
                ..sl_viewer_ui_core::ui::column(Val::Px(0.0))
            },
            BorderColor::all(Color::srgb(0.4, 0.4, 0.45)),
            Name::new("browser-view-specimen"),
            ChildOf(parent),
        ))
        .id();
    spawn_browser_view(
        commands,
        frame,
        &BrowserViewSpec {
            initial_url: specimen_page_url(&cx.text("sl-client embedded browser")),
            trust: SurfaceTrust::InWorld,
            tab_index: 1,
            fixed_height: None,
        },
    );
    frame
}

#[cfg(test)]
mod tests {
    use super::{
        BrowserViewSpec, OpenWebBrowser, PopupRequest, PopupRoute, SlurlOrigin, SurfaceTrust,
        ValidatedMediaUrl, WebTarget, popup_route, spawn_browser_view,
    };
    use bevy::camera::NormalizedRenderTarget;
    use bevy::input_focus::InputFocus;
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::{Location, PointerId};
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    use crate::media_engine::MediaSurfaces;

    /// A boxed error so tests can use `?` instead of the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// A headless app with the two things the pointer observers take besides
    /// the view itself: the focus resource they write and the (empty) surface
    /// table they read. No engine — the surface lookup is not what is under
    /// test here, and every observer reaches the disabled check before it.
    fn browser_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<InputFocus>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .insert_non_send(MediaSurfaces::default());
        app.update();
        app
    }

    /// Spawn a browser view under a bare root and settle a frame.
    fn view(app: &mut App) -> Entity {
        let root = app.world_mut().spawn(Node::default()).id();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let entity = {
            let mut commands = Commands::new(&mut queue, app.world());
            spawn_browser_view(
                &mut commands,
                root,
                &BrowserViewSpec {
                    initial_url: ValidatedMediaUrl::blank(),
                    trust: SurfaceTrust::InWorld,
                    tab_index: 0,
                    fixed_height: Some(64.0),
                },
            )
        };
        queue.apply(app.world_mut());
        app.update();
        entity
    }

    /// Trigger a primary press on `entity` and settle a frame.
    fn press(app: &mut App, entity: Entity) {
        let event = PointerPress {
            entity,
            pointer: Pointer::new(
                PointerId::Mouse,
                Location {
                    target: NormalizedRenderTarget::None {
                        width: 800,
                        height: 600,
                    },
                    position: Vec2::ZERO,
                },
            ),
            button: PointerButton::Primary,
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            count: 1,
        };
        app.world_mut().trigger(event);
        app.update();
    }

    /// A click focuses a live view (click-to-focus) but not a
    /// [disabled](bevy::ui::InteractionDisabled) one — which is the load-bearing
    /// half of the refusal, because focus is what would route every subsequent
    /// keystroke into the page through `on_browser_key`.
    #[test]
    fn a_disabled_view_does_not_take_focus() -> Result<(), TestError> {
        let mut app = browser_app();
        let live = view(&mut app);
        press(&mut app, live);
        assert_eq!(
            app.world().resource::<InputFocus>().get(),
            Some(live),
            "a click focuses a live view"
        );

        app.world_mut().resource_mut::<InputFocus>().clear();
        app.world_mut()
            .entity_mut(live)
            .insert(bevy::ui::InteractionDisabled);
        app.update();
        press(&mut app, live);
        assert_eq!(
            app.world().resource::<InputFocus>().get(),
            None,
            "a disabled view refuses the focus the click would have given it"
        );
        Ok(())
    }

    /// The route a popup to `url` with the page's `target` takes.
    fn route(url: &str, target: &str) -> PopupRoute {
        popup_route(PopupRequest::new(url.to_owned(), target, true))
    }

    /// A web link opens a browser window: a new one for no target, `_blank`
    /// or the reference's `_internal`, the named one for any other name.
    #[test]
    fn a_web_popup_opens_a_window_by_its_target() {
        let page = "https://example.com/page";
        for target in ["", "_blank", "_internal"] {
            assert_eq!(
                route(page, target),
                PopupRoute::Window(OpenWebBrowser::new_window(Some(page.to_owned()))),
                "target {target:?}"
            );
        }
        assert_eq!(
            route(page, "stagewin"),
            PopupRoute::Window(OpenWebBrowser {
                url: Some(page.to_owned()),
                target: WebTarget::Named("stagewin".to_owned()),
            })
        );
    }

    /// `_external` sends the page to the system browser, as `LLWeb::loadURL`
    /// does.
    #[test]
    fn an_external_target_goes_to_the_system_browser() {
        let page = "https://example.com/page";
        assert_eq!(
            route(page, "_external"),
            PopupRoute::External(page.to_owned())
        );
    }

    /// A SLURL is dispatched, not browsed, whatever its target — including
    /// the `maps.secondlife.com` web form of a location.
    #[test]
    fn a_slurl_popup_is_dispatched() {
        for url in [
            "secondlife:///app/agent/3d6181b0-6a4b-97ef-18d8-722652995cf1/about",
            "secondlife://Ahern/128/128/24",
            "https://maps.secondlife.com/secondlife/Ahern/128/128/24",
        ] {
            assert_eq!(
                route(url, "stagewin"),
                PopupRoute::Slurl(url.to_owned(), SlurlOrigin::Agent),
                "{url}"
            );
            assert_eq!(
                popup_route(PopupRequest::new(url.to_owned(), "", false)),
                PopupRoute::Slurl(url.to_owned(), SlurlOrigin::Page),
                "{url}, which the page opened by itself"
            );
        }
    }
}
