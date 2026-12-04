//! The **UI gallery** (`viewer-ui-test-harness`): every registered UI element
//! rendered on its own and every registered floater openable, with **no login,
//! no grid and no world**.
//!
//! ```console
//! sl-client-bevy-viewer-gallery
//! ```
//!
//! # What it is for, now that the matrix is not its job
//!
//! The gallery answers the one question a machine cannot: **does this look
//! right**. Whether a layout is *correct* — content inside its box, nothing off
//! screen, columns straight, text unsliced — is machine-checkable, and
//! the viewer binary's `ui_test` sweep checks it across every element in every script, direction,
//! scale and translation length. Walking that grid by eye is exactly the
//! combinatorial explosion the harness exists to end, so the gallery does not try.
//!
//! What is left for a human is real and cannot be automated: is the spacing ugly,
//! is the contrast wrong, does the accent land somewhere silly, does this read as
//! one design with the panel next to it. And the discovery loop — a person
//! notices something wrong here, and the fix is a **check** in the viewer
//! binary's `ui_test` sweep, which from then on runs against every element
//! forever. The
//! gallery is where bugs are *found*; the harness is where they stay found.
//!
//! # Why it can exist at all
//!
//! Because of the registry's one rule: an element is **constructible without its
//! wiring** (`crate::ui_element`). Every button here is clickable and every
//! click is inert — the element emits a `UiAction` and, in this binary, nothing
//! listens. No teleport, no object edit, no L$. That is not a special gallery
//! mode with the dangerous parts stubbed out; it is the same construction the
//! viewer uses, minus the handlers.
//!
//! # Driving it
//!
//! | Key | What it does |
//! | --- | --- |
//! | `Tab` / `Shift+Tab` | walk the focusable widgets |
//! | `Enter` / `Space` | activate the focused widget (logs its inert action) |
//! | `D` | flip the layout direction (LTR / RTL) — the whole tree mirrors |
//! | `L` | cycle the strings: native, pseudolocalised, each script in turn |
//! | `S` | cycle the UI font size |
//! | `F4`–`F8` | toggle a foundation's demo panel (see [`crate::demo_panels`]) |
//! | `Escape` | quit |
//!
//! The **floater switcher** at the top of the page is the other half: one chip
//! per window in the caller's floater registry, and the floater manager is live
//! here, so a click opens a real window that drags, resizes, minimizes, docks
//! and closes. That is what a picture of a floater cannot answer.
//!
//! `L` and `D` are the matrix, hand-drivable. They are here not to *check* the
//! cells — the harness does that — but so a person can look at the cell a failing
//! check just named.

use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::input_focus::tab_navigation::{TabIndex, TabNavigationPlugin};
use bevy::log::LogPlugin;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui_widgets::{Activate, Button};
use bevy::window::PresentMode;
use bevy::winit::{UpdateMode, WinitSettings};
use bevy_flair::style::components::ClassList;
use tracing::info;

use crate::floater::{Floater, FloaterElement, FloaterPlugin, toggle_floater};
use crate::pie_menu::{FIXTURE_PIE, OpenPieMenu, PieMenuPlugin};
use crate::skin::SkinSelection;
use crate::skin::text_role;
use crate::ui::{
    UiDirection, UiPanelShown, UiRoot, UiScaffoldSystems, apply_panel_visibility,
    apply_ui_direction, column, invalidate_logical_boxes, park_new_tab_stops_in_hidden_subtrees,
    resolve_logical_boxes, row, scroll_focus_into_view, spawn_ui_root,
};
use crate::ui_element::{ElementCx, SCRIPTS, SampleText, UiAction, UiElement};
use crate::ui_font::{UiFont, register_ui_fonts};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::scrollbar::{
    ScrollTarget, scrollbar_corner, spawn_horizontal_scrollbar, spawn_scrollbar,
};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::virtual_list::VirtualList;

/// The key that flips the layout direction.
const DIRECTION_KEY: KeyCode = KeyCode::KeyD;

/// The key that cycles which strings the elements are shown with.
const SAMPLE_KEY: KeyCode = KeyCode::KeyL;

/// The key that cycles the UI font size.
const SIZE_KEY: KeyCode = KeyCode::KeyS;

/// The gallery's own chrome font size, in logical pixels. Fixed, deliberately:
/// the chrome must stay legible while the *elements* are cycled to 30 px, or the
/// thing telling you which cell you are looking at becomes unreadable exactly
/// when you need it.
const CHROME_FONT_SIZE: f32 = 13.0;

/// The font sizes [`SIZE_KEY`] cycles the elements through.
const FONT_SIZES: [f32; 4] = [11.0, 15.0, 22.0, 30.0];

/// The gallery's background.
const BACKGROUND: Color = Color::srgb(0.09, 0.10, 0.13);

/// An element card's backdrop, so each element reads as one thing.
const CARD_BACKGROUND: Color = Color::srgba(1.0, 1.0, 1.0, 0.04);

/// An element's id and summary: the muted role, so the harness you judge a
/// skin in is dressed by that skin too.
const CHROME_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The header line — a heading, which is a role the skin already names.
const HEADER_COLOR: Color = SkinPalette::FALLBACK.text_heading;

/// The sticky header bar's background — a touch lighter than the page, so the
/// fixed legend reads as a bar above the scrolling list.
const HEADER_BAR_BACKGROUND: Color = Color::srgb(0.14, 0.16, 0.20);

/// Which cell of the matrix the gallery is currently showing.
///
/// The same axes the `ui_test` sweep covers, exposed as one resource so a person
/// can steer to the cell a failing check named and look at it.
#[derive(Resource, Debug, Clone, Copy)]
struct GalleryCell {
    /// Which strings the elements are built with.
    text: SampleText,
    /// The size the elements' text is set at.
    font_size: f32,
}

impl Default for GalleryCell {
    /// The resting cell is the registry's own resting context, rather than a
    /// second opinion about it: the gallery opens on the same thing a test's
    /// baseline cell shows.
    fn default() -> Self {
        let resting = ElementCx::new();
        Self {
            text: resting.text,
            font_size: resting.font_size,
        }
    }
}

impl GalleryCell {
    /// This cell as the context an element is spawned with.
    const fn cx(self) -> ElementCx {
        ElementCx {
            text: self.text,
            font_size: self.font_size,
        }
    }

    /// The next sample in the cycle: native, pseudo, then each script in turn.
    ///
    /// Pseudolocalisation comes second rather than last because it is the one a
    /// person can still *read* while seeing it break — the most useful cell to
    /// land on by accident.
    fn next_sample(self) -> SampleText {
        match self.text {
            SampleText::Native => SampleText::Pseudo,
            SampleText::Pseudo => SCRIPTS
                .first()
                .map_or(SampleText::Native, SampleText::Script),
            SampleText::Script(current) => {
                let next = SCRIPTS
                    .iter()
                    .position(|sample| sample.name == current.name)
                    .and_then(|index| SCRIPTS.get(index.saturating_add(1)));
                next.map_or(SampleText::Native, SampleText::Script)
            }
        }
    }

    /// The next font size in the cycle.
    fn next_size(self) -> f32 {
        let index = FONT_SIZES
            .iter()
            .position(|size| size.to_bits() == self.font_size.to_bits())
            .map_or(0, |index| index.saturating_add(1));
        FONT_SIZES.get(index).copied().unwrap_or(FONT_SIZES[0])
    }
}

/// A marker on the scrolling page node, so [`scroll_gallery`] knows which
/// `ScrollPosition` the wheel drives.
#[derive(Component, Debug, Clone, Copy)]
struct GalleryPage;

/// Logical pixels scrolled per wheel notch reported in [`MouseScrollUnit::Line`],
/// matching [`sl_viewer_ui_core::virtual_list`] so the two surfaces scroll at one speed.
const LINE_SCROLL_PIXELS: f32 = 48.0;

/// How much of the current view a `PageUp` / `PageDown` keeps, in logical
/// pixels — one wheel notch's worth, so the eye has an anchor across the jump
/// rather than landing in unrelated content.
const PAGE_KEY_OVERLAP: f32 = LINE_SCROLL_PIXELS;

/// A marker on the node holding the element cards, so a cell change can clear
/// and respawn them without touching the chrome.
#[derive(Component, Debug, Clone, Copy)]
struct GalleryElements;

/// A marker on the header line, which reports the live cell.
#[derive(Component, Debug, Clone, Copy)]
struct GalleryHeader;

/// **What the gallery shows**, handed in by the caller rather than listed here.
///
/// The element and floater registries name every feature module plus the
/// handful of surfaces that live in the viewer binary itself, so they stay in
/// the composition root — see the crate docs. This resource is how they reach
/// the systems below.
#[derive(Resource, Debug, Clone, Copy)]
pub struct GalleryRegistry {
    /// Every panel and widget to render, in registry order.
    pub elements: &'static [UiElement],
    /// Every floater to spawn, in registry order.
    pub floaters: &'static [FloaterElement],
    /// The registrars that declare the viewer's settings. The gallery builds
    /// its store from them — every setting at its declared default, nothing
    /// loaded from disk and nothing ever saved — so a bound specimen edits a
    /// real setting, and a second widget bound to the same one follows it, as
    /// in the viewer.
    pub settings: &'static [fn(&mut ViewerSettings)],
}

/// Run the gallery: a window, the viewer's real UI scaffold, and every
/// registered element rendered on its own.
///
/// Returns Bevy's own [`AppExit`] rather than a `Result`, because there is
/// nothing *here* to fail at: no credentials to reject, no grid to be
/// unreachable, no world to fail to load. That is the whole point of the
/// gallery. The app underneath can still fail — a plugin that will not build, a
/// renderer thread that panics — and a gallery run that a harness drives
/// unattended must say so in its exit status rather than reporting success.
pub fn run(assets: AssetPlugin, registry: GalleryRegistry) -> AppExit {
    info!(
        elements = registry.elements.len(),
        floaters = registry.floaters.len(),
        scripts = SCRIPTS.len(),
        "starting the UI gallery: no login, no world; D flips direction, L cycles \
         script/pseudoloc, S cycles font size"
    );
    App::new()
        // **Errors are logged, not fatal, in the gallery.** Every floater here
        // shows its real content, built by the live window's own builder — and
        // with it the live window's observers, whose parameters name the
        // resources and message queues a *session* provides. The gallery has
        // no session, so a click on (say) a group profile's Join button fails
        // the observer's parameter validation, and Bevy's default fallback
        // handler panics on that. A specimen is meant to be looked at and
        // clicked through; one click must not take the whole gallery down. The
        // failure is still reported, at `error!`, naming the system and the
        // missing parameter.
        //
        // Inserted first: an observer captures the fallback handler when it is
        // spawned, so a later insert would miss every window built at startup.
        .insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::error,
        ))
        // The user's directories, as the viewer's own: the web-media profile
        // and the asset caches the specimens read land where the viewer's do.
        .insert_resource(sl_viewer_platform::paths::ViewerPaths::platform())
        // The viewer's declared settings, in memory only: a gallery that wrote
        // a setting back would be editing the user's preferences from a
        // surface meant to be clicked through. No `SettingsPersistPlugin`, so
        // nothing flushes, and `declared_for_test` loads nothing.
        .insert_resource(ViewerSettings::declared_for_test(registry.settings))
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "sl-client-bevy-viewer — UI gallery".to_owned(),
                        name: Some("sl-client-bevy-viewer-gallery".to_owned()),
                        present_mode: PresentMode::AutoVsync,
                        ..default()
                    }),
                    ..default()
                })
                // The viewer's own `assets/` tree, resolved by the caller (it
                // has to be: the development fallback is a compile-time
                // `CARGO_MANIFEST_DIR`). The gallery is where appearance is
                // judged, and a gallery with no skin has no focus ring at all.
                .set(assets)
                // The caller installs the tracing subscriber, as the viewer
                // does; two would clash over the global slot.
                .disable::<LogPlugin>(),
        )
        // The keyboard half of focus. `DefaultPlugins` wires focus dispatch but
        // not navigation, so without this `Tab` is inert — and a gallery in which
        // nothing can be focused cannot show that anything is focusable.
        .add_plugins(TabNavigationPlugin)
        // The floater manager, so every registered window is **live** here:
        // drag the title bar, drag the grip, minimize, dock, close, and watch
        // the front-most one take the highlight. A gallery that only drew a
        // window would answer none of the questions a floater actually raises,
        // and the manager needs no session — it is the same reason the pie is
        // the live widget below rather than a picture of one.
        .add_plugins(FloaterPlugin)
        // The radial menu (`viewer-ui-radial-menu`), which brings its own ring
        // material and the systems that drive a live pie. The gallery wants the
        // whole widget rather than a picture of one: a pie is almost entirely
        // gesture — the centre-jump near an edge, the dead zone, the two
        // interaction modes, descending into a sub-pie — and none of that is
        // visible on a menu that is only drawn. Right-click the `radial-menu-target`
        // card. Safe here despite the pointer grab, because the widget saves and
        // restores the cursor itself rather than relying on the viewer's input
        // context, which this binary has not got.
        .add_plugins(PieMenuPlugin)
        // The line-menu widget: the menu-bar specimen's drop-downs, and the
        // context menu the right-click toggle below opens. Right-click anywhere
        // in the gallery opens a pie or a drop-down context menu depending on the
        // `PointerMenuStyle` toggle, so the two presentations of a menu are
        // switchable side by side rather than one being a pre-opened card.
        .add_plugins(crate::menu::MenuWidgetPlugin)
        .init_resource::<PointerMenuStyle>()
        // The tab widget's runtime half: a resizable strip's width reaching layout
        // (the divider demo) and each tab's corners tracking the direction. It
        // also brings the scrollbar's runtime half, which hides the page's own
        // bars while there is nothing to scroll.
        .add_plugins(crate::ui_tab::TabWidgetPlugin)
        // The virtual list and the table widget: the floater specimens hold
        // real tables and lists, which lay their rows out, size and hide their
        // scrollbar, scroll under the wheel and sync their column widths only
        // with these. Without them a table is its spawn-time shell.
        .add_plugins((
            sl_viewer_ui_core::virtual_list::VirtualListPlugin,
            sl_viewer_ui_widgets::ui_table::TableWidgetPlugin,
        ))
        // The offscreen material spheres: the Build window's PBR swatch, the
        // material editor and the texture picker's material pane each render a
        // `MaterialPreview` through this, onto the face material the world
        // draws with. A specimen's material is inline, so nothing is fetched;
        // the two managers exist because the studio's systems read them, and
        // stay idle with no grid behind them.
        .add_plugins(crate::face_material::SlFaceMaterialPlugin)
        .init_resource::<sl_viewer_world_objects::textures::TextureManager>()
        .init_resource::<sl_viewer_world_objects::materials::MaterialManager>()
        .add_plugins(sl_viewer_world_objects::material_preview::MaterialPreviewPlugin)
        // The radio widget's runtime half: reconciles each option's indicator and
        // `Checked` marker so the radio specimens respond to clicks in the gallery.
        .add_plugins(crate::ui_radio::RadioWidgetPlugin)
        // The select box's runtime half: opens and dismisses the popover, and —
        // the part that is not optional — installs the per-frame pointer claim.
        // The combo's press observer takes `ResMut<UiPointerClaim>`, so without
        // this plugin the FIRST press on any select box in the gallery fails
        // parameter validation and takes the whole app down. Every specimen
        // carrying a combo was a grenade until this line: the widget spawns and
        // draws perfectly well on its own, so nothing looks wrong until someone
        // clicks it.
        .add_plugins(crate::ui_combo::ComboWidgetPlugin)
        // The sun / moon trackball's drawing half (viewer-ui-virtual-trackball):
        // places each marker from its aim and paints the below-horizon state.
        .add_plugins(crate::ui_trackball::TrackballPlugin)
        // The colour picker's runtime half: it *builds* the hue × saturation
        // picture the field is drawn with, syncs both markers and both slider
        // sets, and registers the `ColorPicked` its reply row writes. Without it
        // the picker's field is a flat grey box and pressing Cancel kills the
        // gallery on an unregistered message.
        .add_plugins(crate::ui_color_picker::ColorPickerPlugin)
        // The settings binding's write half: bevy's headless slider only
        // *announces* a drag, and a bound slider's observer here is what writes
        // the value back — so without it every preferences, quick-preferences
        // and audio slider in the gallery stayed where it was drawn. It writes
        // to the in-memory store inserted above.
        .add_plugins(sl_viewer_ui_widgets::settings_binding::SettingsBindingPlugin)
        // The text-input widget's runtime half: the numeric fields' whole-string
        // validator, so a bad arrangement reverts in the gallery too.
        .add_plugins(crate::ui_text_input::TextInputPlugin)
        // The search-field widget's runtime half: clear-button / placeholder
        // visibility, so the search specimen behaves in the gallery too.
        .add_plugins(crate::ui_search::SearchFieldPlugin)
        // The chat-input widgets' runtime halves, so the chat-input and
        // local-chat-input specimens are live in the gallery — the `:`-completer,
        // Enter-to-send and volume select box all work. The emoji button's
        // `OpenEmojiPicker` message is declared here (the gallery's picker is
        // its content, not the viewer's floater), so the button is inert rather
        // than a panic.
        .add_plugins(crate::emoji_complete::ColonCompletePlugin)
        .add_plugins(crate::chat_input::ChatInputPlugin)
        .add_plugins(crate::local_chat_input::LocalChatInputPlugin)
        .add_message::<crate::emoji_picker::OpenEmojiPicker>()
        // The emoji grid's runtime half, so the Emoji floater's search, group
        // tabs, tone swatches, hover preview and scrolling are live. It needs no
        // floater: each grid carries its own state.
        .add_plugins(crate::emoji_picker::EmojiGridPlugin)
        // The skin / design-token system, so the gallery is dressed in a real
        // skin and the switcher below can flip skins and theme overlays live.
        .insert_resource(crate::skin::SkinSelection::resolve(None, None, None, None))
        .add_plugins(crate::skin::ViewerSkinPlugin)
        // The web-media engine + browser widget, so the browser-view specimen
        // renders a real (offline, data-URL) page in the gallery — the fastest
        // way to exercise the embedded browser without a login. Soft-fails to
        // a placeholder when the CEF runtime is unavailable.
        .add_plugins(crate::media_engine::MediaEnginePlugin {
            enabled: true,
            // The gallery has no in-world media faces, so the video engine
            // has nothing to show; skip initialising GStreamer.
            video_enabled: false,
            headless: false,
        })
        .add_plugins(crate::browser_widget::BrowserWidgetPlugin)
        // The i18n scaffold, so the linkified-text widget's `Translator` (the
        // hover-tooltip category, the "(loading…)" placeholder) resolves here. It
        // is self-contained (its settings input is optional) and the specimens'
        // own strings still go through the cell's `SampleText`, not this.
        .add_plugins(crate::i18n::ViewerI18nPlugin)
        // The URL-linkification widget, so its gallery specimen renders live: icons,
        // the hover-URL tooltip and web-link opening all work here. Its name /
        // parcel caches are absent in this login-free binary (the widget treats them
        // as optional), so a name link would stay "(loading…)"; the specimen uses
        // fixed-label links. The two session messages it writes to are declared so
        // its `MessageWriter`s have somewhere inert to go.
        .add_message::<sl_client_bevy::SlCommand>()
        .add_message::<crate::intents::OpenWebBrowser>()
        .add_plugins(crate::linkified_text::LinkifiedTextPlugin)
        // The rich-text field, so the notecard specimens' embedded items and
        // link chips are placed in the flow of their text here too. Without it
        // a body's boxes stay hidden overlays: the field would still lay its
        // text out, but nothing would put the objects where parley reserved
        // room for them.
        .add_plugins(sl_viewer_ui_widgets::ui_rich_text::RichTextPlugin)
        // And the code editor's gutter over it, so the script editor's specimen
        // numbers its lines.
        .add_plugins(sl_viewer_ui_widgets::ui_code_editor::CodeEditorPlugin)
        // The `F4`–`F8` demo panels: hand-driven proof surfaces for the text,
        // scaffold, i18n, settings-binding and text-input foundations, over the
        // page. They used to ship in the viewer.
        .add_plugins(crate::demo_panels::DemoPanelsPlugin)
        // Seeded from `SL_VIEWER_UI_DIRECTION`, as the viewer does, so the gallery
        // can be started straight into RTL rather than only reached by pressing `D`.
        .insert_resource(UiDirection::from_env())
        // What to render, from the caller. `setup_gallery` and the respawn
        // systems all take it as a `Res`, so without this the very first
        // Startup system fails parameter validation and the gallery is a
        // window that never draws.
        .insert_resource(registry)
        .init_resource::<GalleryCell>()
        // Declared so an element's button has somewhere to emit to. Nothing reads
        // it but `log_actions`, which is exactly the point: in this binary every
        // click is inert by construction.
        .add_message::<UiAction>()
        // The asset editors' Save button names the floater it sits in and asks
        // for that window to be saved. A specimen sits in no window, so the ask
        // is never made — but the channel has to exist for the observer's
        // parameters to resolve at all, or pressing Save in the gallery is a
        // failed system rather than an inert button.
        .add_message::<crate::asset_editor::SaveEditorWindow>()
        .insert_resource(ClearColor(BACKGROUND))
        .add_systems(
            Startup,
            (
                register_ui_fonts,
                read_dump_element_request,
                spawn_gallery_camera,
                spawn_ui_root.in_set(UiScaffoldSystems::SpawnRoot),
                setup_gallery.after(UiScaffoldSystems::SpawnRoot),
            ),
        )
        .add_systems(
            Update,
            (
                drive_gallery_keys,
                respawn_elements_on_cell_change.after(drive_gallery_keys),
                update_gallery_header,
                update_skin_switcher_label,
                update_pointer_menu_label,
                scroll_gallery,
                scroll_gallery_by_keys,
                log_actions,
                quit_on_escape,
            ),
        )
        .add_systems(
            PostUpdate,
            (
                apply_panel_visibility,
                park_new_tab_stops_in_hidden_subtrees,
                invalidate_logical_boxes,
                resolve_logical_boxes,
                apply_ui_direction,
            )
                .chain()
                .before(bevy::ui::UiSystems::Layout),
        )
        // *After* layout, so both read this frame's computed boxes: the gallery
        // page is the scroll container the focus ring exposed as needing scroll-
        // into-view, and the tab order is re-numbered from on-screen position.
        .add_systems(
            PostUpdate,
            (
                order_gallery_tab_stops,
                scroll_focus_into_view,
                // Reads the same computed boxes to keep the stored offset from
                // banking slack past the end of the page.
                clamp_gallery_scroll,
                // And the diagnostic that reads them to answer "what is that".
                dump_element_card,
            )
                .after(bevy::ui::UiSystems::Layout),
        )
        .run()
}

/// Re-number the gallery's focus stops into reading order — top-to-bottom, then
/// leading-to-trailing — so `Tab` walks the page the way the eye does.
///
/// Every specimen sets its own `TabIndex` (almost all `0`), and the gallery packs
/// them from sources whose spawn / hierarchy order does not track where they land
/// on screen — a `floater` specimen parents to the root, the header switcher sits
/// above the page — so `bevy_input_focus`'s hierarchy-order tie-break makes `Tab`
/// jump around (`viewer-ui-gallery-tab-order`). Sorting the live positions and
/// assigning a rank sidesteps the cause whatever it is. Gallery-only: a real UI
/// orders its own stops deliberately, at spawn.
///
/// Runs after layout (positions are valid) and re-derives every frame, so a
/// cell-change respawn or a font-size reflow re-sorts for free; the `!=` guard
/// keeps it a no-op once the ranks have settled.
fn order_gallery_tab_stops(
    positions: Query<(Entity, &UiGlobalTransform), With<TabIndex>>,
    mut indices: Query<&mut TabIndex>,
) {
    let mut ordered: Vec<(Entity, f32, f32)> = positions
        .iter()
        .map(|(entity, transform)| (entity, transform.translation.y, transform.translation.x))
        .collect();
    // `total_cmp` is a total order (no `Option`, deterministic on ties), so the
    // sort never oscillates frame to frame for a settled layout.
    ordered.sort_by(|(_, a_y, a_x), (_, b_y, b_x)| a_y.total_cmp(b_y).then(a_x.total_cmp(b_x)));
    for (rank, (entity, _, _)) in ordered.iter().enumerate() {
        let Ok(mut index) = indices.get_mut(*entity) else {
            continue;
        };
        // `TabIndex` is `i32`; a gallery never has 2^31 stops, but avoid the
        // banned `as` cast anyway.
        let want = TabIndex(i32::try_from(rank).unwrap_or(i32::MAX));
        if *index != want {
            *index = want;
        }
    }
}

/// A 2D camera: the gallery renders UI and nothing else. No 3D, no world, no
/// scene — that is the whole idea.
fn spawn_gallery_camera(mut commands: Commands) {
    commands.spawn(Camera2d);
}

/// Scroll the gallery page with the mouse wheel.
///
/// `bevy_ui` clips an `Overflow::scroll` node but does not itself move it — the
/// app owns the wheel. Mirrors [`sl_viewer_ui_core::virtual_list::scroll_virtual_lists`]:
/// same per-notch step, same `Line` / `Pixel` unit handling. The offset floors at
/// zero; `bevy_ui` clamps the far end to the scrollable range at layout time.
///
/// **A list under the pointer owns the wheel**, as it does in the viewer: the
/// floater specimens hold real virtual lists, which `scroll_virtual_lists`
/// scrolls, and one notch must not move the list and the page behind it.
fn scroll_gallery(
    wheel: Res<AccumulatedMouseScroll>,
    hover_map: Res<HoverMap>,
    child_of: Query<&ChildOf>,
    lists: Query<(), With<VirtualList>>,
    mut pages: Query<&mut ScrollPosition, With<GalleryPage>>,
) {
    if wheel.delta.y.abs() < f32::EPSILON {
        return;
    }
    let over_a_list = hover_map
        .values()
        .flat_map(|hits| hits.keys())
        .any(|hovered| {
            core::iter::successors(Some(*hovered), |node| {
                child_of.get(*node).ok().map(ChildOf::parent)
            })
            .any(|node| lists.contains(node))
        });
    if over_a_list {
        return;
    }
    let delta = match wheel.unit {
        MouseScrollUnit::Line => wheel.delta.y * LINE_SCROLL_PIXELS,
        MouseScrollUnit::Pixel => wheel.delta.y,
    };
    for mut position in &mut pages {
        position.0.y = (position.0.y - delta).max(0.0);
    }
}

/// How far this page can scroll, in logical pixels.
///
/// `bevy_ui` computes the same quantity at layout (`max_possible_offset`) but
/// clamps it into [`ComputedNode::scroll_position`] **only** — the
/// `ScrollPosition` component the app writes is left exactly as it was found.
/// So a surface that scrolls itself has to know its own end, or the stored
/// offset walks off past the content and every press that should come back up
/// is spent undoing a number nothing on screen reflects.
fn max_page_scroll(computed: &ComputedNode) -> f32 {
    let physical = (computed.content_size.y - computed.size.y + computed.scrollbar_size.y).max(0.0);
    physical * computed.inverse_scale_factor()
}

/// Move the gallery page with `Home` / `End` / `PageUp` / `PageDown`.
///
/// A gallery is a long list read by someone looking for one card, and a wheel
/// is the slowest way to cross it. The page keys jump by a viewport less
/// [`PAGE_KEY_OVERLAP`], and `Home` / `End` go to the ends.
///
/// **A focused editor owns these keys.** Every one of them is a text motion,
/// and the gallery is full of live text fields — a `Home` meant for a caret
/// must not also throw the page to the top. That is why this checks
/// [`InputFocus`] where [`drive_gallery_keys`] does not: `D` / `L` / `S` are
/// the gallery's own letters, and typing one into a field is a nuisance; these
/// four are keys the field legitimately wants.
fn scroll_gallery_by_keys(
    keyboard: Res<ButtonInput<KeyCode>>,
    focus: Res<bevy::input_focus::InputFocus>,
    editors: Query<(), With<EditableText>>,
    mut pages: Query<(&mut ScrollPosition, &ComputedNode), With<GalleryPage>>,
) {
    if focus.get().is_some_and(|entity| editors.contains(entity)) {
        return;
    }
    for (mut position, computed) in &mut pages {
        let viewport = computed.size.y * computed.inverse_scale_factor();
        let page = (viewport - PAGE_KEY_OVERLAP).max(viewport * 0.5);
        let end = max_page_scroll(computed);
        let wanted = if keyboard.just_pressed(KeyCode::Home) {
            0.0
        } else if keyboard.just_pressed(KeyCode::End) {
            end
        } else if keyboard.just_pressed(KeyCode::PageDown) {
            position.0.y + page
        } else if keyboard.just_pressed(KeyCode::PageUp) {
            position.0.y - page
        } else {
            continue;
        };
        position.0.y = wanted.clamp(0.0, end);
    }
}

/// Pull the page's stored offset back to where the layout could actually take
/// it.
///
/// The wheel floors at zero and lets `bevy_ui` deal with the far end — which it
/// does for what it *draws*, and not for the `ScrollPosition` it was handed
/// (see [`max_page_scroll`]). So scrolling hard at the bottom of the page used
/// to bank an offset far past the content, and the next several notches upward
/// did nothing at all while the stored number came back down through the slack.
/// Running after layout, this keeps the number and the picture the same thing.
fn clamp_gallery_scroll(mut pages: Query<(&mut ScrollPosition, &ComputedNode), With<GalleryPage>>) {
    for (mut position, computed) in &mut pages {
        let end = max_page_scroll(computed);
        if position.0.y > end {
            position.0.y = end;
        }
    }
}

/// Spawn the chrome and the element list under the scaffold's root.
fn setup_gallery(
    mut commands: Commands,
    root: Res<crate::ui::UiRoot>,
    cell: Res<GalleryCell>,
    registry: Res<GalleryRegistry>,
) {
    // **The whole gallery is a right-click surface**, so a pie can be opened at any
    // screen position — including hard against an edge or in a corner, which is the
    // clamped-placement case worth being able to see by hand. This mirrors the real
    // viewer, where a right-click anywhere in the world opens the pie; there is no
    // persistent on-screen menu, so there is nothing to scroll to an edge. The
    // observer sits on the scaffold root, which receives the press wherever no
    // blocking widget is under the pointer — the margins and gaps, and every edge.
    commands.entity(root.0).observe(open_gallery_menu);
    // A **sticky header bar** outside the scroll area, so the key legend and the
    // live-cell readout stay on screen while the element list scrolls under it.
    // `flex_shrink: 0` keeps it at its content height; the page below takes the
    // rest.
    let header = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                padding: UiRect::all(Val::Px(12.0)),
                ..column(Val::Px(8.0))
            },
            BackgroundColor(HEADER_BAR_BACKGROUND),
            // Skinned, so the header bar recolours with the skin too.
            ClassList::new_with_classes(["sk-card"]),
            // Above the scrolling page in the UI stack, so `bevy_ui` picking
            // routes clicks on the switcher buttons to them even when the page is
            // scrolled — the page's scrolled-off content is not clipped for
            // picking and would otherwise sit over the sticky header and swallow
            // the clicks (the "controls only work at the very top" symptom).
            GlobalZIndex(1),
            ChildOf(root.0),
        ))
        .with_child((
            Text::default(),
            UiFont::Mono.at(CHROME_FONT_SIZE),
            text_role(HEADER_COLOR),
            GalleryHeader,
        ))
        .id();
    spawn_skin_switcher(&mut commands, header);
    // The page and its scrollbars: a row of [page column, bar column], where the
    // page column is [page, horizontal bar] and the bar column [vertical bar,
    // corner]. Each bar sits *beside* the content and holds its own space open,
    // rather than floating over the cards' edge where it would cover whatever a
    // card put there, and the corner is the square the two bars' ends meet at.
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                // Same reason as the page's own: let the flex child shrink below
                // its content so the page inside it clips and scrolls.
                min_height: Val::Px(0.0),
                ..row(Val::ZERO)
            },
            Name::new("gallery-body"),
            ChildOf(root.0),
        ))
        .id();
    let page_column = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                min_width: Val::Px(0.0),
                ..column(Val::ZERO)
            },
            Name::new("gallery-page-column"),
            ChildOf(body),
        ))
        .id();
    let page = commands
        .spawn((
            Node {
                // Takes the width the scrollbar leaves and the height the header
                // leaves, and scrolls its content: the element list runs past the
                // window at the larger font sizes, and a gallery that cannot reach
                // its own last element is not one. `min_height: 0` is what lets a
                // flex child shrink below its content so the overflow actually
                // clips and scrolls rather than growing off-screen; `min_width: 0`
                // is the same thing on the inline axis, without which a wide card
                // would push the scrollbar off the window instead of clipping.
                // Both overflow axes, so a wide element or translation stays
                // reachable too. Driven by [`scroll_gallery`],
                // [`scroll_gallery_by_keys`] and the bar beside it.
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                min_width: Val::Px(0.0),
                padding: UiRect::all(Val::Px(16.0)),
                overflow: Overflow::scroll(),
                ..column(Val::Px(12.0))
            },
            // `Overflow::scroll` only sets the style; the offset lives in this
            // separate component, which both the layout (to place the children)
            // and [`scroll_gallery`] (to move it) need present from the start.
            ScrollPosition::default(),
            GalleryPage,
            ChildOf(page_column),
        ))
        .id();
    spawn_gallery_scrollbars(&mut commands, body, page_column, page);
    let elements = commands
        .spawn((
            Node {
                ..column(Val::Px(12.0))
            },
            GalleryElements,
            ChildOf(page),
        ))
        .id();
    spawn_element_cards(&mut commands, elements, *cell, *registry);
    spawn_gallery_floaters(&mut commands, root.0, *cell, *registry);
}

/// A marker on a gallery-spawned floater's root, so a cell change can clear and
/// respawn the windows without touching the page around them.
#[derive(Component, Debug, Clone, Copy)]
struct GalleryFloater;

/// Spawn every registered floater under the scaffold root, **closed**.
///
/// Under the root rather than inside a card, because a floater's placement is an
/// absolute logical inset measured from its parent: put one in a card and every
/// window opens somewhere the viewer would never open it.
///
/// Closed, because thirty-odd windows at their default positions are one heap.
/// [`FloaterElement::spawn`] leaves a
/// window shown — which is what the headless sweep needs, since a hidden subtree
/// lays out at zero size and would make every check vacuous — so the gallery
/// closes it again straight afterwards and lets the chip strip open them one at
/// a time.
fn spawn_gallery_floaters(
    commands: &mut Commands,
    root: Entity,
    cell: GalleryCell,
    registry: GalleryRegistry,
) {
    for floater in registry.floaters {
        let handle = floater.spawn(commands, root, cell.cx());
        commands
            .entity(handle.root)
            .insert((UiPanelShown(false), GalleryFloater));
    }
}

/// The floater a chip opens, carried on the chip.
#[derive(Component, Debug, Clone, Copy)]
struct GalleryFloaterChip(&'static str);

/// Spawn the floater switcher card: one chip per registered window, each
/// toggling its own floater.
///
/// The gallery's answer to the fact that a floater has no card of its own — it
/// is not laid out in the page flow, it floats over it. So the page carries the
/// *openers* and the windows appear on top, which is exactly the relationship
/// the bottom toolbar and the menu bar have to them in the viewer.
fn spawn_floater_switcher(commands: &mut Commands, parent: Entity, registry: GalleryRegistry) {
    let card = commands.spawn(card_bundle(parent)).id();
    commands.spawn((
        Text::new(format!(
            "floaters — {} registered windows; click a name to open one, then drag its title \
             bar, grab the grip, minimize, dock or close it. Every registered floater is \
             here, and nothing hand-picked.",
            registry.floaters.len()
        )),
        UiFont::Mono.at(CHROME_FONT_SIZE),
        text_role(CHROME_COLOR),
        Node {
            max_width: Val::Px(740.0),
            ..default()
        },
        ChildOf(card),
    ));
    let strip = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(6.0),
                ..row(Val::Px(6.0))
            },
            ChildOf(card),
        ))
        .id();
    for floater in registry.floaters {
        commands
            .spawn((
                switcher_button(),
                GalleryFloaterChip(floater.id),
                Name::new(format!("gallery-floater-chip:{}", floater.id)),
                ChildOf(strip),
            ))
            .with_child(chip_text(floater.id))
            .observe(toggle_gallery_floater);
    }
}

/// Observer: open or close the chip's floater.
fn toggle_gallery_floater(
    activate: On<Activate>,
    chips: Query<&GalleryFloaterChip>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    let Ok(chip) = chips.get(activate.entity) else {
        return;
    };
    toggle_floater(&floaters, &mut panels, chip.0);
}

/// The label prefix in front of the live skin selection on the switcher.
const SKIN_SWITCHER_PREFIX: &str = "  ⇦ live: ";

/// A switcher control / chip's inline fallback background, so it is legible in
/// the instant before the skin `.css` loads (the `.sk-*` classes recolour it
/// once the skin is applied).
const CHIP_FALLBACK_BG: Color = Color::srgb(0.16, 0.19, 0.25);

/// A switcher control / chip's inline fallback border colour.
const CHIP_FALLBACK_BORDER: Color = Color::srgb(0.40, 0.50, 0.62);

/// A marker on the "next skin" button.
#[derive(Component, Debug, Clone, Copy)]
struct CycleSkinButton;

/// A marker on the "next theme" button.
#[derive(Component, Debug, Clone, Copy)]
struct CycleThemeButton;

/// A marker on the switcher's live-selection label text.
#[derive(Component, Debug, Clone, Copy)]
struct SkinSwitcherLabel;

/// Spawn the skin / theme switcher control under the gallery header: two buttons
/// that cycle the skin and its theme overlay, a live label of the current
/// selection, and a strip of skinned sample chips (a button, a tab, an accent
/// bar, and gain / loss swatches) that visibly recolour the instant a skin or
/// theme is selected. The buttons and chips are themselves skinned (`.sk-*`),
/// so the switcher is its own proof surface.
fn spawn_skin_switcher(commands: &mut Commands, header: Entity) {
    let strip = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(6.0),
                ..row(Val::Px(10.0))
            },
            ChildOf(header),
        ))
        .id();

    commands
        .spawn((switcher_button(), CycleSkinButton, ChildOf(strip)))
        .with_child(chip_text("Skin ▸"))
        .observe(cycle_skin_clicked);
    commands
        .spawn((switcher_button(), CycleThemeButton, ChildOf(strip)))
        .with_child(chip_text("Theme ▸"))
        .observe(cycle_theme_clicked);
    commands.spawn((
        Text::default(),
        UiFont::Mono.at(CHROME_FONT_SIZE),
        text_role(HEADER_COLOR),
        SkinSwitcherLabel,
        ChildOf(strip),
    ));

    // The right-click menu toggle: flips whether a right-click anywhere opens a
    // pie or a drop-down context menu, so both presentations are reachable from
    // the same surface.
    commands
        .spawn((switcher_button(), PointerMenuButton, ChildOf(strip)))
        .with_child(chip_text("Right-click ▸"))
        .observe(cycle_pointer_menu_clicked);
    commands.spawn((
        Text::default(),
        UiFont::Mono.at(CHROME_FONT_SIZE),
        text_role(HEADER_COLOR),
        PointerMenuLabel,
        ChildOf(strip),
    ));

    // Skinned sample chips: switching the skin or theme recolours these live.
    commands
        .spawn((chip("sk-button"), ChildOf(strip)))
        .with_child(chip_text("Button"));
    commands
        .spawn((chip("sk-tab"), ChildOf(strip)))
        .with_child(chip_text("Tab"));
    // The logical-box demo: a leading accent bar + hanging indent that mirrors
    // to the trailing edge under RTL (press `D`).
    commands
        .spawn((chip("sk-accent"), ChildOf(strip)))
        .with_child(chip_text("Accent"));
    commands.spawn((
        Text::new("▲ gain"),
        UiFont::Mono.at(CHROME_FONT_SIZE),
        TextColor(HEADER_COLOR),
        ClassList::new_with_classes(["sk-gain"]),
        ChildOf(strip),
    ));
    commands.spawn((
        Text::new("▼ loss"),
        UiFont::Mono.at(CHROME_FONT_SIZE),
        TextColor(HEADER_COLOR),
        ClassList::new_with_classes(["sk-loss"]),
        ChildOf(strip),
    ));
}

/// The bundle shared by the two switcher buttons: a focusable `bevy_ui_widgets`
/// button, skinned by the `sk-button` class, with inline fallback paint.
fn switcher_button() -> impl Bundle {
    (
        Button,
        ClassList::new_with_classes(["sk-button"]),
        Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(CHIP_FALLBACK_BG),
        BorderColor::all(CHIP_FALLBACK_BORDER),
    )
}

/// A non-interactive skinned chip carrying the given `sk-*` class, with inline
/// fallback paint.
fn chip(class: &'static str) -> impl Bundle {
    (
        ClassList::new_with_classes([class]),
        Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
            border: UiRect::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(CHIP_FALLBACK_BG),
        BorderColor::all(CHIP_FALLBACK_BORDER),
    )
}

/// A chip's text child. Its colour is inherited from the skinned parent (CSS
/// `color` is an inherited property), with white as the pre-skin fallback.
fn chip_text(label: &str) -> impl Bundle {
    (
        Text::new(label),
        UiFont::Sans.at(CHROME_FONT_SIZE),
        text_role(SkinPalette::FALLBACK.text_primary),
    )
}

/// Marker on the right-click menu toggle button.
#[derive(Component)]
struct PointerMenuButton;

/// Marker on the right-click menu toggle's live-selection label.
#[derive(Component)]
struct PointerMenuLabel;

/// Observer: flip the right-click menu presentation when its button is
/// activated.
fn cycle_pointer_menu_clicked(_activate: On<Activate>, mut style: ResMut<PointerMenuStyle>) {
    style.cycle();
}

/// Keep the right-click toggle's live label in step with [`PointerMenuStyle`].
fn update_pointer_menu_label(
    style: Res<PointerMenuStyle>,
    mut labels: Query<&mut Text, With<PointerMenuLabel>>,
) {
    if !style.is_changed() {
        return;
    }
    let wanted = format!("{SKIN_SWITCHER_PREFIX}{}", style.label());
    for mut text in &mut labels {
        if text.0 != wanted {
            wanted.clone_into(&mut text.0);
        }
    }
}

/// Observer: advance to the next skin when the skin button is activated.
fn cycle_skin_clicked(_activate: On<Activate>, mut selection: ResMut<SkinSelection>) {
    selection.cycle_skin();
}

/// Observer: advance the theme overlay when the theme button is activated.
fn cycle_theme_clicked(_activate: On<Activate>, mut selection: ResMut<SkinSelection>) {
    selection.cycle_theme();
}

/// Keep the switcher's live label in step with the current [`SkinSelection`].
fn update_skin_switcher_label(
    selection: Res<SkinSelection>,
    mut labels: Query<&mut Text, With<SkinSwitcherLabel>>,
) {
    if !selection.is_changed() {
        return;
    }
    let wanted = format!("{SKIN_SWITCHER_PREFIX}{}", selection.label());
    for mut text in &mut labels {
        if text.0 != wanted {
            wanted.clone_into(&mut text.0);
        }
    }
}

/// The bundle shared by every gallery element card: a content-sized column with
/// the card backdrop, **skinned** (`sk-card`) so it recolours with the active
/// skin / theme — which is what makes a skin switch visibly reskin the whole
/// gallery, not just the switcher chips.
fn card_bundle(parent: Entity) -> impl Bundle {
    (
        Node {
            padding: UiRect::all(Val::Px(10.0)),
            max_width: Val::Px(760.0),
            // A card is never squashed by the page it sits on. The page is a
            // definite-height scroll container holding far more cards than fit,
            // so any card that *can* shrink is asked to absorb that whole
            // shortfall — and a card showing its element at a height the viewer
            // never gives it is the one thing this gallery must not do. It cost
            // nothing while nothing inside a card could shrink; the first
            // element with a yielding field (the editors' body) collapsed to
            // less than a line of text.
            flex_shrink: 0.0,
            ..column(Val::Px(6.0))
        },
        BackgroundColor(CARD_BACKGROUND),
        ClassList::new_with_classes(["sk-card"]),
        ChildOf(parent),
    )
}

/// Spawn one card per registered element into `parent`.
///
/// Every element in the registry and nothing hand-picked, so an element added to
/// the registry shows up here for free — the same property that gets it swept by
/// the harness.
fn spawn_element_cards(
    commands: &mut Commands,
    parent: Entity,
    cell: GalleryCell,
    registry: GalleryRegistry,
) {
    // First, because the windows it opens float over everything below it and a
    // person should not have to scroll to the bottom to find the openers.
    spawn_floater_switcher(commands, parent, registry);
    for element in registry.elements {
        let card = commands
            .spawn((
                card_bundle(parent),
                // Named after the element it holds, so a diagnosis has
                // something to address: `dump_element_card` finds a card this
                // way, and an entity inspector shows which card a stray node
                // belongs to without counting siblings.
                Name::new(format!("{GALLERY_CARD_PREFIX}{}", element.id)),
            ))
            .id();
        commands.spawn((
            Text::new(format!("{} — {}", element.id, element.summary)),
            UiFont::Mono.at(CHROME_FONT_SIZE),
            text_role(CHROME_COLOR),
            ChildOf(card),
        ));
        (element.spawn)(commands, card, cell.cx());
    }
    spawn_resizable_tabs_card(commands, parent, cell);
    spawn_scroll_tabs_cards(commands, parent, cell);
}

/// Spawn the tab **scroll demo** cards — a few-tabs and a many-tabs copy of each
/// orientation, so the scroll control (a vertical scrollbar, horizontal arrows)
/// can be seen appearing when the tabs outgrow the space and staying hidden when
/// they fit. Auto from available space — the pairs differ only in tab count.
///
/// Not driven by the element registry: a scrolling strip clips its tabs, and the human
/// wants to drive the wheel / arrows here.
fn spawn_scroll_tabs_cards(commands: &mut Commands, parent: Entity, cell: GalleryCell) {
    use crate::ui_tab::{TabPlacement, spawn_tabs_scroll_demo};
    for (placement, few, many, control, id) in [
        (
            TabPlacement::BlockStart,
            "tabs-scroll-h-few",
            "tabs-scroll-h-many",
            "trailing-edge arrows",
            "horizontal",
        ),
        (
            TabPlacement::InlineStart,
            "tabs-scroll-v-few",
            "tabs-scroll-v-many",
            "a scrollbar (drag it or use the wheel)",
            "vertical",
        ),
    ] {
        let card = commands.spawn(card_bundle(parent)).id();
        commands.spawn((
            Text::new(format!(
                "{id} tab overflow — a few tabs (left, no control) beside many (right, {control}); \
                 the control auto-shows from available space, not a flag."
            )),
            UiFont::Mono.at(CHROME_FONT_SIZE),
            text_role(CHROME_COLOR),
            ChildOf(card),
        ));
        // The two copies side by side so the presence / absence of the control is
        // a direct comparison — and **wrapping**, so the many-tabs copy drops to
        // its own line rather than both being shrunk to share one. A card is at
        // most 760 px and a horizontal strip may take 640 of that, so a row that
        // could not wrap squeezed the few-tabs copy until its last tab clipped
        // (showing the arrows it exists to show *not* showing) and still let the
        // many-tabs copy spill past the card's edge.
        let row = commands
            .spawn((
                Node {
                    align_items: AlignItems::Start,
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(12.0),
                    ..row(Val::Px(16.0))
                },
                ChildOf(card),
            ))
            .id();
        spawn_tabs_scroll_demo(commands, row, cell.cx(), placement, 3, few);
        spawn_tabs_scroll_demo(commands, row, cell.cx(), placement, 12, many);
    }
}

/// Spawn the resizable-tabs demo card — the one surface where a human can grab
/// the divider and drag it.
///
/// Not driven by the element registry because a clipped tab label is deliberate overflow
/// the harness would flag (see [`crate::ui_tab::spawn_tabs_resizable_demo`]); the
/// gallery hosts it by hand instead. Rebuilt with the rest on a cell change.
fn spawn_resizable_tabs_card(commands: &mut Commands, parent: Entity, cell: GalleryCell) {
    let card = commands.spawn(card_bundle(parent)).id();
    commands.spawn((
        Text::new(
            "tabs-resizable — vertical tabs with a draggable divider; grab the bright grip and \
             drag to move the split (not in the harness registry — clipped labels are deliberate \
             overflow)."
                .to_owned(),
        ),
        UiFont::Mono.at(CHROME_FONT_SIZE),
        text_role(CHROME_COLOR),
        ChildOf(card),
    ));
    crate::ui_tab::spawn_tabs_resizable_demo(commands, card, cell.cx());
}

/// The prefix on an element card's [`Name`], ahead of the element's own id.
const GALLERY_CARD_PREFIX: &str = "gallery-card:";

/// The environment variable naming an element whose card subtree to dump once
/// the layout has settled — `SL_GALLERY_DUMP_ELEMENT=notecard-reader`.
const DUMP_ELEMENT_ENV: &str = "SL_GALLERY_DUMP_ELEMENT";

/// How many frames to let pass before dumping, so the dump reads a settled
/// layout rather than the first frame's guesses (fonts load, text measures, and
/// a scroll container resolves over several frames).
///
/// Overridable with `SL_GALLERY_DUMP_AFTER`, because "the dump never appeared"
/// has two causes — the countdown has not finished, or the system is not
/// running at all — and being able to ask for frame 1 tells them apart.
const DUMP_SETTLE_FRAMES: u32 = 120;

/// How often to say the countdown is still running, in frames. Without this a
/// silent log is ambiguous between "still settling" and "never scheduled".
const DUMP_PROGRESS_EVERY: u32 = 30;

/// A pending [`dump_element_card`] request: which card, and how many frames of
/// settling are left.
#[derive(Resource, Debug, Clone)]
struct DumpElementCard {
    /// The element id [`DUMP_ELEMENT_ENV`] named.
    id: String,
    /// Frames still to wait.
    countdown: u32,
}

/// Install the [`DUMP_ELEMENT_ENV`] request, if the environment asks for one.
fn read_dump_element_request(mut commands: Commands) {
    let Ok(id) = std::env::var(DUMP_ELEMENT_ENV) else {
        return;
    };
    if id.is_empty() {
        return;
    }
    let countdown = std::env::var("SL_GALLERY_DUMP_AFTER")
        .ok()
        .and_then(|frames| frames.parse::<u32>().ok())
        .unwrap_or(DUMP_SETTLE_FRAMES);
    info!(element = %id, frames = countdown, "will dump this element card's laid-out subtree");
    commands.insert_resource(DumpElementCard { id, countdown });
    // **Keep the frames coming.** `bevy_winit`'s default throttles an unfocused
    // window to react-on-event, and a dump run is unattended by definition — the
    // window never takes focus, so the settle countdown simply stopped, at 90
    // frames left, for the whole run. Continuous while a dump is pending, and
    // only then: the gallery is a desktop app the rest of the time and has no
    // reason to spin a GPU at 60 Hz for a still picture.
    commands.insert_resource(WinitSettings {
        focused_mode: UpdateMode::Continuous,
        unfocused_mode: UpdateMode::Continuous,
    });
}

/// Everything [`dump_element_card`] reads off the tree.
///
/// One [`SystemParam`] rather than six parameters, because six plus the request
/// and the commands is past what a system may take — and they really are one
/// thing: the row this prints per node.
#[derive(bevy::ecs::system::SystemParam)]
struct DumpQueries<'w, 's> {
    /// Every named entity, for the card lookup and each node's own label.
    names: Query<'w, 's, (Entity, &'static Name)>,
    /// The tree walk.
    children: Query<'w, 's, &'static Children>,
    /// The geometry. `UiGlobalTransform`, **not** `GlobalTransform`: a
    /// `bevy_ui` node carries the former, and a query for the latter matches
    /// nothing and so reports every node in the tree as "not laid out".
    nodes: Query<'w, 's, (&'static ComputedNode, &'static bevy::ui::UiGlobalTransform)>,
    /// What a node says, if it says anything.
    texts: Query<'w, 's, &'static Text>,
    /// What a node draws, if it draws a texture — the question that sends a
    /// diagnosis down the "is this an unloaded image" path or away from it.
    images: Query<'w, 's, &'static bevy::ui::widget::ImageNode>,
    /// And what it fills, if it fills anything.
    backgrounds: Query<'w, 's, &'static BackgroundColor>,
}

/// Log one element card's laid-out subtree: every node's name, box, position
/// and what it draws.
///
/// The tool for "something large is being drawn and nothing says what"
/// (`viewer-notecard-body-draws-a-giant-artifact`). A headless
/// `spawn_element` probe answers a different question — it measures the layout
/// stub, where the fonts, the text engine and the real widget systems are not
/// — so an artifact that appears only in the running viewer has to be measured
/// in the running viewer, and the gallery is the cheapest place that has one.
///
/// Runs **after** `UiSystems::Layout`, or it would read last frame's boxes, and
/// only once the layout has settled ([`DUMP_SETTLE_FRAMES`]). Each line carries
/// the node's own `Name` and its depth, so the indentation *is* the ancestry —
/// a name alone does not say which card a stray node belongs to.
///
/// Sizes are logical pixels (the units a stylesheet and a bug report are
/// written in); the position is the node's centre, which is what a
/// `GlobalTransform` holds for a UI node.
fn dump_element_card(
    mut commands: Commands,
    request: Option<ResMut<DumpElementCard>>,
    tree: DumpQueries,
) {
    let DumpQueries {
        names,
        children,
        nodes,
        texts,
        images,
        backgrounds,
    } = &tree;
    let Some(mut request) = request else {
        return;
    };
    if let Some(left) = request.countdown.checked_sub(1) {
        request.countdown = left;
        if left % DUMP_PROGRESS_EVERY == 0 {
            info!(frames_left = left, "settling before the card dump");
        }
        return;
    }
    let wanted = format!("{GALLERY_CARD_PREFIX}{}", request.id);
    let Some((card, _)) = names.iter().find(|(_, name)| name.as_str() == wanted) else {
        warn!(element = %request.id, "no gallery card by that name — nothing dumped");
        commands.remove_resource::<DumpElementCard>();
        return;
    };
    info!(element = %request.id, "=== card subtree ===");
    let mut stack = vec![(card, 0_usize)];
    while let Some((entity, depth)) = stack.pop() {
        let indent = "  ".repeat(depth);
        let name = names
            .get(entity)
            .map_or_else(|_error| String::from("-"), |(_, name)| name.to_string());
        let geometry = nodes.get(entity).map_or_else(
            |_error| String::from("(not a laid-out node)"),
            |(computed, transform)| {
                // Component-wise, in plain `f32`: the whole-vector form is a
                // `Vec2 * f32` operator, which the workspace's
                // `arithmetic_side_effects` lint refuses on an overloaded type.
                let scale = computed.inverse_scale_factor();
                format!(
                    "{:.0}x{:.0} at ({:.0},{:.0})",
                    computed.size.x * scale,
                    computed.size.y * scale,
                    transform.translation.x * scale,
                    transform.translation.y * scale,
                )
            },
        );
        let mut draws = Vec::new();
        if let Ok(text) = texts.get(entity) {
            let shown: String = text.0.chars().take(24).collect();
            draws.push(format!("text {shown:?} ({} chars)", text.0.chars().count()));
        }
        if let Ok(image) = images.get(entity) {
            draws.push(format!("image tint={:?}", image.color));
        }
        if let Ok(background) = backgrounds.get(entity)
            && background.0.alpha() > 0.0
        {
            draws.push(format!("bg={:?}", background.0));
        }
        info!("{indent}{name} {geometry} {}", draws.join(" "));
        if let Ok(kids) = children.get(entity) {
            // Reversed, so the pop order above walks them front to back.
            stack.extend(kids.iter().rev().map(|kid| (kid, depth.saturating_add(1))));
        }
    }
    commands.remove_resource::<DumpElementCard>();
}

/// Spawn the page's two scrollbars — the shared
/// [`scrollbar`](sl_viewer_ui_core::scrollbar) widget pointed at the page, so
/// each thumb sizes and drags itself against the page's own scroll range: a
/// vertical bar in a column beside the page column, a horizontal one under the
/// page, and the corner square where they meet.
///
/// The same widget every list and tab strip wears, because a person looking
/// at the gallery is looking at those: a chrome bar of its own invention would
/// be one more thing on screen that is not what the viewer does — and a skin
/// that gives scrollbars arrow ends gives these them too.
///
/// Each bar shows only while the page overflows on its axis — the horizontal
/// one rarely, for a wide card or a long translation.
fn spawn_gallery_scrollbars(
    commands: &mut Commands,
    body: Entity,
    page_column: Entity,
    page: Entity,
) {
    let bar_column = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                ..column(Val::ZERO)
            },
            Name::new("gallery-bar-column"),
            ChildOf(body),
        ))
        .id();
    spawn_scrollbar(
        commands,
        bar_column,
        ScrollTarget::Container(page),
        Node {
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            ..default()
        },
        "gallery-scrollbar",
    );
    commands.spawn(scrollbar_corner(bar_column));
    spawn_horizontal_scrollbar(
        commands,
        page_column,
        page,
        Node::default(),
        "gallery-hscrollbar",
    );
}

/// Read the gallery's keys into [`GalleryCell`] / [`UiDirection`].
fn drive_gallery_keys(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut cell: ResMut<GalleryCell>,
    mut direction: ResMut<UiDirection>,
) {
    if keyboard.just_pressed(DIRECTION_KEY) {
        *direction = match *direction {
            UiDirection::Ltr => UiDirection::Rtl,
            UiDirection::Rtl => UiDirection::Ltr,
        };
    }
    if keyboard.just_pressed(SAMPLE_KEY) {
        cell.text = cell.next_sample();
    }
    if keyboard.just_pressed(SIZE_KEY) {
        cell.font_size = cell.next_size();
    }
}

/// Rebuild every card when the cell changes.
///
/// Despawned and respawned rather than patched, because an element's strings are
/// baked in at construction — exactly as a real panel's are, and exactly as
/// `viewer-i18n-fluent-scaffold` will rebuild them on a locale switch. Patching
/// the text in place would be the gallery testing a code path the viewer does not
/// have.
fn respawn_elements_on_cell_change(
    mut commands: Commands,
    cell: Res<GalleryCell>,
    root: Res<UiRoot>,
    registry: Res<GalleryRegistry>,
    lists: Query<Entity, With<GalleryElements>>,
    windows: Query<Entity, With<GalleryFloater>>,
) {
    if !cell.is_changed() || cell.is_added() {
        return;
    }
    for list in &lists {
        commands.entity(list).despawn_related::<Children>();
        spawn_element_cards(&mut commands, list, *cell, *registry);
    }
    // The floaters too, and for the same reason: a window's title is baked in at
    // construction, so the only way to see it in the new cell is to rebuild it.
    // Any window that was open closes — the alternative is remembering which
    // ones were, which is a live-viewer concern (`floater_persist`) rather than
    // something the gallery should grow its own version of.
    for window in &windows {
        commands.entity(window).despawn();
    }
    spawn_gallery_floaters(&mut commands, root.0, *cell, *registry);
}

/// Keep the header reporting the live cell, so a person always knows which of the
/// matrix's cells is on screen.
fn update_gallery_header(
    cell: Res<GalleryCell>,
    direction: Res<UiDirection>,
    registry: Res<GalleryRegistry>,
    mut headers: Query<&mut Text, With<GalleryHeader>>,
) {
    if !cell.is_changed() && !direction.is_changed() {
        return;
    }
    let wanted = format!(
        "UI gallery — {} elements, {} floaters | strings: {} (L) | size: {} px (S) | \
         direction: {} (D) | Home/End/PgUp/PgDn scroll | Tab walks, Enter activates \
         (inert), Escape quits",
        registry.elements.len(),
        registry.floaters.len(),
        cell.text.name(),
        cell.font_size,
        if direction.is_rtl() { "RTL" } else { "LTR" },
    );
    for mut text in &mut headers {
        if text.0 != wanted {
            wanted.clone_into(&mut text.0);
        }
    }
}

/// Log every [`UiAction`] an element emits.
///
/// The gallery's entire action wiring, and the demonstration that the registry's
/// no-wiring rule holds: a click reaches a log line and stops there. In the
/// viewer this is where a real handler would sit.
fn log_actions(mut actions: MessageReader<UiAction>) {
    for action in actions.read() {
        info!(
            element = action.element,
            action = action.action,
            "element action (inert in the gallery)"
        );
    }
}

/// Which menu a right-click on the gallery surface opens — the two presentations
/// of a menu, switchable so they can be compared without one being a pre-opened
/// card. Cycled by the header's toggle button.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PointerMenuStyle {
    /// A radial (pie) menu at the pointer.
    #[default]
    Pie,
    /// A line-based drop-down context menu at the pointer.
    DropDown,
}

impl PointerMenuStyle {
    /// Advance to the other presentation.
    const fn cycle(&mut self) {
        *self = match *self {
            Self::Pie => Self::DropDown,
            Self::DropDown => Self::Pie,
        };
    }

    /// The live label of the current presentation.
    const fn label(self) -> &'static str {
        match self {
            Self::Pie => "pie",
            Self::DropDown => "drop-down",
        }
    }
}

/// Open a menu where the gallery was right-clicked, in whichever presentation
/// the [`PointerMenuStyle`] toggle selects.
///
/// The **secondary** button, as a context menu is everywhere. It opens at the
/// pointer, so a right-click near a viewport edge exercises the inward clamp /
/// edge flip, and one in a corner exercises both edges at once — the placement
/// cases the unit tests cover and this lets a person watch, in either widget.
fn open_gallery_menu(
    press: On<PointerPress>,
    style: Res<PointerMenuStyle>,
    mut pies: MessageWriter<OpenPieMenu>,
    mut context_menus: MessageWriter<crate::menu::OpenContextMenu>,
) {
    if press.button != PointerButton::Secondary {
        return;
    }
    match *style {
        PointerMenuStyle::Pie => {
            pies.write(OpenPieMenu {
                menu: &FIXTURE_PIE,
                at: press.pointer.position,
                element: "radial-menu",
                conditions: Vec::new(),
            });
        }
        PointerMenuStyle::DropDown => {
            context_menus.write(crate::menu::OpenContextMenu {
                menu: &crate::menu::FIXTURE_CONTEXT_MENU,
                at: press.pointer.position,
                element: "context-menu",
                conditions: Vec::new(),
            });
        }
    }
}

/// Quit on `Escape`.
fn quit_on_escape(keyboard: Res<ButtonInput<KeyCode>>, mut exit: MessageWriter<AppExit>) {
    if keyboard.just_pressed(KeyCode::Escape) {
        exit.write(AppExit::Success);
    }
}

#[cfg(test)]
mod tests {
    use super::{FONT_SIZES, GalleryCell};
    use crate::ui_element::{SCRIPTS, SampleText};
    use pretty_assertions::assert_eq;

    /// The sample cycle reaches every script and closes back to native, so a
    /// person pressing `L` can get to any cell the harness might name — and can
    /// get back out again.
    #[test]
    fn the_sample_cycle_visits_every_script_and_closes() {
        let mut cell = GalleryCell::default();
        let mut seen = Vec::new();
        // Native + pseudo + one step per script, then back to native.
        for _step in 0..SCRIPTS.len().saturating_add(2) {
            seen.push(cell.text.name().to_owned());
            cell.text = cell.next_sample();
        }
        assert_eq!(
            cell.text,
            SampleText::Native,
            "the cycle must close back to native: {seen:?}"
        );
        for sample in SCRIPTS {
            assert!(
                seen.iter().any(|name| name == sample.name),
                "the cycle never reaches {}: {seen:?}",
                sample.name
            );
        }
    }

    /// The size cycle closes, and visits every size.
    #[test]
    fn the_size_cycle_visits_every_size_and_closes() {
        let mut cell = GalleryCell {
            font_size: FONT_SIZES[0],
            ..GalleryCell::default()
        };
        let mut seen = Vec::new();
        for _step in 0..FONT_SIZES.len() {
            seen.push(cell.font_size);
            cell.font_size = cell.next_size();
        }
        assert_eq!(
            cell.font_size.to_bits(),
            FONT_SIZES[0].to_bits(),
            "the size cycle must close"
        );
        let mut sizes: Vec<u32> = seen.iter().map(|size| size.to_bits()).collect();
        sizes.sort_unstable();
        sizes.dedup();
        assert_eq!(sizes.len(), FONT_SIZES.len(), "every size must be visited");
    }
}
