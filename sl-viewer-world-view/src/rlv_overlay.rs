//! The RLVa screen overlays (`@setoverlay`): a texture laid over the world
//! view, tinted and faded as the holding object asks, that can also keep the
//! user from touching the world through its opaque parts
//! (`@setoverlay_touch`).
//!
//! Which overlays show, and with what tint and alpha at this moment, is
//! `sl_rlv`'s `RlvVision`, kept by the RLV layer in
//! `sl_viewer_world_api::rlv::RlvVisionEffects`: only one linkset's overlays
//! at a time, its root's first and its children's on top. This module draws
//! them and answers the touch question:
//!
//! - each overlay is a screen-filling quad on the HUD camera, at the back of
//!   its depth range, so it covers the world and lies under every HUD
//!   attachment — where the reference draws it (`RlvOverlayEffect::run`,
//!   between the HUD elements and the HUD attachments). It shows once its
//!   texture has decoded, stretched over the view;
//! - [`RlvOverlayTouch`] is what an overlay holding `@setoverlay_touch` keeps
//!   the world pick from: a cursor over a texel of its texture whose alpha
//!   is above 32, sampled at every second texel as the reference's pick
//!   mask is (`LLImageGL::updatePickMask`), finds nothing in the world. A
//!   texture that has not decoded yet, or one with no alpha channel, has no
//!   mask and blocks everywhere, as `LLImageGL::getMask` answers without
//!   one. HUD attachments stay touchable: their pick never asks.
//!
//! The overlays ride the HUD camera, so a run without one (no avatar assets,
//! hence no HUD screen) draws none; the touch block holds regardless.

use std::sync::Arc;

use bevy::camera::visibility::RenderLayers;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use sl_client_bevy::{DecodedTexture, TextureKey};
use sl_rlv::RlvOverlayFrame;
use sl_viewer_world_api::rlv::RlvVisionEffects;
use sl_viewer_world_api::ui_texture::UiTextureImages;
use sl_viewer_world_api::{AVATAR_BOOST_PRIORITY, BoostTexture, DecodedTextures, HUD_RENDER_LAYER};

use crate::hud::HudCamera;

/// How far in front of the HUD camera the rearmost overlay sits, HUD metres:
/// just inside its far clip (twice its 64 m stand-off), so every HUD
/// attachment is in front of it.
const OVERLAY_DEPTH: f32 = 127.0;

/// How much nearer each later overlay sits than the one before, so a child's
/// draws over its root's.
const OVERLAY_STEP: f32 = 0.01;

/// The alpha above which a texel of an overlay's texture blocks a touch
/// (`LLImageGL::updatePickMask`).
const PICK_ALPHA_THRESHOLD: u8 = 32;

/// One overlay quad, the `index`th of the overlays shown, root first.
#[derive(Component, Debug)]
struct RlvOverlayQuad {
    /// Its place in the drawing order.
    index: usize,
}

/// What the shown overlays keep the world pick from, refreshed every frame.
#[derive(Resource, Debug, Default)]
pub struct RlvOverlayTouch {
    /// The touch-blocking overlays' textures, `None` for one that has not
    /// decoded yet.
    masks: Vec<Option<Arc<DecodedTexture>>>,
    /// The window's size in logical pixels, which a cursor is measured in.
    window: Vec2,
}

impl RlvOverlayTouch {
    /// Whether a world pick at `cursor` (logical pixels from the window's top
    /// left) is blocked by an overlay (`RlvOverlayEffect::hitTest`).
    #[must_use]
    pub fn blocks(&self, cursor: Vec2) -> bool {
        if self.masks.is_empty() || self.window.x <= 0.0 || self.window.y <= 0.0 {
            return false;
        }
        let at = Vec2::new(cursor.x / self.window.x, cursor.y / self.window.y);
        self.masks
            .iter()
            .any(|mask| mask.as_deref().is_none_or(|texture| mask_at(texture, at)))
    }
}

/// The reference's pick mask read at `at` (0..1 across and down the image):
/// whether the texel the mask keeps for that spot — one of every two in each
/// direction — is opaque enough to block. An image with no alpha channel has
/// no mask, and blocks.
fn mask_at(texture: &DecodedTexture, at: Vec2) -> bool {
    if texture.components != 4 {
        return true;
    }
    let mask_width = texture.width / 2;
    let mask_height = texture.height / 2;
    let u = at.x - at.x.floor();
    let v = at.y - at.y.floor();
    let column = mask_cell(u, mask_width).saturating_mul(2);
    let row = mask_cell(v, mask_height).saturating_mul(2);
    let Some(index) = row
        .checked_mul(texture.width)
        .and_then(|start| start.checked_add(column))
        .and_then(|texel| usize::try_from(texel).ok())
        .and_then(|texel| texel.checked_mul(4))
        .and_then(|byte| byte.checked_add(3))
    else {
        return true;
    };
    texture
        .pixels
        .get(index)
        .is_none_or(|&alpha| alpha > PICK_ALPHA_THRESHOLD)
}

/// The mask cell a fraction `fraction` (0..1) of the way across `cells`
/// falls in (`llfloor(u * mPickMaskWidth)`), at most the last one.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a texture dimension (at most a few thousand) scaled by a fraction in \
              0..1; a float-to-int `as` saturates, and the result is clamped"
)]
fn mask_cell(fraction: f32, cells: u32) -> u32 {
    let cell = (fraction * cells as f32).floor() as u32;
    cell.min(cells.saturating_sub(1))
}

/// Draw the overlays in force and note which block a touch.
#[expect(
    clippy::too_many_arguments,
    reason = "one Bevy system reading the effects, the texture store and the HUD \
              camera, and writing the quads, their materials and the touch block"
)]
fn sync_rlv_overlays(
    mut commands: Commands,
    effects: Option<Res<RlvVisionEffects>>,
    time: Res<Time<Real>>,
    store: Option<Res<DecodedTextures>>,
    mut uploads: ResMut<UiTextureImages>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut boost: MessageWriter<BoostTexture>,
    mut touch: ResMut<RlvOverlayTouch>,
    windows: Query<&Window, With<PrimaryWindow>>,
    hud_camera: Query<(Entity, &Projection), With<HudCamera>>,
    mut quads: Query<(
        Entity,
        &RlvOverlayQuad,
        &MeshMaterial3d<StandardMaterial>,
        &mut Transform,
        &mut Visibility,
    )>,
    mut asked: Local<Vec<TextureKey>>,
) {
    let overlays = effects.map_or_else(Vec::new, |effects| {
        effects.vision.overlays(RlvVisionEffects::now(&time))
    });
    let decoded = |overlay: &RlvOverlayFrame| {
        store
            .as_deref()
            .and_then(|store| store.get(TextureKey::from(overlay.texture)))
            .cloned()
    };

    // Ask for each texture once, when it starts being wanted.
    let wanted: Vec<TextureKey> = overlays
        .iter()
        .map(|overlay| TextureKey::from(overlay.texture))
        .collect();
    for key in &wanted {
        if !asked.contains(key) {
            boost.write(BoostTexture {
                key: *key,
                priority: AVATAR_BOOST_PRIORITY,
            });
        }
    }
    *asked = wanted;

    touch.masks = overlays
        .iter()
        .filter(|overlay| overlay.blocks_touch)
        .map(&decoded)
        .collect();
    touch.window = windows.single().map_or(Vec2::ZERO, |window| {
        Vec2::new(window.width(), window.height())
    });

    let Ok((camera, projection)) = hud_camera.single() else {
        return;
    };
    let size = match projection {
        Projection::Orthographic(orthographic) => orthographic.area.size(),
        _other => Vec2::ONE,
    };

    let mut existing = vec![None; overlays.len()];
    for (entity, quad, material, mut transform, mut visibility) in &mut quads {
        let Some(slot) = existing.get_mut(quad.index) else {
            commands.entity(entity).despawn();
            continue;
        };
        *slot = Some(material.0.clone());
        transform.set_if_neq(quad_transform(quad.index, size));
        let shown = overlays
            .get(quad.index)
            .is_some_and(|overlay| decoded(overlay).is_some());
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }

    for (index, overlay) in overlays.iter().enumerate() {
        let texture = decoded(overlay)
            .map(|texture| uploads.image(TextureKey::from(overlay.texture), &texture, &mut images));
        let [red, green, blue] = overlay.tint;
        let color = Color::srgba(red, green, blue, overlay.alpha);
        match existing.get(index).cloned().flatten() {
            Some(handle) => {
                if let Some(mut material) = materials.get_mut(&handle)
                    && (material.base_color != color || material.base_color_texture != texture)
                {
                    material.base_color = color;
                    material.base_color_texture = texture;
                }
            }
            None => {
                let shown = texture.is_some();
                let material = materials.add(StandardMaterial {
                    base_color: color,
                    base_color_texture: texture,
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    ..default()
                });
                commands.spawn((
                    Name::new("rlv-overlay"),
                    RlvOverlayQuad { index },
                    Mesh3d(meshes.add(Rectangle::new(1.0, 1.0))),
                    MeshMaterial3d(material),
                    quad_transform(index, size),
                    if shown {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    },
                    RenderLayers::layer(HUD_RENDER_LAYER),
                    NotShadowCaster,
                    ChildOf(camera),
                ));
            }
        }
    }
}

/// Where the `index`th overlay quad sits in front of the HUD camera, and how
/// large: the whole view (`size`, HUD metres), a step nearer than the one
/// before it.
fn quad_transform(index: usize, size: Vec2) -> Transform {
    let step = f32::from(u16::try_from(index).unwrap_or(u16::MAX));
    Transform {
        translation: Vec3::new(0.0, 0.0, -(OVERLAY_DEPTH - step * OVERLAY_STEP)),
        rotation: Quat::IDENTITY,
        scale: size.extend(1.0),
    }
}

/// The plugin: the overlay quads and the touch block they hold.
#[derive(Debug, Default)]
pub struct RlvOverlayPlugin;

impl Plugin for RlvOverlayPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<RlvOverlayTouch>()
            .init_resource::<UiTextureImages>()
            .init_resource::<RlvVisionEffects>()
            .add_message::<BoostTexture>()
            .add_systems(Update, sync_rlv_overlays);
    }
}

#[cfg(test)]
mod tests;
