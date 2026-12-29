//! The **Compass** window (`viewer-avatar-alignment-tools`): the own avatar's
//! heading on a compass rose, and the buttons that turn it — Firestorm's
//! `floater_avatar_align.xml` and its small form `floater_avatar_align_mini.xml`.
//!
//! A click on the rose's ring turns the avatar to the nearest of the eight
//! compass points, a click on its middle turns it to face the nearest avatar,
//! and the zone under the pointer lights up. The yellow needle is the heading,
//! the number under the rose its bearing. The full form adds steps of 1°, 10°,
//! 45° and 90° either way, *To nearest cardinal* and *Face nearest avatar*; the
//! small one keeps the 1° steps and the facing. A button on each switches to the
//! other form, which [`SETTING_ALIGN_MINI`] remembers.
//!
//! The rose is a picture this module paints (`paint_rose`) and repaints only
//! when the heading, the lit zone or its size changed. North is up and east to
//! the right in either layout direction, as on a map.
//!
//! # Deliberate differences from the reference
//!
//! - **The small form keeps its title bar.** The reference's is a bare rose
//!   dragged by any part of it and closed only from the menu; here every window
//!   is moved and closed by its chrome.
//! - **The form button names the form it switches to**, where the reference's
//!   names the one shown.
//!
//! Reference (Firestorm, read-only): `FSAvatarAlignBase::drawCompass`,
//! `handleMouseDown`, `repositionOnToggle` (`fsfloateravataralign.cpp`).

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::RelativeCursorPosition;
use bevy::window::PrimaryWindow;
use sl_settings::{Scope, SettingValue};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::i18n::Translated;
use sl_viewer_ui_core::semantic::{Role, Semantic};
use sl_viewer_ui_core::skin::text_role;
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::{ElementCx, TextSizedByGraphic};
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_core::ui_spawn::{self, ButtonSpec, UiLabel};
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, spawn_floater,
};
use sl_viewer_world_api::AvatarControls;

use super::{AlignAvatar, SETTING_ALIGN_MINI, bearing_of_yaw, nearest_point};

/// The full form's stable floater id.
pub const COMPASS_FLOATER_ID: &str = "avatar-align";

/// The small form's stable floater id.
pub const COMPASS_MINI_FLOATER_ID: &str = "avatar-align-mini";

/// The windows' font size, logical px.
const FONT_SIZE: f32 = 13.0;

/// A compass letter's font size, logical px.
const LETTER_FONT_SIZE: f32 = 12.0;

/// The margin round the full form's rose its letters stand in, logical px.
const LETTER_MARGIN: f32 = 18.0;

/// The rose's middle, as a part of its radius: a click there faces the nearest
/// avatar.
const CENTRE_PART: f32 = 0.25;

/// A rose smaller than this many logical px across leaves out the intercardinal
/// arms and the bearing (the reference's `mini_compact`).
const COMPACT_BELOW: f32 = 100.0;

/// The rose picture the gallery's specimens share.
const SPECIMEN_ROSE: Handle<Image> = uuid_handle!("5f0f6f0c-3f0e-4d52-8f3a-6d3c1a7b9e24");

/// The specimen rose's side, in pixels.
const SPECIMEN_ROSE_PX: u16 = 160;

/// The two forms of the window.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompassForm {
    /// Every button, and the rose with its letters.
    Full,
    /// The rose, the 1° steps and the facing.
    Mini,
}

impl CompassForm {
    /// The floater this form is.
    #[must_use]
    pub const fn floater_id(self) -> &'static str {
        match self {
            Self::Full => COMPASS_FLOATER_ID,
            Self::Mini => COMPASS_MINI_FLOATER_ID,
        }
    }

    /// The other form.
    const fn other(self) -> Self {
        match self {
            Self::Full => Self::Mini,
            Self::Mini => Self::Full,
        }
    }

    /// The form the user last chose.
    #[must_use]
    pub fn chosen(settings: &ViewerSettings) -> Self {
        if settings
            .store()
            .get_bool(SETTING_ALIGN_MINI)
            .unwrap_or(false)
        {
            Self::Mini
        } else {
            Self::Full
        }
    }
}

/// Switch from `from` to the other form of the window.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
struct SwitchForm {
    /// The form being left.
    from: CompassForm,
}

/// A part of the rose the pointer can be on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RoseZone {
    /// The middle: face the nearest avatar.
    Centre,
    /// The ring's eighth round this compass bearing, in degrees.
    Point(f32),
}

impl RoseZone {
    /// The zone at `point` of the unit disc (`x` east, `y` north), or `None`
    /// outside it.
    fn at(point: Vec2) -> Option<Self> {
        let distance = point.length();
        if distance > 1.0 {
            None
        } else if distance < CENTRE_PART {
            Some(Self::Centre)
        } else {
            Some(Self::Point(nearest_point(
                point.x.atan2(point.y).to_degrees(),
            )))
        }
    }

    /// What a click on it asks for.
    const fn request(self) -> AlignAvatar {
        match self {
            Self::Centre => AlignAvatar::FaceNearest,
            Self::Point(bearing) => AlignAvatar::Bearing(bearing),
        }
    }
}

/// What a rose picture shows; it is repainted when this changes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RoseView {
    /// The picture's side, in pixels.
    side: u16,
    /// Pixels per logical px, which the line widths scale with.
    scale: f32,
    /// The heading's bearing in degrees, once it is known.
    bearing: Option<f32>,
    /// The zone under the pointer.
    lit: Option<RoseZone>,
    /// Whether the intercardinal arms are left out.
    compact: bool,
}

/// The rose picture's node.
#[derive(Component, Debug, Default)]
struct Rose {
    /// The zone under the pointer.
    lit: Option<RoseZone>,
    /// What the picture was last painted as.
    painted: Option<RoseView>,
}

/// The square the rose and its letters are laid out in, sized by the area
/// around it.
#[derive(Component, Debug, Clone, Copy)]
struct RoseSquare;

/// The bearing's text, and the rose it is read beside.
#[derive(Component, Debug, Clone, Copy)]
struct BearingText {
    /// The rose, which hides the text when it is small.
    rose: Entity,
}

// ---------------------------------------------------------------------------
// The picture.
// ---------------------------------------------------------------------------

/// A colour being painted: straight-alpha sRGB.
type Paint = [f32; 4];

/// `over` painted onto `under`, covering `coverage` of the pixel.
fn blend(under: Paint, over: Paint, coverage: f32) -> Paint {
    let [over_red, over_green, over_blue, over_alpha] = over;
    let [under_red, under_green, under_blue, under_alpha] = under;
    let alpha = over_alpha * coverage.clamp(0.0, 1.0);
    let kept = under_alpha * (1.0 - alpha);
    let total = alpha + kept;
    if total <= 0.0 {
        return under;
    }
    let mix = |over: f32, under: f32| (over * alpha + under * kept) / total;
    [
        mix(over_red, under_red),
        mix(over_green, under_green),
        mix(over_blue, under_blue),
        total,
    ]
}

/// How much of the pixel at `point` a filled triangle covers, corners in
/// either winding.
fn triangle_coverage(point: Vec2, corners: [Vec2; 3]) -> f32 {
    let [first, second, third] = corners;
    // The distance of `point` to the left of the line `from` → `to`.
    let left_of = |from: Vec2, to: Vec2| {
        let (along_x, along_y) = (to.x - from.x, to.y - from.y);
        let length = along_x.hypot(along_y).max(f32::EPSILON);
        (along_x * (point.y - from.y) - along_y * (point.x - from.x)) / length
    };
    let winding =
        (second.x - first.x) * (third.y - first.y) - (second.y - first.y) * (third.x - first.x);
    let sign = if winding < 0.0 { -1.0 } else { 1.0 };
    let inside = (sign * left_of(first, second))
        .min(sign * left_of(second, third))
        .min(sign * left_of(third, first));
    (inside + 0.5).clamp(0.0, 1.0)
}

/// How much of the pixel `distance` from the centre a circle's outline of
/// `radius` and `width` covers.
fn ring_coverage(distance: f32, radius: f32, width: f32) -> f32 {
    (width / 2.0 - (distance - radius).abs() + 0.5).clamp(0.0, 1.0)
}

/// The point `radius` out from the centre at `bearing` degrees.
fn at_bearing(bearing: f32, radius: f32) -> Vec2 {
    let (sin, cos) = bearing.to_radians().sin_cos();
    Vec2::new(sin * radius, cos * radius)
}

/// An arm of the rose, or the needle: from a base `half_width` to either side of
/// the centre to a tip `reach` out at `bearing`.
fn arm(bearing: f32, reach: f32, half_width: f32) -> [Vec2; 3] {
    [
        at_bearing(bearing, reach),
        at_bearing(bearing - 90.0, half_width),
        at_bearing(bearing + 90.0, half_width),
    ]
}

/// A filled triangle's corners.
type Triangle = [Vec2; 3];

/// The shapes painted over the rose's ground.
struct RoseShapes {
    /// The arms, in painting order: north red, south white, the others grey.
    arms: Vec<(Triangle, Paint)>,
    /// The needle, once the heading is known.
    needle: Option<Triangle>,
}

/// The shapes of a rose of `radius` pixels.
fn rose_shapes(view: &RoseView, radius: f32) -> RoseShapes {
    let tip = radius - 4.0 * view.scale;
    let mut arms: Vec<(Triangle, Paint)> = [
        (0.0, [0.85, 0.15, 0.15, 1.0]),
        (180.0, [0.85, 0.85, 0.85, 1.0]),
        (90.0, [0.65, 0.65, 0.65, 1.0]),
        (270.0, [0.65, 0.65, 0.65, 1.0]),
    ]
    .into_iter()
    .map(|(bearing, paint)| (arm(bearing, tip, radius * 0.245), paint))
    .collect();
    if !view.compact {
        arms.extend([45.0, 135.0, 225.0, 315.0].into_iter().map(|bearing| {
            (
                arm(bearing, radius * 0.62, radius * 0.10),
                [0.55, 0.55, 0.55, 1.0],
            )
        }));
    }
    let needle = view
        .bearing
        .map(|bearing| arm(bearing, tip * 0.88, 4.0 * view.scale));
    RoseShapes { arms, needle }
}

/// Paint the rose: RGBA rows, top (north) first.
fn paint_rose(view: &RoseView) -> Vec<u8> {
    let side = f32::from(view.side);
    let half = side / 2.0;
    let radius = (half - 1.0).max(1.0);
    let line = view.scale.max(1.0);
    let dot = 5.0 * view.scale;
    let RoseShapes { arms, needle } = rose_shapes(view, radius);
    let pixels = usize::from(view.side).saturating_mul(usize::from(view.side));
    let mut data = Vec::with_capacity(pixels.saturating_mul(4));
    for down in 0..view.side {
        for across in 0..view.side {
            let point = Vec2::new(f32::from(across) + 0.5 - half, half - f32::from(down) - 0.5);
            let distance = point.length();
            if distance > radius + 1.0 {
                data.extend_from_slice(&[0; 4]);
                continue;
            }
            let bearing = point.x.atan2(point.y).to_degrees();
            let mut paint = blend([0.0; 4], [0.08, 0.08, 0.10, 0.90], radius - distance + 0.5);
            paint = blend(
                paint,
                [0.25, 0.25, 0.25, 1.0],
                ring_coverage(distance, radius * 0.5, line),
            );
            // The ticks: short lines inward from the rim at the eight points.
            let point_bearing = nearest_point(bearing);
            let off_axis = distance * (bearing - point_bearing).to_radians().sin();
            if distance > radius - 7.0 * view.scale {
                paint = blend(
                    paint,
                    [0.35, 0.35, 0.35, 1.0],
                    ring_coverage(off_axis.abs(), 0.0, line),
                );
            }
            paint = blend(
                paint,
                [0.45, 0.45, 0.45, 1.0],
                ring_coverage(distance, radius - line / 2.0, line),
            );
            match (
                view.lit,
                RoseZone::at(Vec2::new(point.x / radius, point.y / radius)),
            ) {
                (Some(RoseZone::Centre), Some(RoseZone::Centre)) => {
                    paint = blend(paint, [1.0, 1.0, 1.0, 0.18], 1.0);
                }
                (Some(RoseZone::Point(lit)), Some(RoseZone::Point(here)))
                    if (lit - here).abs() < 1.0 =>
                {
                    paint = blend(paint, [1.0, 1.0, 1.0, 0.13], 1.0);
                }
                _unlit => {}
            }
            for (corners, colour) in &arms {
                paint = blend(paint, *colour, triangle_coverage(point, *corners));
            }
            paint = blend(paint, [0.20, 0.20, 0.20, 1.0], dot - distance + 0.5);
            paint = blend(
                paint,
                [0.50, 0.50, 0.50, 1.0],
                ring_coverage(distance, dot, line),
            );
            if let Some(corners) = needle {
                paint = blend(
                    paint,
                    [1.0, 0.85, 0.0, 0.95],
                    triangle_coverage(point, corners),
                );
            }
            let [red, green, blue, alpha] = paint;
            data.extend_from_slice(&Srgba::new(red, green, blue, alpha).to_u8_array());
        }
    }
    data
}

/// `view` painted into a picture.
fn rose_image(view: &RoseView) -> Image {
    Image::new(
        Extent3d {
            width: u32::from(view.side),
            height: u32::from(view.side),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        paint_rose(view),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    )
}

/// A bearing as the window writes it: three digits and a degree sign.
fn bearing_text(bearing: f32) -> String {
    let whole = bearing.round();
    let whole = if whole >= 360.0 { 0.0 } else { whole };
    format!("{whole:03.0}\u{b0}")
}

// ---------------------------------------------------------------------------
// The windows.
// ---------------------------------------------------------------------------

/// The full form's [`FloaterSpec`] (`floater_avatar_align.xml`: 230 × 379).
#[must_use]
pub fn compass_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: COMPASS_FLOATER_ID,
        title: "Compass".to_owned(),
        position: Vec2::new(360.0, 140.0),
        default_size: Some(Vec2::new(236.0, 366.0)),
        min_size: Some(Vec2::new(236.0, 300.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// The small form's [`FloaterSpec`]. Wider than the reference's 74 × 98, whose
/// buttons are icons and whose window has no title bar.
#[must_use]
pub fn compass_mini_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: COMPASS_MINI_FLOATER_ID,
        title: "Compass".to_owned(),
        position: Vec2::new(360.0, 140.0),
        default_size: Some(Vec2::new(170.0, 150.0)),
        min_size: Some(Vec2::new(170.0, 130.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// Register the windows and what keeps them current.
pub(super) fn build(app: &mut App) {
    app.add_message::<SwitchForm>()
        .add_systems(
            Startup,
            spawn_compass_floaters.after(UiScaffoldSystems::SpawnRoot),
        )
        .add_systems(
            Update,
            (switch_form, size_roses, repaint_roses, write_bearings).chain(),
        );
}

/// Startup: both windows' chrome; each one's content is built on its first
/// open.
fn spawn_compass_floaters(mut commands: Commands, root: Res<UiRoot>) {
    let full = spawn_floater(&mut commands, root.0, compass_floater_spec());
    let build_full = commands.register_system(build_full_content);
    let mini = spawn_floater(&mut commands, root.0, compass_mini_floater_spec());
    let build_mini = commands.register_system(build_mini_content);
    for (handle, builder) in [(full, build_full), (mini, build_mini)] {
        commands
            .entity(handle.title_text)
            .insert(Translated::new("avatar-align-title"));
        commands
            .entity(handle.root)
            .insert(DeferredFloaterContent { builder, handle });
    }
}

/// First open of the full form.
fn build_full_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let _rose = spawn_compass_content(
        &mut commands,
        handle.content,
        CompassForm::Full,
        FONT_SIZE,
        None,
    );
}

/// First open of the small form.
fn build_mini_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let _rose = spawn_compass_content(
        &mut commands,
        handle.content,
        CompassForm::Mini,
        FONT_SIZE,
        None,
    );
}

/// A button of the window: what it asks for, its label and the tooltip-length
/// name it is read aloud by.
struct AlignButton {
    /// What a press asks for.
    request: AlignAvatar,
    /// The Fluent key of its label.
    label: &'static str,
    /// The Fluent key of its accessible name, where the label says too little.
    name: Option<&'static str>,
}

/// A step button.
const fn step(degrees: f32, label: &'static str, name: &'static str) -> AlignButton {
    AlignButton {
        request: AlignAvatar::Turn(degrees),
        label,
        name: Some(name),
    }
}

/// The 1° step to the left, on both forms.
const LEFT_1: AlignButton = step(-1.0, "avatar-align-left-1", "avatar-align-left-1-name");
/// The 1° step to the right, on both forms.
const RIGHT_1: AlignButton = step(1.0, "avatar-align-right-1", "avatar-align-right-1-name");

/// The full form's rows of buttons under the rose, top to bottom.
const FULL_ROWS: [&[AlignButton]; 4] = [
    &[
        step(-10.0, "avatar-align-left-10", "avatar-align-left-10-name"),
        LEFT_1,
        RIGHT_1,
        step(10.0, "avatar-align-right-10", "avatar-align-right-10-name"),
    ],
    &[
        step(-90.0, "avatar-align-left-90", "avatar-align-left-90-name"),
        step(-45.0, "avatar-align-left-45", "avatar-align-left-45-name"),
        step(45.0, "avatar-align-right-45", "avatar-align-right-45-name"),
        step(90.0, "avatar-align-right-90", "avatar-align-right-90-name"),
    ],
    &[AlignButton {
        request: AlignAvatar::NearestPoint,
        label: "avatar-align-nearest-cardinal",
        name: None,
    }],
    &[AlignButton {
        request: AlignAvatar::FaceNearest,
        label: "avatar-align-face-nearest",
        name: None,
    }],
];

/// The small form's buttons, over the rose.
const MINI_ROW: [AlignButton; 3] = [
    LEFT_1,
    RIGHT_1,
    AlignButton {
        request: AlignAvatar::FaceNearest,
        label: "avatar-align-face-short",
        name: Some("avatar-align-face-nearest"),
    },
];

/// Spawn a row of `buttons`, sharing its width; labels too long for one line
/// wrap onto more, and the rose gives up the height.
fn spawn_button_row(
    commands: &mut Commands,
    parent: Entity,
    buttons: &[AlignButton],
    font_size: f32,
    next_tab: &mut i32,
) -> Entity {
    let strip = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(3.0),
                ..row(Val::Px(3.0))
            },
            Name::new("avatar-align:row"),
            ChildOf(parent),
        ))
        .id();
    for button in buttons {
        let mut spec = ButtonSpec::flat(
            UiLabel::key(button.label),
            format!("{}:button", button.label),
        )
        .tab_from(next_tab)
        .padding(4.0, 3.0)
        .font_size(font_size)
        .layout(|node| node.flex_grow = 1.0);
        if let Some(name) = button.name {
            spec = spec.name_key(name);
        }
        let entity =
            ui_spawn::spawn_button(commands, strip, spec.kind(ui_spawn::ButtonKind::Headless))
                .button;
        let request = button.request;
        commands.entity(entity).observe(
            move |_activate: On<bevy::ui_widgets::Activate>,
                  requests: Option<MessageWriter<AlignAvatar>>| {
                if let Some(mut requests) = requests {
                    requests.write(request);
                }
            },
        );
    }
    strip
}

/// Spawn the button that switches from `form` to the other one.
fn spawn_form_button(
    commands: &mut Commands,
    parent: Entity,
    form: CompassForm,
    font_size: f32,
    next_tab: &mut i32,
) {
    let (label, name) = match form {
        CompassForm::Full => ("avatar-align-mini", "avatar-align-mini-name"),
        CompassForm::Mini => ("avatar-align-full", "avatar-align-full-name"),
    };
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::flat(UiLabel::key(label), format!("{label}:button"))
            .kind(ui_spawn::ButtonKind::Headless)
            .tab_from(next_tab)
            .padding(4.0, 3.0)
            .font_size(font_size)
            .name_key(name)
            .layout(|node| node.align_self = AlignSelf::FlexEnd),
    )
    .button;
    commands.entity(button).observe(
        move |_activate: On<bevy::ui_widgets::Activate>,
              switches: Option<MessageWriter<SwitchForm>>| {
            if let Some(mut switches) = switches {
                switches.write(SwitchForm { from: form });
            }
        },
    );
}

/// Build one form of the window into `parent`, returning the rose's node.
/// `specimen` is the picture a specimen shows; the live window's is painted by
/// [`repaint_roses`].
fn spawn_compass_content(
    commands: &mut Commands,
    parent: Entity,
    form: CompassForm,
    font_size: f32,
    specimen: Option<Handle<Image>>,
) -> Entity {
    let mut next_tab = 0;
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(4.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("avatar-align:content"),
            ChildOf(parent),
        ))
        .id();
    match form {
        CompassForm::Full => {
            spawn_form_button(commands, body, form, font_size, &mut next_tab);
        }
        CompassForm::Mini => {
            let strip = spawn_button_row(commands, body, &MINI_ROW, font_size, &mut next_tab);
            spawn_form_button(commands, strip, form, font_size, &mut next_tab);
        }
    }

    // The rose takes what the buttons leave.
    let area = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Name::new("avatar-align:area"),
            ChildOf(body),
        ))
        .id();
    let rose = spawn_rose(commands, area, form, specimen);
    commands.spawn((
        Text::new(String::new()),
        UiFont::Sans.at(font_size),
        text_role(SkinPalette::FALLBACK.text_primary),
        TextLayout {
            justify: Justify::Center,
            linebreak: LineBreak::NoWrap,
        },
        Node {
            flex_shrink: 0.0,
            align_self: AlignSelf::Center,
            ..default()
        },
        BearingText { rose },
        Name::new("avatar-align:bearing"),
        ChildOf(body),
    ));

    if form == CompassForm::Full {
        for buttons in FULL_ROWS {
            let _strip = spawn_button_row(commands, body, buttons, font_size, &mut next_tab);
        }
    }
    rose
}

/// Spawn the square with the rose in it, and round the full form's its letters.
fn spawn_rose(
    commands: &mut Commands,
    area: Entity,
    form: CompassForm,
    specimen: Option<Handle<Image>>,
) -> Entity {
    let (side, margin) = match form {
        CompassForm::Full => (190.0, LETTER_MARGIN),
        CompassForm::Mini => (84.0, 0.0),
    };
    let square = commands
        .spawn((
            Node {
                width: Val::Px(side),
                height: Val::Px(side),
                // Never past the area, also before `size_roses` has fitted it.
                max_width: Val::Percent(100.0),
                max_height: Val::Percent(100.0),
                flex_shrink: 0.0,
                ..default()
            },
            RoseSquare,
            Name::new("avatar-align:square"),
            ChildOf(area),
        ))
        .id();
    let rose = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(margin),
                right: Val::Px(margin),
                top: Val::Px(margin),
                bottom: Val::Px(margin),
                ..default()
            },
            ImageNode {
                // Nothing is drawn before the first paint, rather than the
                // default image's white square.
                color: if specimen.is_some() {
                    Color::WHITE
                } else {
                    Color::NONE
                },
                image: specimen.unwrap_or_default(),
                image_mode: NodeImageMode::Stretch,
                ..default()
            },
            RelativeCursorPosition::default(),
            Pickable::default(),
            Rose::default(),
            // Pointer only: the buttons round it do the same from the keyboard.
            Semantic::new(Role::Group).name_key("avatar-align-rose"),
            Name::new("avatar-align:rose"),
            ChildOf(square),
        ))
        .observe(on_rose_press)
        .observe(on_rose_move)
        .observe(on_rose_out)
        .id();
    if form == CompassForm::Full {
        spawn_letters(commands, square);
    }
    rose
}

/// The four compass letters, each against its side of the square. Placed by
/// physical insets, so a right-to-left layout does not swap east and west.
fn spawn_letters(commands: &mut Commands, square: Entity) {
    let zero = Val::Px(0.0);
    let edge = Node {
        position_type: PositionType::Absolute,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..default()
    };
    for (key, node) in [
        (
            "avatar-align-north",
            Node {
                left: zero,
                right: zero,
                top: zero,
                ..edge.clone()
            },
        ),
        (
            "avatar-align-south",
            Node {
                left: zero,
                right: zero,
                bottom: zero,
                ..edge.clone()
            },
        ),
        (
            "avatar-align-east",
            Node {
                right: zero,
                top: zero,
                bottom: zero,
                ..edge.clone()
            },
        ),
        (
            "avatar-align-west",
            Node {
                left: zero,
                top: zero,
                bottom: zero,
                ..edge
            },
        ),
    ] {
        let holder = commands
            .spawn((
                node,
                Pickable::IGNORE,
                Name::new(format!("{key}:letter")),
                ChildOf(square),
            ))
            .id();
        commands.spawn((
            Text::new(String::new()),
            Translated::new(key),
            UiFont::Sans.at(LETTER_FONT_SIZE),
            text_role(SkinPalette::FALLBACK.text_primary),
            TextSizedByGraphic {
                reason: "a compass letter stands in the margin round the rose",
            },
            Pickable::IGNORE,
            ChildOf(holder),
        ));
    }
}

/// The zone of the rose the pointer is on.
fn pointed_zone(node: &ComputedNode, cursor: &RelativeCursorPosition) -> Option<RoseZone> {
    let normalized = cursor.normalized?;
    let size = node.size();
    let radius = size.min_element() / 2.0;
    (radius > 0.0)
        .then(|| {
            RoseZone::at(Vec2::new(
                normalized.x * size.x / radius,
                -normalized.y * size.y / radius,
            ))
        })
        .flatten()
}

/// A press on the rose turns the avatar as the zone under it says.
fn on_rose_press(
    mut press: On<PointerPress>,
    roses: Query<(&ComputedNode, &RelativeCursorPosition), With<Rose>>,
    requests: Option<MessageWriter<AlignAvatar>>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok((node, cursor)) = roses.get(press.entity) else {
        return;
    };
    let zone = pointed_zone(node, cursor);
    debug!("compass: the rose was pressed at {cursor:?}, in {zone:?}");
    let Some(zone) = zone else {
        return;
    };
    press.propagate(false);
    if let Some(mut requests) = requests {
        requests.write(zone.request());
    }
}

/// The zone under the pointer lights up.
fn on_rose_move(
    event: On<PointerMove>,
    mut roses: Query<(&ComputedNode, &RelativeCursorPosition, &mut Rose)>,
) {
    if let Ok((node, cursor, mut rose)) = roses.get_mut(event.entity) {
        let lit = pointed_zone(node, cursor);
        if rose.lit != lit {
            rose.lit = lit;
        }
    }
}

/// Nothing is lit once the pointer is gone.
fn on_rose_out(event: On<PointerOut>, mut roses: Query<&mut Rose>) {
    if let Ok(mut rose) = roses.get_mut(event.entity)
        && rose.lit.is_some()
    {
        rose.lit = None;
    }
}

// ---------------------------------------------------------------------------
// Keeping the windows current.
// ---------------------------------------------------------------------------

/// Where the form switched to opens, given the one it replaces: against the
/// same side and the same top or bottom of the screen, whichever the old window
/// was nearer (`repositionOnToggle`).
fn switched_position(position: Vec2, old_size: Vec2, new_size: Vec2, screen: Vec2) -> Vec2 {
    let along = |start: f32, old: f32, new: f32, length: f32| {
        if start + old / 2.0 < length / 2.0 {
            start
        } else {
            start + old - new
        }
    };
    Vec2::new(
        along(position.x, old_size.x, new_size.x, screen.x),
        along(position.y, old_size.y, new_size.y, screen.y),
    )
}

/// Replace the form shown with the other one, in its place, and remember the
/// choice.
fn switch_form(
    mut switches: MessageReader<SwitchForm>,
    settings: Option<ResMut<ViewerSettings>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut floaters: Query<(&mut Floater, &mut UiPanelShown, &ComputedNode)>,
) {
    let Some(from) = switches.read().last().map(|switch| switch.from) else {
        return;
    };
    let to = from.other();
    if let Some(mut settings) = settings {
        settings.set(
            Scope::Global,
            SETTING_ALIGN_MINI,
            SettingValue::Bool(to == CompassForm::Mini),
        );
        settings.save_async();
    }
    let mut left = None;
    for (floater, mut shown, node) in &mut floaters {
        if floater.id == from.floater_id() {
            shown.0 = false;
            let scale = node.inverse_scale_factor();
            let size = node.size();
            left = Some((
                floater.geometry(),
                Vec2::new(size.x * scale, size.y * scale),
            ));
        }
    }
    for (mut floater, mut shown, _node) in &mut floaters {
        if floater.id != to.floater_id() {
            continue;
        }
        shown.0 = true;
        let (Some((old, old_size)), Ok(window)) = (left, windows.single()) else {
            continue;
        };
        // The chrome round the content is the same on both, so the windows
        // differ by what their contents do.
        let old_content = old.content_size.unwrap_or_default();
        let new_content = floater.geometry().content_size.unwrap_or(old_content);
        let new_size = Vec2::new(
            old_size.x + new_content.x - old_content.x,
            old_size.y + new_content.y - old_content.y,
        );
        floater.set_position(switched_position(
            old.position,
            old_size,
            new_size,
            Vec2::new(window.width(), window.height()),
        ));
    }
}

/// Keep each rose's square as large as fits the area the window gives it.
fn size_roses(
    areas: Query<&ComputedNode>,
    mut squares: Query<(&ChildOf, &mut Node), With<RoseSquare>>,
) {
    for (parent, mut node) in &mut squares {
        let Ok(area) = areas.get(parent.parent()) else {
            continue;
        };
        let side = (area.size().min_element() * area.inverse_scale_factor()).floor();
        // A window that is closed has no size to fit.
        if side <= 0.0 {
            continue;
        }
        let side = Val::Px(side);
        if node.width != side || node.height != side {
            node.width = side;
            node.height = side;
        }
    }
}

/// Repaint each rose whose size, heading or lit zone changed.
fn repaint_roses(
    controls: Option<Res<AvatarControls>>,
    images: Option<ResMut<Assets<Image>>>,
    mut roses: Query<(&ComputedNode, &mut Rose, &mut ImageNode)>,
) {
    let Some(mut images) = images else {
        return;
    };
    let bearing = held_bearing(controls.as_deref());
    for (node, mut rose, mut picture) in &mut roses {
        let size = node.size().min_element().round();
        let Ok(side) = u16::try_from(Vec2::splat(size).as_uvec2().x) else {
            continue;
        };
        if side == 0 {
            continue;
        }
        let view = RoseView {
            side,
            scale: node.inverse_scale_factor().max(f32::EPSILON).recip(),
            // Half a degree is less than the needle's own width.
            bearing: bearing.map(|bearing| (bearing * 2.0).round() / 2.0),
            lit: rose.lit,
            compact: is_compact(node),
        };
        if rose.painted == Some(view) {
            continue;
        }
        let same_size = rose.painted.is_some_and(|painted| painted.side == side);
        rose.painted = Some(view);
        if same_size && let Some(mut image) = images.get_mut(picture.image.id()) {
            image.data = Some(paint_rose(&view));
        } else {
            picture.image = images.add(rose_image(&view));
            picture.color = Color::WHITE;
        }
    }
}

/// The bearing the own avatar holds, once it is known.
fn held_bearing(controls: Option<&AvatarControls>) -> Option<f32> {
    controls?.held_heading().map(bearing_of_yaw)
}

/// Whether a rose is too small for its details.
fn is_compact(node: &ComputedNode) -> bool {
    node.size().min_element() * node.inverse_scale_factor() < COMPACT_BELOW
}

/// Write the bearing under each rose; a small rose has none.
fn write_bearings(
    controls: Option<Res<AvatarControls>>,
    roses: Query<&ComputedNode, With<Rose>>,
    mut texts: Query<(&BearingText, &mut Text)>,
) {
    let bearing = held_bearing(controls.as_deref());
    for (beside, mut text) in &mut texts {
        let Ok(rose) = roses.get(beside.rose) else {
            continue;
        };
        if rose.is_empty() {
            continue;
        }
        let wanted = bearing
            .filter(|_bearing| !is_compact(rose))
            .map(bearing_text)
            .unwrap_or_default();
        if text.0 != wanted {
            text.0 = wanted;
        }
    }
}

// ---------------------------------------------------------------------------
// Specimens.
// ---------------------------------------------------------------------------

/// The full form as the gallery shows it: facing a little east of north.
pub fn spawn_compass_specimen(commands: &mut Commands, parent: Entity, cx: ElementCx) -> Entity {
    spawn_specimen(commands, parent, CompassForm::Full, cx)
}

/// The small form as the gallery shows it.
pub fn spawn_compass_mini_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    spawn_specimen(commands, parent, CompassForm::Mini, cx)
}

/// Either form, its rose painted once from a sample heading.
fn spawn_specimen(
    commands: &mut Commands,
    parent: Entity,
    form: CompassForm,
    cx: ElementCx,
) -> Entity {
    let _rose = spawn_compass_content(commands, parent, form, cx.font_size, Some(SPECIMEN_ROSE));
    commands.queue(|world: &mut World| {
        // The headless layout harness draws nothing and has no image store.
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            return;
        };
        let image = rose_image(&RoseView {
            side: SPECIMEN_ROSE_PX,
            scale: 1.0,
            bearing: Some(30.0),
            lit: None,
            compact: false,
        });
        if let Err(error) = images.insert(SPECIMEN_ROSE.id(), image) {
            warn!("compass specimen: the sample rose was not installed: {error}");
        }
    });
    parent
}

#[cfg(test)]
mod tests {
    use super::{
        AlignAvatar, RoseView, RoseZone, bearing_text, paint_rose, switched_position,
        triangle_coverage,
    };
    use bevy::math::Vec2;
    use pretty_assertions::assert_eq;

    /// The error a missing pixel fails a test with.
    type TestError = Box<dyn core::error::Error>;

    /// The rose's middle faces the nearest avatar, its ring turns to the
    /// nearest of the eight points, and outside it is nothing.
    #[test]
    fn the_rose_is_read_as_a_compass() {
        assert_eq!(RoseZone::at(Vec2::new(0.1, 0.1)), Some(RoseZone::Centre));
        assert_eq!(
            RoseZone::at(Vec2::new(0.0, 0.8)).map(RoseZone::request),
            Some(AlignAvatar::Bearing(0.0))
        );
        assert_eq!(
            RoseZone::at(Vec2::new(0.8, 0.05)).map(RoseZone::request),
            Some(AlignAvatar::Bearing(90.0))
        );
        assert_eq!(
            RoseZone::at(Vec2::new(-0.5, -0.5)).map(RoseZone::request),
            Some(AlignAvatar::Bearing(225.0))
        );
        assert_eq!(RoseZone::at(Vec2::new(0.8, 0.8)), None);
    }

    /// The pixel `across` and `down` of a painted `view`.
    fn pixel(data: &[u8], side: u16, across: u16, down: u16) -> Result<[u8; 4], TestError> {
        let index = usize::from(down)
            .saturating_mul(usize::from(side))
            .saturating_add(usize::from(across));
        let (pixels, _rest) = data.as_chunks::<4>();
        Ok(*pixels.get(index).ok_or("no such pixel")?)
    }

    /// The north arm is red and at the top, the corners are clear, and the
    /// yellow needle points where the avatar faces.
    #[test]
    fn the_rose_is_painted_north_up() -> Result<(), TestError> {
        let view = RoseView {
            side: 101,
            scale: 1.0,
            bearing: Some(90.0),
            lit: None,
            compact: false,
        };
        let data = paint_rose(&view);
        let [red, green, _blue, alpha] = pixel(&data, view.side, 50, 20)?;
        assert!(red > 200 && green < 60 && alpha == 255, "the north arm");
        let [_red, _green, _blue, corner] = pixel(&data, view.side, 0, 0)?;
        assert_eq!(corner, 0, "a corner");
        let [red, green, blue, _alpha] = pixel(&data, view.side, 75, 50)?;
        assert!(red > 240 && green > 200 && blue < 40, "the needle, east");
        let [_red, _green, blue, _alpha] = pixel(&data, view.side, 25, 50)?;
        assert!(blue > 150, "the west arm, without a needle");
        Ok(())
    }

    /// Only the eighth under the pointer lights up.
    #[test]
    fn the_pointed_eighth_lights_up() -> Result<(), TestError> {
        let resting = RoseView {
            side: 101,
            scale: 1.0,
            bearing: None,
            lit: None,
            compact: true,
        };
        let lit = RoseView {
            lit: Some(RoseZone::Point(45.0)),
            ..resting
        };
        let (before, after) = (paint_rose(&resting), paint_rose(&lit));
        assert!(
            pixel(&after, 101, 75, 25)? > pixel(&before, 101, 75, 25)?,
            "north-east"
        );
        assert_eq!(
            pixel(&after, 101, 25, 75)?,
            pixel(&before, 101, 25, 75)?,
            "south-west"
        );
        Ok(())
    }

    /// A triangle covers its inside whichever way round its corners go.
    #[test]
    fn a_triangle_covers_its_inside_in_either_winding() {
        let corners = [
            Vec2::new(0.0, 10.0),
            Vec2::new(-10.0, -10.0),
            Vec2::new(10.0, -10.0),
        ];
        let [first, second, third] = corners;
        for corners in [corners, [first, third, second]] {
            assert!(triangle_coverage(Vec2::ZERO, corners) > 0.99);
            assert!(triangle_coverage(Vec2::new(20.0, 0.0), corners) < 0.01);
        }
    }

    /// Three digits, and a heading just short of north reads as north.
    #[test]
    fn a_bearing_is_three_digits() {
        assert_eq!(bearing_text(7.4), "007\u{b0}");
        assert_eq!(bearing_text(359.8), "000\u{b0}");
    }

    /// The other form keeps the side of the screen the window was on.
    #[test]
    fn the_other_form_opens_against_the_same_corner() {
        let (old, new) = (Vec2::new(240.0, 400.0), Vec2::new(180.0, 180.0));
        let screen = Vec2::new(1000.0, 800.0);
        assert_eq!(
            switched_position(Vec2::new(10.0, 20.0), old, new, screen),
            Vec2::new(10.0, 20.0)
        );
        assert_eq!(
            switched_position(Vec2::new(700.0, 390.0), old, new, screen),
            Vec2::new(760.0, 610.0)
        );
    }
}
