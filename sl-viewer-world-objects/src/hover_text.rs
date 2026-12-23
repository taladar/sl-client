//! Object **floating text** (`llSetText`) — the world-anchored text a script
//! sets over a prim (vendors, rental boxes, scripted signs, HUD readouts).
//!
//! This reuses the world-space text billboard the avatar name tags render
//! through ([`crate::name_tag_billboard`]): the same `TagText` layout, glyph
//! atlas and camera-facing constant-on-screen-size mesh, styled with
//! `WorldTextStyle::HOVER_TEXT` (no chat-bubble backdrop, no 25 px screen
//! lift, and a shorter `LLHUDText` fade sampled from `HoverTextMaterials`).
//!
//! The reference-faithful bits (`LLViewerObject::updateText`,
//! `LLHUDText::renderText`):
//!
//! - **Vertical anchor** — the text hangs off the object *centre* lifted by
//!   `0.6 × (full local Z scale)` in **world up**, never rotated by the prim
//!   (`up_offset.mV[2] = getScale().mV[VZ]*0.6f`). This exact offset matters:
//!   creators place `llSetText` precisely (text framed over a texture-only
//!   backdrop prim), so `HOVER_ANCHOR_SCALE_FACTOR` must match the reference.
//! - **Bottom-anchored** — the text block grows upward from the anchor
//!   (`ALIGN_VERT_TOP`); the shared mesh builder is bottom-anchored already, so
//!   passing `lift_px = 0` lands the block bottom on the anchor.
//! - **Colour + inverted alpha** — the wire alpha byte is transmitted inverted
//!   (`coloru.mV[3] = 255 - coloru.mV[3]`); a resulting alpha of 0 is the common
//!   "text set but invisible, revealed later by script" trick, so the entity is
//!   kept (drawn fully transparent) rather than dropped.
//! - **Empty text destroys the text object** — `llSetText("")` clears it, so an
//!   empty string despawns the billboard.
//! - **Fade + hard cap** — fades from `SETTING_HOVER_FADE_START` over
//!   `SETTING_HOVER_FADE_RANGE` (the reference's 8 m / 4 m), and never draws
//!   past `SETTING_PRIM_TEXT_MAX_DISTANCE` (`PrimTextMaxDrawDistance`, 64 m).
//!
//! Billboards are **top-level** entities (never children of the object), so the
//! object subtree's `Propagate(probe layers)` cannot leak a reflection-probe
//! layer onto them — the same rule the name tags follow. Their lifetime is a
//! Bevy **relationship**: `HoverText` on the billboard points at the object,
//! `HoverTextLabel` on the object points back, and `linked_spawn` despawns the
//! billboard with the object. `llSetText("")` — the object outliving its text —
//! is the one case a system still has to handle.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::text::TextBounds;
use sl_viewer_world_api::rlv::RlvHoverTextPlace;
use sl_viewer_world_api::rlv_display::RlvDisplayFilter;

use crate::name_tag_billboard::tag_render_layers;
use crate::name_tag_billboard::{
    HoverTextMaterials, NEUTRAL_MESH_TAG, NameTagMaterial, NameTagPixelSize, NameTagPullRadius,
    TagContent, TagLayout, TagLine, TagLineOverflow, TagLineSize, TagLineStyle, TagText,
    WorldTextOverlay, WorldTextStyle,
};
use crate::objects::{ObjectSlMotion, SceneObject};

/// The world-up lift of the text anchor as a fraction of the prim's full local
/// Z scale (`LLViewerObject::updateText`: `getScale().mV[VZ]*0.6f`). Applied in
/// world up regardless of the prim's rotation — 10 % of the height above the
/// top of an un-rotated bounding box.
pub(crate) const HOVER_ANCHOR_SCALE_FACTOR: f32 = 0.6;

/// The distance at which floating text starts to fade, metres — the reference's
/// `FSHudTextFadeDistance` / stock `LLHUDText::mFadeDistance` (8 m).
pub(crate) const DEFAULT_HOVER_FADE_START_METRES: f32 = 8.0;

/// Metres past the fade start at which floating text is fully gone — the
/// reference's `FSHudTextFadeRange` / stock `LLHUDText::mFadeRange` (4 m), so
/// text vanishes at 12 m.
pub(crate) const DEFAULT_HOVER_FADE_RANGE_METRES: f32 = 4.0;

/// The hard maximum draw distance for prim text, metres — the reference's
/// `PrimTextMaxDrawDistance` (64 m). Unlike name tags, floating text is never
/// drawn past this even when the fade range would keep it visible.
pub(crate) const DEFAULT_PRIM_TEXT_MAX_DISTANCE_METRES: f32 = 64.0;

/// The floating-text word-wrap width, logical px — the reference's
/// `HUD_TEXT_MAX_WIDTH_NO_BUBBLE` (1000 px): effectively "don't wrap unless
/// extremely long", unlike the name tag's 298 px chat-bubble wrap.
const HOVER_MAX_WIDTH_PX: f32 = 1000.0;

// The master toggle is bound by the preferences general tab, so the key lives
// in `sl-viewer-settings`; the default and the drawing stay here.
pub use sl_viewer_settings::keys::hover_text::SETTING_SHOW_HOVER_TEXT;

/// The floating-text fade-start distance, metres (a float setting).
pub(crate) const SETTING_HOVER_FADE_START: &str = "HoverTextFadeDistance";

/// The floating-text fade range, metres (a float setting).
pub(crate) const SETTING_HOVER_FADE_RANGE: &str = "HoverTextFadeRange";

/// The floating-text hard maximum draw distance, metres (a float setting).
pub(crate) const SETTING_PRIM_TEXT_MAX_DISTANCE: &str = "PrimTextMaxDrawDistance";

/// The settings section floating-text toggles live in.
const HOVER_TEXT_SECTION: &[&str] = &["hovertext"];

/// Register the floating-text settings.
pub fn register_settings(settings: &mut sl_viewer_settings::ViewerSettings) {
    settings.register_in(
        HOVER_TEXT_SECTION,
        SETTING_SHOW_HOVER_TEXT,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowHoverText",
    );
    settings.register_in(
        HOVER_TEXT_SECTION,
        SETTING_HOVER_FADE_START,
        sl_settings::SettingValue::F32(DEFAULT_HOVER_FADE_START_METRES),
        "setting-desc-HoverTextFadeDistance",
    );
    settings.register_in(
        HOVER_TEXT_SECTION,
        SETTING_HOVER_FADE_RANGE,
        sl_settings::SettingValue::F32(DEFAULT_HOVER_FADE_RANGE_METRES),
        "setting-desc-HoverTextFadeRange",
    );
    settings.register_in(
        HOVER_TEXT_SECTION,
        SETTING_PRIM_TEXT_MAX_DISTANCE,
        sl_settings::SettingValue::F32(DEFAULT_PRIM_TEXT_MAX_DISTANCE_METRES),
        "setting-desc-PrimTextMaxDrawDistance",
    );
}

/// The floating text an object currently carries, mirrored onto its object
/// entity from the decoded `Object` on every full / compressed update
/// (`crate::objects::apply_object`). Absent when the object has no text (an
/// `llSetText("")` clears it); a terse motion update never touches it.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectFloatingText {
    /// The object the text floats over, which `@showhovertext:<uuid>` names.
    pub(crate) object: sl_client_bevy::Uuid,
    /// The text (already trimmed of the trailing NUL by the decode).
    pub(crate) text: String,
    /// The RGBA colour, **as transmitted** — the alpha byte is inverted on the
    /// wire and un-inverted in [`Self::color`].
    pub(crate) raw_color: [u8; 4],
}

impl ObjectFloatingText {
    /// The display colour: the wire RGB with the alpha byte un-inverted
    /// (`255 - a`, `LLViewerObject::processUpdateMessage`).
    const fn color(&self) -> Color {
        let [r, g, b, a] = self.raw_color;
        Color::srgba_u8(r, g, b, 255_u8.saturating_sub(a))
    }

    /// The composed tag content: one line per `\r` / `\n`-separated source line,
    /// all in the object's colour at the name font tier (`getFontSansSerif`).
    #[cfg(test)]
    fn to_content(&self) -> TagContent {
        self.content_of(&self.text)
    }

    /// [`Self::to_content`] of `text` — the object's text as RLV lets it be
    /// drawn — or a content with no lines when RLV hides it.
    fn content_of(&self, text: &str) -> TagContent {
        let color = self.color();
        let lines: Vec<TagLine> = text
            .split(['\r', '\n'])
            .map(|line| TagLine {
                text: line.to_owned(),
                size: TagLineSize::Name,
                color,
                // `LLHUDText` wraps a long `llSetText` line; only a name tag cuts.
                overflow: TagLineOverflow::Wrap,
                style: TagLineStyle::Normal,
            })
            .collect();
        TagContent {
            lines,
            base_color: color,
            layout: TagLayout::Plain,
        }
    }
}

/// A world-space floating-text billboard, pointing back at the object entity it
/// floats over so [`follow_hover_text`] can track its world pose and Z scale.
///
/// The **source** half of the billboard↔object relationship: inserting it puts
/// [`HoverTextLabel`] on the object, so "which billboard does this object own?"
/// is a component on the object rather than an entry in a map the reap paths have
/// to keep in step.
#[derive(Component, Debug, Clone, Copy)]
#[relationship(relationship_target = HoverTextLabel)]
pub(crate) struct HoverText {
    /// The object entity this text labels.
    pub(crate) object: Entity,
}

/// The floating-text billboard an object currently owns — the **target** half of
/// [`HoverText`].
///
/// `linked_spawn` is what makes the object despawning enough: the billboard is a
/// top-level entity (see the module docs) so the hierarchy would not take it, and
/// the relationship does instead.
#[derive(Component, Debug)]
#[relationship_target(relationship = HoverText, linked_spawn)]
pub(crate) struct HoverTextLabel(Entity);

/// The renderer-side components of a floating-text billboard (mirrors
/// [`crate::name_tag_billboard::name_tag_render_bundle`], minus the name-tag
/// anti-overlap state — floating text is placed precisely and never nudged).
fn hover_text_render_bundle(pull_radius: f32) -> impl Bundle {
    (
        TagText::default(),
        TextLayout {
            justify: Justify::Center,
            linebreak: LineBreak::WordOrCharacter,
        },
        // The reference wraps floating text only at 1000 px (no chat bubble).
        TextBounds {
            width: Some(HOVER_MAX_WIDTH_PX),
            height: None,
        },
        WorldTextStyle::HOVER_TEXT,
        NameTagPullRadius(pull_radius),
        NameTagPixelSize::default(),
        // No anti-overlap solve runs over floating text, so the shader's
        // per-instance offset stays neutral (else it unpacks tag 0 as a huge
        // negative offset and draws off-screen).
        bevy::mesh::MeshTag::new(NEUTRAL_MESH_TAG),
        // An overlay, not world translucency: floating text on a prim under the
        // sea is drawn over the surface, as the reference's late text pass draws
        // it, rather than into the screen copy the surface refracts.
        WorldTextOverlay,
        Transform::default(),
        // Hidden until the first placement so it never flashes at the origin.
        Visibility::Hidden,
        bevy::camera::visibility::NoFrustumCulling,
        tag_render_layers(),
    )
}

/// The object's bounding radius, metres, from its Second Life scale — the
/// reference's `getVObjRadius()` camera pull so the prim cannot swallow its own
/// text.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "finite half-extent of a bounded prim scale; the glam operator is the readable form"
)]
fn object_pull_radius(scale: &sl_client_bevy::Vector) -> f32 {
    let half = Vec3::new(scale.x, scale.y, scale.z) * 0.5;
    half.length()
}

/// Spawn / update / drop floating-text billboards from the objects' mirrored
/// [`ObjectFloatingText`]: a changed text (re)composes the billboard's content
/// in place (spawning it on first sight), the compare-then-assign on
/// [`TagContent`] keeping the layout pipeline quiet when nothing shown changed.
///
/// The text is drawn as RLV's information hiding lets it be
/// ([`RlvDisplayFilter::hover_text`]): gone under `@showhovertext*`, and with
/// the location and the hidden names taken out under `@showloc`, `@shownames`
/// and `@shownearby`. When those restrictions change every text is composed
/// again, as the reference's `LLHUDText::refreshAllObjectText`.
pub(crate) fn sync_object_hover_text(
    mut commands: Commands,
    texts: Query<(
        Entity,
        Ref<ObjectFloatingText>,
        &ObjectSlMotion,
        Option<&HoverTextLabel>,
    )>,
    mut contents: Query<(&mut TagContent, &mut NameTagPullRadius), With<HoverText>>,
    rlv: RlvDisplayFilter,
    avatars: Option<Res<sl_viewer_world_api::AvatarState>>,
) {
    let recompose_all = rlv.is_changed();
    for (object, floating, motion, label) in &texts {
        if !recompose_all && !floating.is_changed() {
            continue;
        }
        // Floating text on a HUD is never mirrored here, so every text is a
        // world object's or a body attachment's.
        let shown = match avatars.as_deref() {
            Some(avatars) => rlv.hover_text(
                floating.object,
                RlvHoverTextPlace::World,
                &floating.text,
                avatars,
            ),
            None => rlv
                .rules()
                .can_show_hover_text(floating.object, RlvHoverTextPlace::World)
                .then(|| floating.text.clone()),
        };
        let content = shown.map_or_else(
            || TagContent {
                lines: Vec::new(),
                base_color: floating.color(),
                layout: TagLayout::Plain,
            },
            |text| floating.content_of(&text),
        );
        let pull_radius = object_pull_radius(&motion.scale);
        if let Some(label) = label {
            if let Ok((mut existing, mut radius)) = contents.get_mut(label.0) {
                if *existing != content {
                    *existing = content;
                }
                if (radius.0 - pull_radius).abs() > f32::EPSILON {
                    radius.0 = pull_radius;
                }
            }
        } else {
            // Inserting `HoverText` puts the matching `HoverTextLabel` on the object,
            // so the next frame's pass finds the billboard through the relationship.
            commands.spawn((
                hover_text_render_bundle(pull_radius),
                content,
                HoverText { object },
            ));
        }
    }
}

/// Reap the floating-text billboard of an object that lost its
/// [`ObjectFloatingText`] but is still there — a script clearing the text
/// (`llSetText("")`).
///
/// An object that *despawned* needs nothing here: `HoverText`'s relationship is
/// `linked_spawn`, so the billboard went with it.
pub(crate) fn despawn_removed_hover_text(
    mut commands: Commands,
    labels: Query<&HoverTextLabel>,
    mut removed: RemovedComponents<ObjectFloatingText>,
) {
    for object in removed.read() {
        if let Ok(label) = labels.get(object) {
            commands.entity(label.0).try_despawn();
        }
    }
}

/// The floating-text placement inputs resolved once per frame from the settings
/// store (or the reference defaults when a store key is missing / absent).
struct HoverTextPlacement {
    /// Whether floating text is shown at all.
    show: bool,
    /// The camera distance, metres, past which text is fully faded (fade start +
    /// range) — text beyond it stops rendering.
    fade_cutoff: f32,
    /// The hard maximum draw distance, metres.
    max_distance: f32,
}

impl HoverTextPlacement {
    /// Resolve the placement inputs from the settings (defaults when absent, so
    /// a bare headless test world runs shown at the reference distances).
    pub(crate) fn resolve(settings: Option<&sl_viewer_settings::ViewerSettings>) -> Self {
        let show = settings
            .and_then(|settings| settings.store().get_bool(SETTING_SHOW_HOVER_TEXT).ok())
            .unwrap_or(true);
        let fade_start = settings
            .and_then(|settings| settings.store().get_f32(SETTING_HOVER_FADE_START).ok())
            .unwrap_or(DEFAULT_HOVER_FADE_START_METRES);
        let fade_range = settings
            .and_then(|settings| settings.store().get_f32(SETTING_HOVER_FADE_RANGE).ok())
            .unwrap_or(DEFAULT_HOVER_FADE_RANGE_METRES);
        let max_distance = settings
            .and_then(|settings| {
                settings
                    .store()
                    .get_f32(SETTING_PRIM_TEXT_MAX_DISTANCE)
                    .ok()
            })
            .unwrap_or(DEFAULT_PRIM_TEXT_MAX_DISTANCE_METRES);
        Self {
            show,
            fade_cutoff: fade_start + fade_range,
            max_distance,
        }
    }

    /// The distance, metres, past which a billboard stops rendering: the nearer
    /// of the fade cutoff and the hard cap (the reference culls at either).
    const fn cull_distance(&self) -> f32 {
        self.fade_cutoff.min(self.max_distance)
    }
}

/// The world anchor point of an object's floating text: its centre lifted by
/// `HOVER_ANCHOR_SCALE_FACTOR` × the prim's Z scale, in **world up** (Bevy
/// +Y), never rotated by the prim — the reference's `up_offset`.
pub(crate) fn hover_text_anchor(object_world: &GlobalTransform, sl_scale_z: f32) -> Vec3 {
    let base = object_world.translation();
    Vec3::new(
        base.x,
        base.y + HOVER_ANCHOR_SCALE_FACTOR * sl_scale_z,
        base.z,
    )
}

/// Everything [`follow_hover_text`] reads about the object a billboard labels.
#[derive(Debug, SystemParam)]
pub(crate) struct HoverTextObjects<'w, 's> {
    /// Object world pose (for a linkset child this is the only correct world
    /// position) and its Second Life Z scale (the lift term).
    objects: Query<'w, 's, (&'static GlobalTransform, &'static ObjectSlMotion), With<SceneObject>>,
}

/// Place each floating-text billboard over its object anchor, cull it by
/// distance, and gate it on the show-hover-text preference. Reads the object's
/// `GlobalTransform` (correct for linkset children), so the billboard trails a
/// moving object by one frame — imperceptible for the stationary vendors /
/// signs floating text lives on.
pub(crate) fn follow_hover_text(
    cameras: Query<&GlobalTransform, With<sl_viewer_world_api::ViewerCamera>>,
    objects: HoverTextObjects,
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
    mut billboards: Query<(&HoverText, &TagContent, &mut Transform, &mut Visibility)>,
    mut logged: Local<bevy::ecs::entity::EntityHashSet>,
) {
    let Ok(camera_transform) = cameras.single() else {
        return;
    };
    let camera_position = camera_transform.translation();
    let placement = HoverTextPlacement::resolve(settings.as_deref());
    let cull_distance = placement.cull_distance();
    // A one-shot-per-object diagnostic (`SL_VIEWER_LOG_HOVER_TEXT`) for the
    // anchor height: prints the object centre, its Z scale, and the resulting
    // lift so a "too low" report can be read against the object's real size.
    let log_anchor = std::env::var_os("SL_VIEWER_LOG_HOVER_TEXT").is_some();

    for (hover, content, mut transform, mut visibility) in &mut billboards {
        let Ok((object_world, motion)) = objects.objects.get(hover.object) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        // No lines: RLV hides this text (`@showhovertext*`).
        if !placement.show || content.lines.is_empty() {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        let anchor = hover_text_anchor(object_world, motion.scale.z);
        if log_anchor && logged.insert(hover.object) {
            let center = object_world.translation();
            info!(
                "hover-text anchor: object centre y={:.3}, sl scale=({:.3},{:.3},{:.3}), \
                 lift={:.3}, anchor y={:.3}",
                center.y,
                motion.scale.x,
                motion.scale.y,
                motion.scale.z,
                HOVER_ANCHOR_SCALE_FACTOR * motion.scale.z,
                anchor.y,
            );
        }
        if transform.translation != anchor {
            transform.translation = anchor;
        }
        if camera_position.distance(anchor) > cull_distance {
            visibility.set_if_neq(Visibility::Hidden);
        } else {
            visibility.set_if_neq(Visibility::Inherited);
        }
    }
}

/// Apply the floating-text fade settings when they change: rewrite every live
/// [`HoverTextMaterials`] material's fade params (a bind-group recreation per
/// material — fine for a settings change, forbidden per frame).
#[expect(
    clippy::float_cmp,
    reason = "the registry stores verbatim copies of the setting values, so exact \
              equality is the correct change test"
)]
pub(crate) fn apply_hover_text_settings(
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
    mut registry: ResMut<HoverTextMaterials>,
    mut materials: ResMut<Assets<NameTagMaterial>>,
) {
    let Some(settings) = settings else {
        return;
    };
    if !settings.is_changed() {
        return;
    }
    let store = settings.store();
    let fade_start = store
        .get_f32(SETTING_HOVER_FADE_START)
        .unwrap_or(DEFAULT_HOVER_FADE_START_METRES);
    let fade_range = store
        .get_f32(SETTING_HOVER_FADE_RANGE)
        .unwrap_or(DEFAULT_HOVER_FADE_RANGE_METRES);
    if fade_start == registry.0.fade_start && fade_range == registry.0.fade_range {
        return;
    }
    registry.0.fade_start = fade_start;
    registry.0.fade_range = fade_range;
    let handles: Vec<Handle<NameTagMaterial>> = registry.0.handles().cloned().collect();
    for handle in handles {
        if let Some(mut material) = materials.get_mut(&handle) {
            material.params = Vec4::new(fade_start, fade_range, 0.0, 0.0);
        }
    }
}

/// The floating object-text plugin (`llSetText`, viewer-hover-text): the
/// `HoverTextMaterials` registry and the compose / place systems. A billboard's
/// lifetime is the crate-private `HoverText` relationship's business, not a
/// resource's.
///
/// The *render* half of the chain — laying the composed content out into meshes
/// — is shared with the avatar name tags and lives in
/// [`crate::name_tag_billboard::NameTagBillboardPlugin`], which schedules
/// `apply_hover_text_settings` alongside its own settings step.
#[derive(Debug, Default)]
pub struct HoverTextPlugin;

impl Plugin for HoverTextPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HoverTextMaterials>()
            // Reap billboards whose object cleared its text, then
            // (re)compose the rest from the mirrored `ObjectFloatingText`.
            .add_systems(
                Update,
                (despawn_removed_hover_text, sync_object_hover_text)
                    .chain()
                    .after(sl_viewer_world_api::WorldPhase::ObjectsUpdated),
            )
            // Read the object's freshly-propagated world pose and lift the text
            // by 0.6 × the prim's Z scale in world up (the billboard's own
            // transform then propagates next frame — a 1-frame trail on a moving
            // object, imperceptible for the stationary vendors / signs floating
            // text lives on, and never an origin flash).
            .add_systems(
                PostUpdate,
                follow_hover_text.after(TransformSystems::Propagate),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::{HOVER_ANCHOR_SCALE_FACTOR, ObjectFloatingText, hover_text_anchor};
    use crate::name_tag_billboard::{TagLineSize, WorldTextOverlay};
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;

    /// Floating text is a [`WorldTextOverlay`] too, so the sea never draws over it —
    /// including the case the bucket-by-centre rule got wrong in both eye states:
    /// `llSetText` on a prim under the water (`viewer-nametags-refracted-by-distant-water`).
    #[test]
    fn the_hover_text_render_bundle_carries_the_overlay_marker() {
        let mut world = World::new();
        let text = world.spawn(super::hover_text_render_bundle(0.5)).id();
        assert!(world.entity(text).contains::<WorldTextOverlay>());
    }

    /// The wire alpha byte is inverted: a transmitted 0 means fully opaque, a
    /// transmitted 255 means fully transparent (the `llSetText` invisible trick).
    #[test]
    fn alpha_byte_is_inverted() {
        let opaque = ObjectFloatingText {
            object: sl_client_bevy::Uuid::nil(),
            text: "Vendor".to_owned(),
            raw_color: [255, 128, 0, 0],
        };
        assert!((opaque.color().to_srgba().alpha - 1.0).abs() < f32::EPSILON);

        let invisible = ObjectFloatingText {
            object: sl_client_bevy::Uuid::nil(),
            text: "Hidden".to_owned(),
            raw_color: [255, 255, 255, 255],
        };
        assert!(invisible.color().to_srgba().alpha.abs() < f32::EPSILON);
    }

    /// Multi-line text splits on both `\r` and `\n`, one line per split, all at
    /// the name tier and the object colour.
    #[test]
    fn multiline_splits_on_cr_and_lf() {
        let floating = ObjectFloatingText {
            object: sl_client_bevy::Uuid::nil(),
            text: "Line 1\nLine 2\rLine 3".to_owned(),
            raw_color: [10, 20, 30, 0],
        };
        let content = floating.to_content();
        let texts: Vec<&str> = content
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(texts, vec!["Line 1", "Line 2", "Line 3"]);
        assert!(
            content
                .lines
                .iter()
                .all(|line| line.size == TagLineSize::Name)
        );
    }

    /// A billboard's lifetime is the relationship's: the object gains a
    /// [`HoverTextLabel`] when the billboard is spawned, `llSetText("")` reaps it,
    /// and the object despawning takes the billboard with it (`linked_spawn`) with
    /// no reap system involved at all.
    #[test]
    fn billboard_lifetime_follows_the_relationship() -> Result<(), Box<dyn core::error::Error>> {
        use super::{
            HoverTextLabel, ObjectSlMotion, despawn_removed_hover_text, sync_object_hover_text,
        };
        use sl_client_bevy::{Rotation, Vector};

        /// A unit-scale motion block, the only part of the object the compose pass
        /// reads (for the billboard's camera pull radius).
        fn unit_motion() -> ObjectSlMotion {
            ObjectSlMotion {
                position: Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                rotation: Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
                scale: Vector {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
                is_root: true,
                attachment: false,
            }
        }

        let mut app = App::new();
        app.add_systems(
            Update,
            (despawn_removed_hover_text, sync_object_hover_text).chain(),
        );

        let text = || ObjectFloatingText {
            object: sl_client_bevy::Uuid::nil(),
            text: "Vendor".to_owned(),
            raw_color: [255, 255, 255, 0],
        };
        let object = app.world_mut().spawn((text(), unit_motion())).id();
        app.update();
        let billboard = app
            .world()
            .get::<HoverTextLabel>(object)
            .ok_or("the object owns its billboard through the relationship")?
            .0;
        app.world().get_entity(billboard)?;

        // `llSetText("")` removes the mirrored component; the billboard is reaped
        // and the relationship with it.
        app.world_mut()
            .entity_mut(object)
            .remove::<ObjectFloatingText>();
        app.update();
        assert!(app.world().get_entity(billboard).is_err());
        assert!(app.world().get::<HoverTextLabel>(object).is_none());

        // A second object, this time despawned outright: nothing reaps its
        // billboard except `linked_spawn`.
        let doomed = app.world_mut().spawn((text(), unit_motion())).id();
        app.update();
        let doomed_billboard = app
            .world()
            .get::<HoverTextLabel>(doomed)
            .ok_or("the second object owns a billboard too")?
            .0;
        app.world_mut().entity_mut(doomed).despawn();
        assert!(
            app.world().get_entity(doomed_billboard).is_err(),
            "linked_spawn despawns the billboard with its object"
        );
        Ok(())
    }

    /// The anchor lifts the object centre by 0.6 × Z scale in world up only —
    /// the X/Z of a rotated prim's centre are untouched.
    #[test]
    fn anchor_lifts_center_in_world_up() {
        let world = GlobalTransform::from(Transform {
            translation: Vec3::new(3.0, 5.0, -7.0),
            rotation: Quat::from_rotation_x(1.2),
            scale: Vec3::ONE,
        });
        let anchor = hover_text_anchor(&world, 2.0);
        assert_eq!(
            anchor,
            Vec3::new(3.0, 5.0 + HOVER_ANCHOR_SCALE_FACTOR * 2.0, -7.0)
        );
    }
}
