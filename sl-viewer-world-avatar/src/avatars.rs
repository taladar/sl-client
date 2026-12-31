//! Avatar placeholders: a ~2 m sphere and a floating name tag per nearby avatar.
//!
//! This is the Phase 10 slice — placeholder spheres, no rig / baked textures /
//! animation. Avatars are learned from two independent streams:
//!
//! - **full in-world objects** (`pcode` 47): the precise, per-frame position of
//!   every avatar the simulator streams as an [`Object`]
//!   (the reliable source for avatars within draw distance, including the agent's
//!   own). [`update_avatar_objects`] spawns / moves / despawns one sphere per such
//!   avatar keyed by its agent id;
//! - **coarse (minimap) locations** (`CoarseLocationUpdate`): the low-resolution
//!   (1 m) positions the simulator pushes for nearby avatars, some of which are
//!   beyond the object interest radius and so never arrive as a full object.
//!   [`update_coarse_avatars`] renders a sphere for every coarse-only avatar (one
//!   already tracked as a full object is skipped, and the agent's own `you` entry
//!   is left to the object path), and despawns a sphere the moment its avatar
//!   drops out of the coarse list.
//!
//! Each avatar also carries a floating **name tag** — a world-space billboard
//! mesh (see [`sl_viewer_world_objects::name_tag_billboard`]) that follows the avatar anchor and
//! renders through the main world camera with occlusion, constant on-screen
//! size and distance fade. The legacy name is resolved once per agent via
//! a `UUIDNameRequest` ([`Command::RequestAvatarNames`](sl_client_bevy::Command))
//! and cached in [`AvatarState`], so a repeatedly-updated avatar is never
//! re-requested; until the reply arrives the tag shows a short id fragment so the
//! avatars are still distinguishable.
//!
//! Both sources share one placeholder sphere mesh and material, built lazily on
//! first use. The spheres are plain world-space entities positioned via the
//! Second Life → Bevy [coordinate map](sl_viewer_kit::coords) — they are markers, not the
//! avatar's object root, so (unlike a linkset root in [`objects`](sl_viewer_world_objects::objects))
//! they carry no attachment children and are not scaled by the avatar object's
//! bounding box.

use std::collections::{HashMap, HashSet};

use bevy::app::Propagate;
use bevy::math::Affine2;
use bevy::mesh::morph::MeshMorphWeights;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use sl_client_bevy::{
    AgentKey, AnimationPose, BakeRegion, BaseMesh, BaseMeshSkin, BevySkeleton, BodyPhysics,
    BodySizeMetrics, CoarseLocation, Command, DecodedTexture, JointOverrides, Layer, MaskTexture,
    MeshSkin, MorphWeights, Object, PartMorphMask, RUNTIME_MORPH_PARAMS, RegionHandle,
    ResolvedParams, SkeletalDeformations, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
    TextureEntry, TextureKey, TextureUpload, VolumeDeformations, avatar_texture, bake_region,
    cpu_skin_vertex, joint_position_overrides, pcode, to_bevy_base_mesh, to_bevy_morphed_mesh,
    to_bevy_runtime_morph_targets, upload_decoded, upload_pixels,
};

use crate::bake_inputs::OwnBakeInputs;
use sl_viewer_kit::avatar_assets::{AvatarAssetLibrary, BodyRegion, LoadedBinding};
use sl_viewer_kit::coords::{
    metres_to_f32, origin_shift_bevy, region_offset_bevy, sl_euler_deg_to_quat,
    sl_rotation_to_quat, sl_to_bevy_object_rotation, sl_to_bevy_vec,
};
use sl_viewer_kit::face_material::{FaceMaterial, inert_face_material};
use sl_viewer_kit::probe_layers::dynamic_render_layers;
use sl_viewer_world_api::AvatarInterp;
use sl_viewer_world_api::DecodedTextures;
use sl_viewer_world_api::ObjectState;
use sl_viewer_world_api::{
    AppearanceDirtyStamps, AvatarAnchor, AvatarEntities, AvatarMotion, AvatarPickTarget,
    AvatarState, NameRecord, Seated, SeatedTarget, WorldPhase, despawn_avatar,
};
use sl_viewer_world_objects::name_tag_billboard::{
    NameTag, SETTING_SHOW_NAME_TAGS, SETTING_SHOW_OWN_NAME_TAG, TagContent, name_tag_render_bundle,
};
use sl_viewer_world_objects::textures::{
    TextureApplyBudget, TextureDecoded, TextureManager, tint_color,
};

/// The avatar appearance pipeline's own scheduling.
///
/// Re-shape each rigged body from its avatar's visual params — morph targets
/// (P13.3) and skeletal proportions (P13.4) — show/hide whole base regions from
/// the worn skirt / mesh-body items (P13.5), then fetch each avatar's
/// server-published baked textures (P14.1) and drape them over the matching body
/// regions (P14.2), filling each region material once its bake decodes. When the
/// grid publishes no server bake for our own avatar (OpenSim), drape the locally
/// composited client-side bake (P15.3) over the regions it did not bake, after
/// the server-bake assignment so a real bake still wins.
///
/// The rebuild is published as [`WorldPhase::AvatarAppearanceApplied`] and the
/// morph fold as [`WorldPhase::AvatarMorphsFolded`], so the animation pipeline
/// can order against them without naming a system here.
#[derive(Debug, Default)]
pub struct AvatarAppearancePlugin;

impl Plugin for AvatarAppearancePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                // Give each freshly-spawned placeholder its shared mesh and
                // material. The spawn path records only *that* an avatar is
                // showing a placeholder (the `AvatarSphere` marker); what one
                // looks like is render machinery, and keeping it here is what
                // holds the avatar mirror clear of the asset stores.
                dress_avatar_spheres.after(WorldPhase::AvatarsUpdated),
                // Both move an already-planted body, so both follow the update
                // fold, whose queued placement would otherwise undo the move.
                (
                    apply_avatar_appearance,
                    crate::hover::ingest_hover_offsets,
                    (
                        crate::hover::track_hover_support,
                        crate::hover::take_hover_requests,
                        crate::hover::drive_own_hover,
                    )
                        .chain(),
                )
                    .in_set(WorldPhase::AvatarAppearanceApplied)
                    .after(WorldPhase::AvatarsUpdated),
                // Drive the per-frame runtime morph params (eye blink, body
                // physics) into each part's `MeshMorphWeights` (P31.12a), after
                // the appearance rebuild has (re)seeded those components.
                apply_avatar_runtime_morphs
                    .in_set(WorldPhase::AvatarMorphsFolded)
                    .after(WorldPhase::AvatarAppearanceApplied),
                // Render our own avatar from its worn shape, not the server's
                // echo of our own last publish (R12); after the appearance
                // rebuild so it overrides a just-stored server appearance.
                apply_own_shape_from_wearables.after(WorldPhase::AvatarAppearanceApplied),
                apply_avatar_part_visibility,
                ingest_avatar_bakes,
                // The avatar pies' manual Tex Refresh: re-issue an agent's bake
                // fetches, before assignment so a refreshed bake is picked up
                // the same frame it re-decodes.
                handle_refetch_avatar_textures,
                assign_avatar_bake_materials,
                apply_avatar_bake_textures,
                apply_own_local_bake.after(assign_avatar_bake_materials),
                // Point each worn bake-on-mesh (BoM) rigged face at its wearer's
                // baked region material (P17.3), after both bake-assignment
                // paths have settled the region materials this frame.
                apply_bom_face_materials
                    .after(assign_avatar_bake_materials)
                    .after(apply_own_local_bake),
                // Publish our own client-side bake to the grid (P15.4): encode +
                // upload each composited region over `UploadBakedTexture`, then
                // advertise them in an `AgentSetAppearance` (OpenSim-only path).
                crate::bake_publish::drive_bake_publish,
            ),
        );
        // What of the own avatar mouselook draws: after the avatars are folded
        // in, so a body spawned this frame is layered before it is first drawn.
        app.init_resource::<sl_viewer_world_api::FirstPersonAvatarVisible>()
            .add_systems(
                Update,
                crate::first_person::apply_first_person_view.after(WorldPhase::AvatarsUpdated),
            );
        if std::env::var("SL_VIEWER_LOG_AVATAR_INTEREST").as_deref() == Ok("1") {
            // R22b diagnostic census of unresolved coarse "blue sphere" avatars.
            app.add_systems(Update, log_avatar_interest_census);
        }
        if let Some(focus) = VolumeFocus::from_env() {
            // Aim the camera at the avatar whose shape displaces its collision
            // volumes the most (P34.3).
            app.insert_resource(focus).add_systems(
                Update,
                focus_camera_on_volume_shape.after(WorldPhase::CameraPositioned),
            );
        }
    }
}

/// The radius, in metres, of an avatar placeholder sphere (a ~2 m-diameter
/// UV-sphere, roughly avatar-sized).
pub(crate) const AVATAR_SPHERE_RADIUS: f32 = 1.0;

/// The number of longitudinal segments (sectors) of the placeholder UV-sphere.
const SPHERE_SECTORS: u32 = 32;

/// The number of latitudinal segments (stacks) of the placeholder UV-sphere.
const SPHERE_STACKS: u32 = 18;

/// The soft-blue base colour of the placeholder material, so avatars stand out
/// from prims and terrain.
const AVATAR_COLOR: Color = Color::srgb(0.40, 0.60, 0.90);

/// The gap, in metres, between the top of an avatar (sphere top or body head)
/// and its name tag.
const NAME_TAG_GAP: f32 = 0.3;

/// The height, in metres above the avatar object position, at which a rigged
/// body's name tag floats — roughly the head of an average-height avatar (the
/// object position sits near the pelvis).
const BODY_TAG_HEIGHT: f32 = 1.9;

/// Extra height, in metres, added **above** the highest joint when deriving
/// the head top for the name tag's float height (the head joint sits inside
/// the skull, not at its crown) — mirroring the reference's `√2` skull
/// correction in spirit.
const HEAD_TOP_MARGIN: f32 = 0.18;

/// The share of an avatar's body height its tag floats above the head joint
/// when it follows the head (the reference's `NAMETAG_VERT_OFFSET_WEIGHT`).
const NAMETAG_VERT_OFFSET_WEIGHT: f32 = 0.17;

/// A skin-toned base colour for the un-textured Phase-13.2 body, before the
/// baked-texture phases (P14) drape real textures over it.
const BODY_COLOR: Color = Color::srgb(0.85, 0.70, 0.62);

/// The neutral fallback colour a bake-on-mesh face shows while its wearer's bake
/// has not resolved (R22). The reference viewer falls back to the neutral
/// `IMG_DEFAULT` for a missing baked texture (`getBakedTextureForMagicId`), *not*
/// to skin tone — so an unresolved BoM slot must not borrow the reddish
/// [`BODY_COLOR`] skin placeholder, which made a not-yet-resolved hand read redder
/// than the resolved arm (R22f).
const BOM_FALLBACK_COLOR: Color = Color::srgb(0.75, 0.75, 0.75);

/// The channel count of a decoded RGBA8 texture — the pixel stride used when
/// sampling a bake's alpha for the clothing-morph masks (P14.5).
const RGBA_CHANNELS: usize = 4;

/// The channel count of a decoded bake's auxiliary clothing-coverage plane — one
/// byte per pixel, the stride used when a 5-component server bake supplies the
/// clothing-morph mask (P14.5) directly rather than through the RGBA alpha.
const MASK_CHANNELS: usize = 1;

/// A marker component tagging an entity as an avatar placeholder sphere.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct AvatarSphere;

/// A marker on one rigged base-part render entity, tying it back to its avatar
/// and its index in `AvatarBody::parts` / [`AvatarAssetLibrary::parts`] so the
/// appearance system (`apply_avatar_appearance`) can rebuild just that part's mesh from
/// the avatar's resolved visual-param weights.
#[derive(Component, Debug, Clone, Copy)]
pub struct AvatarBodyPart {
    /// The avatar this part belongs to.
    agent: AgentKey,
    /// The part's index into the shared part list (base-mesh and render data
    /// share the same order).
    part: usize,
    /// Which baked region this part belongs to, so the visibility system
    /// ([`apply_avatar_part_visibility`]) can hide it when a worn attachment
    /// replaces its region, or (for the skirt) show it only when a skirt is worn.
    region: BodyRegion,
}

impl AvatarBodyPart {
    /// The avatar this part belongs to (read by the animation driver, in another
    /// module, to pose a rigid part's own `GlobalTransform`).
    #[must_use]
    pub const fn agent(&self) -> AgentKey {
        self.agent
    }

    /// The part's index into the shared `AvatarBody::parts` list.
    pub(crate) const fn part(&self) -> usize {
        self.part
    }

    /// Which baked region this part belongs to.
    pub(crate) const fn region(&self) -> BodyRegion {
        self.region
    }
}

/// A marker on one rigged-mesh submesh face whose `TextureEntry` slot carries a
/// bake-on-mesh sentinel (`IMG_USE_BAKED_*`), tying it back to its wearer avatar
/// and the baked slot it should show (P17.3). A "BoM" mesh body face is textured
/// not from a fetched texture but from the wearer's own baked avatar texture — the
/// same server / client bake the base body region wears — so
/// [`apply_bom_face_materials`] keeps the face pointing at that region's material,
/// falling back to the opaque skin placeholder until the bake resolves.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct BomFace {
    /// The wearer avatar whose bake textures this face samples.
    agent: AgentKey,
    /// The baked slot ([`avatar_texture`]) the sentinel named — the region whose
    /// bake this face samples.
    slot: usize,
    /// The face's `TextureEntry` tint colour (RGBA). The reference viewer
    /// multiplies the baked texture by this per-face colour (its vertex colour), so
    /// a fully-transparent tint (`[_, _, _, 0]`) hides the face — a mesh body's
    /// alpha-cut / "onion shell" layer — and a non-opaque tint blends it.
    tint: [u8; 4],
    /// The face's per-face UV placement (`scale_s`/`scale_t`/offset/rotation), as
    /// the reference viewer's `xform`. Identity for an un-repeated bake.
    uv: Affine2,
}

impl BomFace {
    /// Build a marker for a bake-on-mesh face on `agent` sampling baked `slot`,
    /// carrying the face's `TextureEntry` `tint` and `uv` placement so
    /// [`apply_bom_face_materials`] can reproduce the reference viewer's per-face
    /// tint / hide / blend on the sampled bake.
    pub(crate) const fn new(agent: AgentKey, slot: usize, tint: [u8; 4], uv: Affine2) -> Self {
        Self {
            agent,
            slot,
            tint,
            uv,
        }
    }

    /// The face's `TextureEntry` tint colour (RGBA).
    pub(crate) const fn tint(&self) -> [u8; 4] {
        self.tint
    }

    /// The face's per-face UV placement transform.
    pub(crate) const fn uv(&self) -> Affine2 {
        self.uv
    }

    /// The appearance-service name of this face's baked slot (`upper`, `leftarm`,
    /// …), for diagnostics; `"?"` if the slot is not a known bake slot.
    pub(crate) fn slot_name(&self) -> &'static str {
        avatar_texture::BAKED
            .iter()
            .find_map(|&(slot, name)| (slot == self.slot).then_some(name))
            .unwrap_or("?")
    }
}

/// Whether per-face avatar / bake diagnostic logging is enabled
/// (`SL_VIEWER_LOG_AVATAR_FACES=1`): logs each rigged-mesh face's `TextureEntry`
/// (bake sentinel / real texture, tint, UV) and each decoded bake's dimensions +
/// alpha classification, for diagnosing BoM mesh-body texturing (R22) against the
/// Firestorm reference. Off by default (the dump is verbose).
pub(crate) fn log_avatar_faces_enabled() -> bool {
    std::env::var("SL_VIEWER_LOG_AVATAR_FACES").as_deref() == Ok("1")
}

/// Whether the R22b "blue sphere" interest diagnostic is enabled
/// (`SL_VIEWER_LOG_AVATAR_INTEREST=1`): logs each full avatar object the session
/// surfaces (agent, region handle, position) and, on a 5 s cadence, a census of the
/// coarse-only sphere avatars that have not resolved — each flagged with whether a
/// full object was *ever* received for it and its coarse `z` (a `z` at the 1020 m
/// ceiling is the "off this region" sentinel). This tells apart the two R22b
/// failure modes: the simulator never streaming a distant/neighbour avatar's full
/// object, versus the viewer receiving it but failing to render it. Off by default.
pub(crate) fn log_avatar_interest() -> bool {
    std::env::var("SL_VIEWER_LOG_AVATAR_INTEREST").as_deref() == Ok("1")
}

/// The side length of the generated UV-grid diagnostic texture.
const UV_GRID_SIZE: usize = 512;
/// The UV-grid cell size in texels (fine grid lines).
const UV_GRID_CELL: usize = 16;
/// The UV-grid coarse-line spacing in texels (every eighth fine line).
const UV_GRID_COARSE: usize = 128;

/// A UV-diagnostic grid texture (R22): an `x → red`, `y → green` position gradient
/// (so any UV discontinuity shows as a colour jump) overlaid with black grid lines
/// every [`UV_GRID_CELL`] texels and white lines every [`UV_GRID_COARSE`]. Rendered
/// on a BoM face in `DiagnosticSkin::UvGrid` mode to reveal how the mesh UVs map a
/// texture. Sampled nearest + repeat so the cells stay crisp.
fn uv_grid_image() -> Image {
    let size = UV_GRID_SIZE;
    let mut pixels = vec![0_u8; size.saturating_mul(size).saturating_mul(4)];
    for y in 0..size {
        for x in 0..size {
            let coarse = x.checked_rem(UV_GRID_COARSE) == Some(0)
                || y.checked_rem(UV_GRID_COARSE) == Some(0);
            let fine =
                x.checked_rem(UV_GRID_CELL) == Some(0) || y.checked_rem(UV_GRID_CELL) == Some(0);
            let rgb = if coarse {
                [255, 255, 255]
            } else if fine {
                [0, 0, 0]
            } else {
                let r = u8::try_from(x.saturating_mul(255).checked_div(size).unwrap_or(0))
                    .unwrap_or(255);
                let g = u8::try_from(y.saturating_mul(255).checked_div(size).unwrap_or(0))
                    .unwrap_or(255);
                [r, g, 96]
            };
            let base = y.saturating_mul(size).saturating_add(x).saturating_mul(4);
            if let Some(slot) = pixels.get_mut(base..base.saturating_add(4)) {
                slot.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
    }
    let width = u32::try_from(size).unwrap_or(0);
    // `crisp`: nearest-filtered, so the grid lines stay hard-edged under
    // magnification rather than blurring into the gradient.
    upload_pixels(width, width, pixels, TextureUpload::WORLD_COLOR.crisp())
}

/// A marker on one avatar attachment-point node (P16.2) — the node parented to a
/// skeleton joint at the `avatar_lad.xml` offset, off which a worn **rigid**
/// attachment hangs. The pose driver overwrites each joint's `GlobalTransform`
/// directly in `PostUpdate` *after* transform propagation, so Bevy never
/// recomputes these nodes (nor the rigid attachments below them) from the animated
/// joint — [`pose_attachment_nodes`](crate::animations::pose_attachment_nodes)
/// re-propagates their subtrees from the posed joint so a worn rigid attachment
/// (an earring, a piercing) tracks the head instead of freezing at the rest pose.
///
/// It also carries whether what hangs off it stays drawn in mouselook, so the
/// first-person view (`crate::first_person`) can hide a worn hat without looking
/// the point back up.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct AttachmentPointNode {
    /// `avatar_lad.xml`'s `visible_in_first_person` for this point.
    pub(crate) visible_in_first_person: bool,
}

/// The settings section the name-tag toggles live in.
const NAME_TAG_SECTION: &[&str] = &["nametags"];

/// Register the name-tag settings.
pub fn register_settings(settings: &mut sl_viewer_settings::ViewerSettings) {
    settings.register_in(
        NAME_TAG_SECTION,
        SETTING_SHOW_NAME_TAGS,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowNameTags",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        SETTING_SHOW_OWN_NAME_TAG,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowOwnNameTag",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_DISPLAY_NAMES,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowDisplayNames",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_USERNAMES,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowUsernames",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_GROUP_TITLES,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowGroupTitles",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_FRIEND_COLOR,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowFriendColor",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_DISTANCE,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowDistance",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_TYPING,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowTyping",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_AUTORESPONSE,
        sl_settings::SettingValue::Bool(false),
        "setting-desc-ShowAutorespondInNameTag",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_COLOR_BY_DISTANCE,
        sl_settings::SettingValue::Bool(false),
        "setting-desc-ColorByDistance",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_COMPLEXITY,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowComplexity",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_OWN_COMPLEXITY,
        sl_settings::SettingValue::Bool(false),
        "setting-desc-ShowOwnComplexity",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        crate::name_tag_content::SETTING_SHOW_COMPLEXITY_WHEN_LIMITED_ONLY,
        sl_settings::SettingValue::Bool(true),
        "setting-desc-ShowComplexityWhenLimitedOnly",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        sl_viewer_world_objects::name_tag_billboard::SETTING_FADE_START,
        sl_settings::SettingValue::F32(
            sl_viewer_world_objects::name_tag_billboard::DEFAULT_FADE_START_METRES,
        ),
        "setting-desc-FadeStartDistance",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        sl_viewer_world_objects::name_tag_billboard::SETTING_FADE_RANGE,
        sl_settings::SettingValue::F32(
            sl_viewer_world_objects::name_tag_billboard::DEFAULT_FADE_RANGE_METRES,
        ),
        "setting-desc-FadeRange",
    );
    settings.register_in(
        NAME_TAG_SECTION,
        sl_viewer_world_objects::name_tag_billboard::SETTING_BUBBLE_OPACITY,
        sl_settings::SettingValue::F32(0.5),
        "setting-desc-BubbleOpacity",
    );
    register_name_tag_decoration_settings(settings);
}

/// Register the name-tag settings beyond the content toggles: the brief mode,
/// placement, the hidden own title, contact-set and client-tag colouring, and
/// the rez-state debug line.
fn register_name_tag_decoration_settings(settings: &mut sl_viewer_settings::ViewerSettings) {
    use sl_settings::SettingValue;
    use sl_viewer_world_objects::name_tag_billboard as billboard;
    let rows: [(&str, SettingValue, &str); 12] = [
        (
            crate::chat_bubbles::SETTING_USE_CHAT_BUBBLES,
            SettingValue::Bool(false),
            "setting-desc-UseChatBubbles",
        ),
        (
            crate::chat_bubbles::SETTING_USE_TYPING_BUBBLES,
            SettingValue::Bool(false),
            "setting-desc-UseTypingBubbles",
        ),
        (
            billboard::SETTING_SHOW_BRIEFLY,
            SettingValue::Bool(false),
            "setting-desc-NameTagShowBriefly",
        ),
        (
            billboard::SETTING_SHOW_TIME,
            SettingValue::F32(billboard::DEFAULT_SHOW_TIME_SECONDS),
            "setting-desc-NameTagShowTime",
        ),
        (
            billboard::SETTING_Z_OFFSET,
            SettingValue::F32(0.0),
            "setting-desc-NameTagZOffset",
        ),
        (
            billboard::SETTING_LEGACY_POSITION,
            SettingValue::Bool(true),
            "setting-desc-NameTagLegacyPosition",
        ),
        (
            crate::name_tag_content::SETTING_HIDE_OWN_GROUP_TITLE,
            SettingValue::Bool(false),
            "setting-desc-HideOwnGroupTitle",
        ),
        (
            crate::name_tag_content::SETTING_CONTACT_SET_COLOR,
            SettingValue::Bool(false),
            "setting-desc-ContactSetsColorizeNameTag",
        ),
        (
            crate::name_tag_content::SETTING_CONTACT_SET_CHAT_COLOR,
            SettingValue::Bool(false),
            "setting-desc-ContactSetsColorizeChat",
        ),
        (
            crate::name_tag_client_tags::SETTING_CLIENT_TAG_VISIBILITY,
            SettingValue::U32(0),
            "setting-desc-ClientTagsVisibility",
        ),
        (
            crate::name_tag_client_tags::SETTING_CLIENT_TAG_COLOR,
            SettingValue::U32(2),
            "setting-desc-ColorClientTags",
        ),
        (
            crate::name_tag_rez::SETTING_SHOW_REZ_STATE,
            SettingValue::Bool(false),
            "setting-desc-NameTagDebugAVRezState",
        ),
    ];
    for (name, value, description) in rows {
        if name == crate::name_tag_rez::SETTING_SHOW_REZ_STATE {
            // A debug knob, not saved — as the reference's.
            settings.register_transient(name, value, description);
        } else {
            settings.register_in(NAME_TAG_SECTION, name, value, description);
        }
    }
}

/// The shared placeholder sphere mesh and material, built once and reused by
/// every avatar sphere.
#[derive(Debug)]
struct AvatarAssets {
    /// The shared UV-sphere mesh handle.
    mesh: Handle<Mesh>,
    /// The shared soft-blue material handle.
    material: Handle<FaceMaterial>,
}

/// The lazily-built placeholder-sphere render assets, held beside
/// [`AvatarState`] rather than inside it.
///
/// The avatar bookkeeping is pure data — entity ids, names, positions, flags —
/// and belongs below the world with everything that reads it. A mesh handle and
/// a material handle are not: they are render machinery, built from
/// [`Assets<Mesh>`] and [`Assets<FaceMaterial>`] and meaningful only to the
/// layer that spawns entities. Keeping them in a resource of their own is what
/// lets the state travel down while the spawning stays here.
#[derive(Debug, Resource, Default)]
pub struct AvatarPlaceholderAssets {
    /// The shared placeholder sphere mesh + material, built lazily on first use.
    assets: Option<AvatarAssets>,
}

/// The three stores a baked avatar texture is composed and shown through,
/// bundled as one [`SystemParam`](bevy::ecs::system::SystemParam).
///
/// Every path that paints a bake onto a body — the server bake, the own-avatar
/// local bake, and the Bakes-on-Mesh face sampling — writes through exactly
/// these: the per-agent bake material registry, the image store an assembled
/// bake is uploaded into, and the face materials it is then handed to.
#[expect(
    missing_debug_implementations,
    reason = "the two asset stores are Bevy `Assets<T>` collections, neither of which \
              implements Debug; a hand-written impl could only print the field names"
)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct BakePaint<'w> {
    /// The per-agent bake materials, keyed by body region.
    pub bake_mats: ResMut<'w, AvatarBakeMaterials>,
    /// The image store an assembled bake is uploaded into.
    pub images: ResMut<'w, Assets<Image>>,
    /// The face materials the bake is handed to.
    pub materials: ResMut<'w, Assets<FaceMaterial>>,
}

/// The avatar model and the two shared asset stores a posed avatar is built
/// from, bundled as one [`SystemParam`](bevy::ecs::system::SystemParam).
///
/// Several systems across this crate reach for exactly these three together —
/// the per-agent model, the shared rigged body (absent without
/// `--viewer-assets`) and the skeleton / morph library behind it — because none
/// of them can do anything useful with one without the others.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct AvatarRig<'w> {
    /// The per-agent avatar model: appearance, seats, names, skeletons.
    pub state: Res<'w, AvatarState>,
    /// The shared rigged base body, absent when no viewer assets loaded.
    pub body: Option<Res<'w, AvatarBody>>,
    /// The skeleton / morph / wearable library the body was built from.
    pub library: Option<Res<'w, AvatarAssetLibrary>>,
}

/// The shared, per-avatar-invariant render assets for the rigged base body,
/// built once from [`AvatarAssetLibrary`] and reused by every avatar body: one
/// mesh / material / inverse-bindposes set, plus the joint rest data a fresh
/// skeleton instance is spawned from.
///
/// Present as a resource only when the `--viewer-assets` directory loaded; its
/// absence is the signal to fall back to the placeholder sphere.
#[derive(Resource, Debug)]
pub struct AvatarBody {
    /// The shared skin material for the un-textured body.
    material: Handle<FaceMaterial>,
    /// One render entry per resolved base part.
    parts: Vec<BodyPart>,
    /// Each joint's local rest transform (Second Life Z-up), parallel to
    /// [`joint_parents`](Self::joint_parents); a fresh joint entity is spawned
    /// per avatar from these.
    joint_locals: Vec<Transform>,
    /// Each joint's parent index (`None` for a root), parallel to
    /// [`joint_locals`](Self::joint_locals).
    joint_parents: Vec<Option<usize>>,
    /// Each joint's **unshaped rest** world matrix (avatar Second Life frame),
    /// computed once from the default skeleton via
    /// [`BevySkeleton::deformed_world_matrices`](sl_client_bevy::BevySkeleton::deformed_world_matrices)
    /// — the initial placement every socket entity (head socket, attachment-point
    /// nodes, rigid base parts) is seeded with at spawn (§5.4), so a socket is at
    /// its joint (not the avatar root/feet) from frame 1, before the pose driver
    /// first runs. Refined to the shaped/animated pose by the socket writer once
    /// the avatar's appearance resolves.
    rest_world: Vec<Mat4>,
    /// The rest shape's root drop (Second Life Z, metres): how far below the
    /// reported wire Z (the physics-capsule centre) the body root is planted
    /// until the avatar's own appearance resolves (R23). From
    /// [`root_drop_from_metrics`] of the rest-skeleton `computeBodySize`
    /// quantities, with no hover.
    rest_root_drop: f32,
    /// The rest shape's **seat drop** (Second Life Z, metres): how far below the
    /// avatar root (hips / `mPelvis`) the body-root entity sits — the pelvis's
    /// local rest height above the root (`pelvis_local_z`), until the avatar's own
    /// appearance resolves. A sit offset targets the avatar **root** (hips), not
    /// the feet, so a seated avatar's anchor is dropped by this so the hips land on
    /// the sit target (`place_seated_avatars`) — the seated counterpart of
    /// [`rest_root_drop`](Self::rest_root_drop) (which also corrects for the
    /// standing capsule centre, irrelevant when seated).
    rest_seat_drop: f32,
    /// Each attachment point's raw numeric id mapped to the joint it hangs from
    /// and its fixed local offset node (P16.1/P16.2). Built from the
    /// `avatar_lad.xml` `<attachment_point>` table; a HUD point (whose `mScreen`
    /// pseudo-joint is not a body joint) is absent, so only body attachments
    /// resolve to a joint.
    attachment_points: HashMap<u8, BodyAttachmentPoint>,
    /// The skeleton's joint canonical-name / alias → joint index lookup (P17.2),
    /// so a worn rigged mesh's own `joint_names` table can be resolved against a
    /// spawned avatar's skeleton-instance joint entities.
    joint_lookup: HashMap<String, usize>,
    /// Whether each joint is a collision volume rather than a bone, parallel to
    /// [`joint_locals`](Self::joint_locals) — so the rigged-mesh bind can report
    /// whether a rig is *fitted* (binds the volumes the shape displaces, P34.3).
    joint_is_volume: Vec<bool>,
    /// The single shared **inert dummy joint** entity (Phase 4): every avatar /
    /// worn-rig `SkinnedMesh` binds all its palette slots to this one entity in
    /// place of the removed per-avatar joint entities. It carries an identity
    /// `GlobalTransform` that is never written — the GPU-avatar compute pass
    /// overwrites the real palette in `SkinUniforms` directly (§1.3(f)), so what
    /// the dummy's transform would skin to never reaches the screen. Spawned
    /// once at [`setup_avatar_body`]; excluded from all avatar iteration (it
    /// carries no [`AvatarBodyPart`] or avatar marker).
    dummy_joint: Entity,
}

impl AvatarBody {
    /// An empty body for tests: no parts, no skeleton, no attachment points.
    ///
    /// Its only job is to *be present*, because the resource's presence is what
    /// the rigged / sphere fork keys on — [`adopt_pending_attachments`]
    /// (`crate::rigged_attachments`) seats a worn attachment on the wearer's
    /// attachment-point node when a body is loaded and on the wearer's object
    /// entity when it is not, and it never reads the body itself. Tests of that
    /// fork want the fork, not a hundred megabytes of vendored `character/`.
    #[cfg(test)]
    pub(crate) fn empty_for_test(dummy_joint: Entity) -> Self {
        Self {
            material: Handle::default(),
            parts: Vec::new(),
            joint_locals: Vec::new(),
            joint_parents: Vec::new(),
            rest_world: Vec::new(),
            rest_root_drop: 0.0,
            rest_seat_drop: 0.0,
            attachment_points: HashMap::new(),
            joint_lookup: HashMap::new(),
            joint_is_volume: Vec::new(),
            dummy_joint,
        }
    }

    /// The single shared inert dummy joint every avatar / worn-rig `SkinnedMesh`
    /// binds its palette slots to (Phase 4; see [`Self::dummy_joint`]).
    pub(crate) const fn dummy_joint(&self) -> Entity {
        self.dummy_joint
    }

    /// How many joints the standard skeleton has (the dummy-joint palette
    /// length for a full-skeleton bind).
    pub(crate) const fn skeleton_joint_count(&self) -> usize {
        self.joint_parents.len()
    }

    /// The skeleton joint index a rigged mesh's joint name binds to, resolving a
    /// canonical name or an alias like the base body does (P17.2). `None` for a
    /// name the standard skeleton does not carry.
    pub(crate) fn joint_index(&self, name: &str) -> Option<usize> {
        self.joint_lookup.get(name).copied()
    }

    /// Whether the joint a rigged mesh's `name` binds to is a **collision volume**
    /// (`LEFT_PEC`, `BELLY`, …) rather than a bone — i.e. whether binding it makes
    /// the rig *fitted*, following the shape's volume morphs (P34.3). `false` for a
    /// name the standard skeleton does not carry.
    pub(crate) fn is_collision_volume(&self, name: &str) -> bool {
        self.joint_index(name)
            .is_some_and(|index| self.joint_is_volume.get(index).copied().unwrap_or(false))
    }

    /// The skeleton joint index a raw attachment-point id hangs from and its
    /// fixed local `avatar_lad.xml` offset (Second Life Z-up) — the socket
    /// writer (§5.4) composes the two to place a worn attachment-point node
    /// under the avatar root. `None` for a point the body does not define.
    pub(crate) fn attachment_point(&self, point_id: u8) -> Option<(usize, Transform)> {
        self.attachment_points
            .get(&point_id)
            .map(|point| (point.joint_index, point.offset))
    }

    /// The skeleton joint index a **rigid** base part (the eyeballs) is pinned to,
    /// or `None` for a skinned part or an out-of-range index. The animation driver
    /// (P18.3) uses it to write a rigid part's `GlobalTransform` from its joint's
    /// posed world matrix, since Bevy's transform propagation ran before the driver
    /// overwrote the joint globals.
    pub(crate) fn rigid_joint_index(&self, part: usize) -> Option<usize> {
        match self.parts.get(part)?.binding {
            BodyPartBinding::Rigid(index) => Some(index),
            BodyPartBinding::Skinned { .. } => None,
        }
    }

    /// The joint position overrides a worn rigged mesh `skin` imposes on this
    /// skeleton (R1): its rig-supplied per-joint rest positions, resolved against
    /// the shared skeleton's name lookup and default local transforms. Empty when
    /// the rig ships no joint positions (an unfitted rig). The result is applied by
    /// [`apply_avatar_appearance`] so the mesh deforms undistorted (the reference
    /// viewer's `addAttachmentOverridesForObject`).
    pub(crate) fn joint_overrides(&self, skin: &MeshSkin) -> JointOverrides {
        joint_position_overrides(skin, &self.joint_lookup, &self.joint_locals)
    }
}

/// A resolved attachment point on the shared body (P16.2): the joint index it
/// hangs from and its fixed local offset [`Transform`] from that joint (Second
/// Life Z-up space, so it composes with a linkset child's local transform).
///
/// The reference viewer models each point as a node parented to its skeleton
/// joint at this offset (`avatar_lad.xml`'s `position` / `rotation`); a worn
/// object's own local transform is then relative to that node. The viewer spawns
/// one such node per avatar so a rigid attachment seats where it does there.
#[derive(Debug, Clone, Copy)]
struct BodyAttachmentPoint {
    /// The skeleton joint index this point hangs from.
    joint_index: usize,
    /// The point's fixed local offset from that joint (Second Life Z-up space).
    offset: Transform,
    /// Whether an object worn here stays drawn in mouselook.
    visible_in_first_person: bool,
}

/// One base part's shared render data.
#[derive(Debug)]
struct BodyPart {
    /// The Bevy mesh, shared across avatars (identical un-morphed geometry).
    mesh: Handle<Mesh>,
    /// How the part binds to a skeleton instance's joint entities.
    binding: BodyPartBinding,
    /// Which baked region this part belongs to (for P13.5 visibility).
    region: BodyRegion,
}

/// A base part's skeleton binding, resolved to Bevy render data.
#[derive(Debug)]
enum BodyPartBinding {
    /// A skinned part: shared inverse bindposes plus the skeleton joint indices
    /// its `JOINT_INDEX` attribute maps to (in the part's own table order).
    Skinned {
        /// The shared inverse-bindposes asset, parallel to
        /// [`joint_map`](Self::Skinned::joint_map).
        inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
        /// The skeleton joint index each `JOINT_INDEX` slot refers to; mapped to
        /// this avatar's joint entities to fill `SkinnedMesh.joints`.
        joint_map: Vec<usize>,
    },
    /// A rigid (un-skinned) part parented to the skeleton joint at this index.
    Rigid(usize),
}

/// Startup system: if the avatar asset library loaded, build the shared body
/// render assets and insert them as [`AvatarBody`], so every rigged avatar reuses
/// one mesh / material / inverse-bindposes set. A no-op (leaving avatars as
/// spheres) when no `--viewer-assets` directory was given or it failed to load.
pub fn setup_avatar_body(
    library: Option<Res<AvatarAssetLibrary>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FaceMaterial>>,
    mut bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    let Some(library) = library else {
        return;
    };
    let material = materials.add(inert_face_material(StandardMaterial {
        base_color: BODY_COLOR,
        ..default()
    }));
    let mut parts = Vec::with_capacity(library.parts().len());
    for part in library.parts() {
        let mesh = meshes.add(to_bevy_base_mesh(&part.mesh));
        let binding = match &part.binding {
            LoadedBinding::Skinned(skin) => BodyPartBinding::Skinned {
                inverse_bindposes: bindposes.add(SkinnedMeshInverseBindposes::from(
                    skin.inverse_bindposes.clone(),
                )),
                joint_map: skin.joints.clone(),
            },
            LoadedBinding::Rigid(index) => BodyPartBinding::Rigid(*index),
        };
        parts.push(BodyPart {
            mesh,
            binding,
            region: part.region,
        });
    }
    let skeleton = library.skeleton();
    let part_count = parts.len();
    // The single shared inert dummy joint every avatar / worn-rig `SkinnedMesh`
    // binds to (Phase 4): an identity global that is never written — the
    // GPU-avatar compute overwrites the real palette in `SkinUniforms` directly.
    let dummy_joint = commands
        .spawn((
            Transform::default(),
            GlobalTransform::IDENTITY,
            Visibility::Hidden,
        ))
        .id();
    commands.insert_resource(AvatarBody {
        material,
        parts,
        dummy_joint,
        joint_locals: skeleton.local_transforms().to_vec(),
        joint_parents: skeleton.parents().to_vec(),
        // The unshaped rest world matrices, for seeding socket entities at spawn.
        rest_world: skeleton.deformed_world_matrices(
            &SkeletalDeformations::default(),
            &VolumeDeformations::default(),
            &JointOverrides::default(),
            &AnimationPose::default(),
        ),
        joint_lookup: skeleton.lookup().clone(),
        joint_is_volume: (0..skeleton.len())
            .map(|index| skeleton.is_collision_volume(index))
            .collect(),
        // The rest-shape drop; a malformed skeleton (missing chain joints)
        // falls back to the old pelvis-rest-height plant rather than none.
        rest_root_drop: skeleton
            .body_size_metrics(&SkeletalDeformations::default(), &JointOverrides::default())
            .map_or_else(
                || library.pelvis_height(),
                |metrics| root_drop_from_metrics(&metrics, 0.0, 0.0),
            ),
        // The rest-shape seat drop: the pelvis's rest height above the body root
        // (the sit offset targets the hips, so a seated body drops by this). The
        // pelvis rest height is the same fallback the root drop uses.
        rest_seat_drop: skeleton
            .body_size_metrics(&SkeletalDeformations::default(), &JointOverrides::default())
            .map_or_else(|| library.pelvis_height(), |metrics| metrics.pelvis_local_z),
        attachment_points: library
            .attachment_points()
            .into_iter()
            .map(|(id, info)| {
                (
                    id,
                    BodyAttachmentPoint {
                        joint_index: info.joint_index,
                        // The `avatar_lad.xml` offset lives in the joint's Second
                        // Life Z-up frame — the same frame a linkset child's local
                        // transform uses — so it needs no basis change here (P16.2).
                        offset: Transform {
                            translation: Vec3::new(
                                info.position[0],
                                info.position[1],
                                info.position[2],
                            ),
                            rotation: sl_euler_deg_to_quat(info.rotation_euler_deg),
                            scale: Vec3::ONE,
                        },
                        visible_in_first_person: info.visible_in_first_person,
                    },
                )
            })
            .collect(),
    });
    info!("built rigged avatar body ({part_count} parts)");
}

/// A placeholder sphere avatar's world translation: its region-local position in
/// Bevy space, plus the neighbour-region offset (zero for the root region) so it
/// lands on the right terrain — the sphere counterpart of [`body_root_transform`].
fn sphere_translation(object: &Object, region_offset: Vec3) -> Vec3 {
    let local = sl_to_bevy_vec(&object.motion.position);
    Vec3::new(
        local.x + region_offset.x,
        local.y + region_offset.y,
        local.z + region_offset.z,
    )
}

/// The world [`Transform`] of a rigged avatar body root: the object's position
/// and orientation carried into Bevy's Y-up world by the Second Life → Bevy
/// basis change, lowered by `root_drop` (R23).
///
/// The wire position of an avatar is **not** its pelvis: OpenSim reports the
/// physics-capsule *centre* (`ScenePresence`'s `ground + 0.5 · AvatarHeight`),
/// and the reference viewer assumes the same
/// (`LLVOAvatar::updateCharacter`'s `root_pos.z -= 0.5·mBodySize.z −
/// mPelvisToFoot`, "correct for the fact that the pelvis is not necessarily
/// the center of the agent's physical representation"). `root_drop` is the
/// per-avatar [`root_drop_from_metrics`] of the shape's `computeBodySize`
/// quantities — half the shape-scaled body height, corrected for the pelvis
/// joint sitting `pelvis_local_z` above this root and lifted by any hover.
fn body_root_transform(object: &Object, root_drop: f32, region_offset: Vec3) -> Transform {
    let translation = sl_to_bevy_vec(&object.motion.position);
    Transform {
        // Per-component add/subtract to avoid the `arithmetic_side_effects` lint on
        // the glam `Vec3` operator. `region_offset` places a neighbour region's
        // avatar onto the right terrain (zero for one in the root region).
        translation: Vec3::new(
            translation.x + region_offset.x,
            translation.y - root_drop + region_offset.y,
            translation.z + region_offset.z,
        ),
        rotation: sl_to_bevy_object_rotation(&object.motion.rotation),
        scale: Vec3::ONE,
    }
}

/// A seated avatar's pose **in its seat's local frame**, as a pure Second Life
/// [`Transform`] (no axis swap, no root drop) — the parent-relative wire position
/// and rotation of an avatar `ObjectUpdate` whose `ParentID` is the seat. The seat
/// entity carries the single SL→Bevy basis change for the whole subtree, so
/// `place_seated_avatars` composes this onto the seat's world transform exactly
/// as a linkset child prim at the same offset would compose (`objects.rs`'s child
/// branch). The reference (`LLVOAvatar::sitOnObject`) parents the avatar root at
/// this same seat-relative `rel_pos` / `rel_rot` and applies **no** pelvis / root
/// correction while seated.
///
/// Because no root drop is applied, the shoe / heel-platform offset (R17) — which
/// rides the `pelvis_to_foot` term of the drop ([`root_drop_from_metrics`]) — is
/// **excluded** while seated, matching the reference: its
/// `updateRootPositionAndRotation` takes the `!(isSitting() && getParent())` branch
/// for an object sit and never folds the foot correction in.
fn seated_offset(object: &Object) -> Transform {
    Transform {
        translation: Vec3::new(
            object.motion.position.x,
            object.motion.position.y,
            object.motion.position.z,
        ),
        rotation: sl_rotation_to_quat(&object.motion.rotation),
        scale: Vec3::ONE,
    }
}

/// Drop a seated avatar's seat-relative pose so the **hips** (avatar root) land on
/// the sit target rather than the body root.
///
/// A sit offset targets the avatar root (the `mPelvis` hips), but our anchor is the
/// body root, which sits `seat_drop` (the pelvis's local rest height) below the
/// pelvis. Lower the anchor by `seat_drop` along the **avatar's** up (the sit
/// rotation's local up, so a reclined / tilted seat drops correctly), all in the
/// seat's pure-Second-Life frame — `place_seated_avatars` then composes it onto the
/// seat's world transform. The reference reaches the same placement differently
/// (its `mRoot` *is* the pelvis, so it needs no such drop —
/// `LLVOAvatar::updateRootPositionAndRotation` skips the standing correction while
/// seated).
fn drop_to_hips(offset: Transform, seat_drop: f32) -> Transform {
    // The pelvis-above-root offset, rotated into the sit orientation (pure SL).
    let drop = offset.rotation.mul_vec3(Vec3::new(0.0, 0.0, seat_drop));
    Transform {
        // Per-component subtract to avoid the `arithmetic_side_effects` lint on the
        // glam `Vec3` operator.
        translation: Vec3::new(
            offset.translation.x - drop.x,
            offset.translation.y - drop.y,
            offset.translation.z - drop.z,
        ),
        rotation: offset.rotation,
        scale: offset.scale,
    }
}

/// How far below an avatar's reported wire Z (the physics-capsule centre) its
/// body-root entity is planted (R23), in Second Life Z-up metres.
///
/// The reference (`LLVOAvatar::updateCharacter`) places its `mRoot` — whose
/// pelvis is zeroed under it, so `mRoot` *is* the pelvis — at
/// `reported_z − (0.5·mBodySize.z − mPelvisToFoot) + hover`. Our skeleton
/// instance keeps `mPelvis` at its local rest offset above the body root, so
/// the root sits a further `pelvis_local_z` below the pelvis:
///
/// `drop = 0.5·body_size_z − pelvis_to_foot + pelvis_local_z − hover`
///
/// Net effect matches the reference exactly: the soles land at
/// `reported_z − 0.5·body_size_z + hover` (the `pelvis_to_foot` term cancels
/// out of the sole height). `hover` is the shape's `Hover` visual param
/// ([`AVATAR_HOVER_PARAM`]). The account's hover height (`getHoverOffset()`) is
/// not part of the shape: [`AvatarState::plant_drop`] takes it off the result.
///
/// `pelvis_fixup` is the worn rig's
/// [`JointOverrides::pelvis_fixup`](sl_client_bevy::JointOverrides::pelvis_fixup)
/// — a mesh body uploaded with a pelvis offset asks its wearer to stand that
/// much higher. The reference keeps it out of `updateCharacter` entirely and
/// adds it in `LLVOAvatar::getRenderPosition`, but the effect is the same Z
/// shift of the planted body, so it folds into the drop beside `hover` rather
/// than as a second offset applied later.
fn root_drop_from_metrics(metrics: &BodySizeMetrics, hover: f32, pelvis_fixup: f32) -> f32 {
    0.5 * metrics.body_size_z - metrics.pelvis_to_foot + metrics.pelvis_local_z
        - hover
        - pelvis_fixup
}

/// The `Hover` visual param id (`avatar_lad.xml` id 11001, the reference's
/// `AVATAR_HOVER`): a transmitted shape slider that raises / lowers the whole
/// avatar relative to the ground, added to the root plant (R23).
const AVATAR_HOVER_PARAM: i32 = 11001;

/// What `SL_VIEWER_VOLUME_FOCUS` asks [`focus_camera_on_volume_shape`] to
/// frame, read once when the App is built.
#[derive(Resource, Debug, Clone, PartialEq)]
pub(crate) struct VolumeFocus {
    /// The agent id to frame (the variable set to an id), or `None` for
    /// whichever avatar is displaced most (the variable set to `1`).
    pinned: Option<String>,
    /// How far back to stand, metres (`SL_VIEWER_CAMERA_DISTANCE`, default
    /// 3 m).
    distance: f32,
}

impl VolumeFocus {
    /// The focus the environment asks for, or `None` when the switch is off
    /// (unset or empty).
    fn from_env() -> Option<Self> {
        let setting = std::env::var("SL_VIEWER_VOLUME_FOCUS").ok()?;
        if setting.is_empty() {
            return None;
        }
        Some(Self {
            pinned: (setting != "1").then_some(setting),
            distance: std::env::var("SL_VIEWER_CAMERA_DISTANCE")
                .ok()
                .and_then(|raw| raw.parse::<f32>().ok())
                .unwrap_or(3.0),
        })
    }
}

/// A debug affordance (env `SL_VIEWER_VOLUME_FOCUS`): aim the fly-camera at the
/// avatar whose shape displaces its **collision volumes** the most (P34.3 / P34.4),
/// from a few metres back — the counterpart of
/// `focus_camera_on_particles`.
///
/// The displacement moves only a worn *fitted* rigged mesh, and only as far as the
/// wearer's own shape sliders take them. That was a real obstacle for the P34.3
/// morph pass, which a slim, near-default shape barely engages: it displaces its
/// volumes by millimetres and shows nothing however hard the effect is amplified, so
/// a live check needed the most extreme shape *present in the region*, rarely the
/// agent's own — this finds it. The P34.4 skeletal pass is less picky (every avatar
/// has a height and a thickness, and the inherited delta is a *fraction* of the
/// volume's own size), but the same ranking still picks the clearest subject.
/// `SL_VIEWER_CAMERA_DISTANCE` sets how far back to stand (default 3 m).
///
/// Runs after the fly-camera (so it overrides the login snap and the input pose).
pub(crate) fn focus_camera_on_volume_shape(
    avatars: AvatarRig,
    roots: Query<&GlobalTransform>,
    mut mode: ResMut<sl_viewer_world_api::CameraMode>,
    mut camera: Query<
        (&mut Transform, &mut sl_viewer_world_api::CameraRig),
        With<sl_viewer_world_api::ViewerCamera>,
    >,
    focus: Res<VolumeFocus>,
    mut framed: Local<bool>,
) {
    // Frame the subject **once**, then leave the camera alone: re-aiming every frame
    // would pin the fly-camera (no flying around the avatar to inspect it) and, worse,
    // would jump to a different avatar the moment the `V` toggle zeroes every
    // displacement and the "most displaced" pick changes.
    if *framed {
        return;
    }
    // `SL_VIEWER_VOLUME_FOCUS=1` frames whichever avatar is displaced most; set it to
    // an **agent id** instead to pin the subject.
    let pinned = focus.pinned.as_deref();
    // The pinned avatar, else the one with the largest total displacement (summed
    // over every volume, the scale deltas and the position deltas in metres alike —
    // both move a mesh body).
    let Some((agent, score)) = avatars
        .state
        .volume_deformations
        .iter()
        .filter(|(agent, _)| pinned.is_none_or(|id| agent.uuid().to_string() == id))
        .map(|(&agent, volumes)| (agent, volume_displacement_score(volumes)))
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
    else {
        return;
    };
    // Aim at the avatar's **chest joint**, not its body-root anchor: the joint is
    // where the posed skeleton (and therefore the rendered mesh body) actually is,
    // and its world rotation gives the direction the avatar faces. The anchor's
    // rotation is not a reliable basis for that.
    // Resolve the chest world from a one-shot rest solve of the shaped skeleton
    // (Phase 4 removed the joint entities), composed with the avatar-root global
    // — its translation is chest height, its rotation the avatar's facing.
    let Some(global) = avatars.body.as_ref().and_then(|body| {
        let index = body.joint_index("mChest")?;
        let root = avatars.state.body_root_of(agent)?;
        let root_global = roots.get(root).ok()?;
        let deform = avatars.state.deformations(agent)?;
        let overrides = avatars
            .state
            .effective_joint_overrides(agent)
            .unwrap_or_default();
        let world = avatars
            .library
            .as_deref()?
            .skeleton()
            .deformed_world_matrices(
                deform,
                &VolumeDeformations::default(),
                &overrides,
                &AnimationPose::default(),
            );
        let chest_sl = world.get(index)?;
        Some(GlobalTransform::from(Transform::from_matrix(
            root_global.to_matrix().mul_mat4(chest_sl),
        )))
    }) else {
        return;
    };
    let Ok((mut transform, mut rig)) = camera.single_mut() else {
        return;
    };
    let distance = focus.distance;
    // Stand off the avatar's own forward (its Second Life +X, carried into Bevy by
    // the joint's world rotation) at chest height, looking back at the chest. A
    // degenerate forward (a joint whose facing flattens to nothing) falls back to
    // world +X, so the camera never ends up *inside* the avatar seeing nothing.
    let target = global.translation();
    let forward = global.rotation().mul_vec3(Vec3::X);
    let flat = Vec3::new(forward.x, 0.0, forward.z)
        .try_normalize()
        .unwrap_or(Vec3::X);
    let eye = Vec3::new(
        target.x + flat.x * distance,
        target.y + 0.2,
        target.z + flat.z * distance,
    );
    info!(
        "volume focus: framing {agent} (displacement score {score:.4}) \
         at chest {target:?} from {eye:?}; the camera is yours from here — press V to \
         toggle the collision-volume displacement (P34.3 / P34.4)"
    );
    // Switch to flycam (the only mode whose pose a system may write; the others
    // recompute it) and seed the rig aim so the flycam driver reproduces the look.
    *mode = sl_viewer_world_api::CameraMode::Flycam;
    let look = Vec3::new(target.x - eye.x, target.y - eye.y, target.z - eye.z);
    rig.aim_along(look);
    *transform = Transform::from_translation(eye).looking_at(target, Vec3::Y);
    *framed = true;
}

/// How much a resolved shape displaces an avatar's collision volumes in total — the
/// ranking [`focus_camera_on_volume_shape`] picks its subject by. Sums the magnitude
/// of every volume's scale and position delta.
fn volume_displacement_score(volumes: &VolumeDeformations) -> f32 {
    volumes
        .iter()
        .map(|(_name, deform)| {
            Vec3::from_array(deform.scale).length() + Vec3::from_array(deform.position).length()
        })
        .sum()
}

/// The live A/B state of the shape's collision-volume displacement (P34.3 morph
/// pass + P34.4 skeletal inheritance): the gain every resolved
/// [`VolumeDeformations`] is scaled by.
///
/// A resource rather than a plain env read so the effect can be toggled **during a
/// session** ([`toggle_volume_morphs`], the `V` key). Two logins can never be
/// compared honestly — the sun has moved, the scene has streamed differently, and
/// (on a live grid) the other avatars in the region are different people — so the
/// only sound A/B of an avatar-shaping effect is one taken on the same avatar, in
/// the same frame sequence, with a switch flipped.
#[derive(Resource, Debug, Clone, Copy)]
pub struct VolumeMorphGain {
    /// The multiplier on every volume displacement: `1` is faithful, `0` reproduces
    /// the rest volumes an avatar had before either pass existed, and a large value
    /// exaggerates a shape whose real displacements are only centimetres.
    pub(crate) gain: f32,
}

impl Default for VolumeMorphGain {
    fn default() -> Self {
        Self {
            gain: volume_morph_gain(),
        }
    }
}

/// The `V` key: toggle the shape's collision-volume displacement between faithful
/// (`1`) and off (`0`) and re-resolve every avatar's appearance, so the effect can
/// be seen appearing and disappearing on one avatar, live (P34.3 / P34.4).
///
/// The volume displacement moves only a worn *fitted* mesh body, so this is the one
/// way to watch the effect land on a real avatar without trusting a cross-login
/// screenshot pair.
pub fn toggle_volume_morphs(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut gain: ResMut<VolumeMorphGain>,
    mut state: ResMut<AvatarState>,
) {
    if !keyboard.just_pressed(KeyCode::KeyV) {
        return;
    }
    gain.gain = if gain.gain > 0.5 { 0.0 } else { 1.0 };
    info!(
        "collision-volume displacement {} (gain {}) — the shape's volume morphs \
         (P34.3) and the skeletal params' inherited bone scale (P34.4)",
        if gain.gain > 0.5 { "ON" } else { "OFF" },
        gain.gain
    );
    // Re-resolve every avatar's shape with the new gain.
    let agents: Vec<AgentKey> = state.appearances.keys().copied().collect();
    state.appearance_dirty.extend(agents);
}

/// The debug A/B gain (env `SL_VIEWER_VOLUME_MORPH_GAIN`, default `1`) applied to
/// the shape's collision-volume displacements (P34.3 / P34.4) — `0` leaves every
/// volume at its `avatar_skeleton.xml` rest transform, reproducing the rigged-mesh
/// body that ignores the shape sliders entirely; a large value exaggerates them.
///
/// The displacements are centimetres, and they move *only* a worn rigged mesh (the
/// system body is not skinned to the collision volumes), so an exaggerated gain is
/// the only way to *see* on a live avatar that the accumulation reaches a mesh body
/// at all — the counterpart of the reference viewer's `physics_test` switch, ported
/// as `SL_VIEWER_PHYSICS_TEST` for the same reason. A malformed value is ignored.
fn volume_morph_gain() -> f32 {
    std::env::var("SL_VIEWER_VOLUME_MORPH_GAIN")
        .ok()
        .and_then(|raw| raw.parse::<f32>().ok())
        .filter(|gain| gain.is_finite())
        .unwrap_or(1.0)
}

/// Spawn one base part's render entity into a skeleton instance: a `SkinnedMesh`
/// under the body root for a skinned part, or a plain mesh parented to a single
/// joint for a rigid part. A part whose joints cannot be resolved is skipped.
///
/// Each spawned entity carries an [`AvatarBodyPart`] marker (its `agent` and part
/// `index`) so [`apply_avatar_appearance`] can later swap in a morphed mesh.
fn spawn_body_part(
    part: &BodyPart,
    index: usize,
    agent: AgentKey,
    body: &AvatarBody,
    root: Entity,
    commands: &mut Commands,
) {
    let material = &body.material;
    let rest_world = &body.rest_world;
    let marker = AvatarBodyPart {
        agent,
        part: index,
        region: part.region,
    };
    // The skirt is hidden until an appearance says a skirt is worn; every other
    // region shows by default, hidden only if a worn attachment replaces it. The
    // per-frame [`apply_avatar_part_visibility`] keeps this current; the initial
    // value only avoids a one-frame flash of an un-worn skirt.
    let initial = match part.region {
        BodyRegion::Skirt => Visibility::Hidden,
        _other => Visibility::Inherited,
    };
    match &part.binding {
        BodyPartBinding::Skinned {
            inverse_bindposes,
            joint_map,
        } => {
            // The canonical skeleton joint index of each palette slot, for the
            // GPU-avatar real-skin resolver (`crate::gpu_avatars::GpuSkinBinding`):
            // the part's own `joint_map`. A slot whose index does not fit `u32`
            // (never in a real skeleton) drops the whole binding below.
            let canonical: Option<Vec<u32>> = joint_map
                .iter()
                .map(|&index| u32::try_from(index).ok())
                .collect();
            // Phase 4: every palette slot binds to the single shared dummy joint
            // — the GPU compute overwrites the real palette in place, so the
            // skinned entities carry no per-avatar joint entities at all.
            let part_joints = vec![body.dummy_joint; joint_map.len()];
            let mut spawned = commands.spawn((
                Mesh3d(part.mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::default(),
                initial,
                SkinnedMesh {
                    inverse_bindposes: inverse_bindposes.clone(),
                    joints: part_joints,
                },
                // Frustum culling is driven by the GPU-computed posed AABB
                // (`crate::gpu_avatars::stage::apply_gpu_avatar_bounds`): a
                // skinned mesh's bind-pose bounds do not track the posed/animated
                // vertices — and after Phase 4 every skin binds to a single dummy
                // joint, so Bevy's computed skin AABB is meaningless — so the
                // real posed bound is read back from the compute pass and set on
                // this entity's `Aabb` instead of opting culling out.
                ChildOf(root),
                marker,
                // Reusable avatar identity: a ray hitting this part resolves to
                // its wearer. See [`AvatarPickTarget`].
                AvatarPickTarget { agent },
            ));
            if let Some(canonical) = canonical {
                spawned.insert(crate::gpu_avatars::GpuSkinBinding {
                    slot: sl_viewer_world_api::PoseSlotKey::Avatar(agent),
                    canonical: std::sync::Arc::from(canonical),
                });
            }
        }
        BodyPartBinding::Rigid(joint_index) => {
            // Skip a rigid part whose joint the skeleton lacks; the part hangs
            // off the avatar root and the pose driver's socket writer places it
            // at its posed joint each frame (Phase 4 §5.4).
            if *joint_index >= body.joint_parents.len() {
                return;
            }
            // Seed the rigid part at its unshaped rest joint world so it sits in
            // place (eyes in the head, not at the root) from frame 1; the socket
            // writer refines it to the shaped/animated pose each frame.
            let rest_transform = rest_world
                .get(*joint_index)
                .copied()
                .map_or_else(Transform::default, Transform::from_matrix);
            commands.spawn((
                Mesh3d(part.mesh.clone()),
                MeshMaterial3d(material.clone()),
                rest_transform,
                initial,
                // A rigid part (eyeballs) is a plain mesh placed at its socket
                // joint each frame, so Bevy's own `CalculateBounds` gives it a
                // correct posed AABB at that transform — no cull opt-out needed
                // (Phase 5 retired the skinned parts' `NoFrustumCulling` too).
                ChildOf(root),
                marker,
                // Reusable avatar identity: a ray hitting this part resolves to
                // its wearer. See [`AvatarPickTarget`].
                AvatarPickTarget { agent },
            ));
        }
    }
}

/// The placeholder UV-sphere mesh (radius [`AVATAR_SPHERE_RADIUS`]).
fn placeholder_sphere_mesh() -> Mesh {
    Sphere::new(AVATAR_SPHERE_RADIUS)
        .mesh()
        .uv(SPHERE_SECTORS, SPHERE_STACKS)
}

/// Float each rigged avatar's name tag just above its skeleton's head top,
/// every frame (the spawn-time `BODY_TAG_HEIGHT` guess sits *in* the head of
/// a tall mesh body — the reference anchors the tag above the actual head).
///
/// **Frame:** the body root carries the whole Second Life → Bevy basis change
/// ([`sl_viewer_kit::coords::sl_to_bevy_object_rotation`], a `-90°` turn about `X`),
/// so its child subtree — the skeleton — is in **Second Life space**: `+Z`
/// up. The head top is the joints' `z` span top, grown past the head joint to
/// the crown (`HEAD_TOP_MARGIN`) and quantised to a 1 cm grid so idle
/// breathe/sway cannot churn the tag target every frame.
///
/// The standing extent comes from the analytic
/// [`BevySkeleton::body_size_metrics`](sl_client_bevy::BevySkeleton::body_size_metrics)
/// — the reference's sole-to-head-top height resolved from the avatar's
/// appearance deformation and rig overrides — so no per-joint entity read is
/// needed (Phase 4 removes the joint entities).
pub fn fit_avatar_tag_heights(
    avatars: Res<AvatarState>,
    library: Option<Res<AvatarAssetLibrary>>,
    mut tags: Query<&mut NameTag>,
) {
    let Some(library) = library else {
        return;
    };
    let skeleton = library.skeleton();
    for (agent, _anchor, _tag) in avatars.labelled_avatars() {
        let Some(deform) = avatars.deformations(agent) else {
            continue;
        };
        let overrides = avatars.effective_joint_overrides(agent).unwrap_or_default();
        // The reference sole-to-head-top standing height (Second Life Z-up
        // metres above the avatar root), grown to the crown and quantised to a
        // 1 cm grid so idle breathe/sway cannot churn the tag target.
        let Some(metrics) = skeleton.body_size_metrics(deform, &overrides) else {
            continue;
        };
        let quantise = |value: f32| (value * 100.0).round() / 100.0;
        let top = quantise(metrics.body_size_z + HEAD_TOP_MARGIN);
        if let Some(label) = avatars.label_of(agent)
            && let Ok(mut tag) = tags.get_mut(label)
        {
            // `top` already carries the crown margin; a small extra clearance
            // approximates the reference's 0.17×height ellipsoid offset
            // (the +25 px screen lift rides in the tag mesh itself).
            let desired = top + 0.1;
            if (tag.tag_height - desired).abs() > 0.05 {
                tag.tag_height = desired;
            }
            // The head-following placement: the posed head joint, plus the
            // reference's share of the body height above it
            // (`NAMETAG_VERT_OFFSET_WEIGHT`).
            let head = avatars.head_socket_of(agent);
            let clearance = quantise(metrics.body_size_z * NAMETAG_VERT_OFFSET_WEIGHT);
            if tag.head != head {
                tag.head = head;
            }
            if (tag.head_clearance - clearance).abs() > 0.005 {
                tag.head_clearance = clearance;
            }
        }
    }
}

/// The placeholder material (opaque soft blue).
fn placeholder_material() -> FaceMaterial {
    inert_face_material(StandardMaterial {
        base_color: AVATAR_COLOR,
        ..default()
    })
}

/// The coarse (minimap) position of an avatar as a Bevy translation.
///
/// A [`CoarseLocation`] is a whole-metre position relative to the region's
/// south-west corner (`x`/`y` in `0`–`255`, `z` already in metres), carried into
/// Bevy's Y-up world by the Second Life → Bevy [axis map](sl_viewer_kit::coords). It sits
/// in the root region's frame like the objects in [`objects`](sl_viewer_world_objects::objects) —
/// no multi-region origin offset yet.
fn coarse_translation(location: &CoarseLocation, offset_east: f32, offset_north: f32) -> Vec3 {
    let position = sl_client_bevy::Vector {
        x: offset_east + f32::from(location.x),
        y: offset_north + f32::from(location.y),
        z: f32::from(location.z),
    };
    sl_to_bevy_vec(&position)
}

impl AvatarPlaceholderAssets {
    /// The shared placeholder mesh and material handles, building them on first
    /// use.
    fn handles(
        &mut self,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<FaceMaterial>,
    ) -> (Handle<Mesh>, Handle<FaceMaterial>) {
        let built = self.assets.get_or_insert_with(|| AvatarAssets {
            mesh: meshes.add(placeholder_sphere_mesh()),
            material: materials.add(placeholder_material()),
        });
        (built.mesh.clone(), built.material.clone())
    }
}

/// Give every undressed [`AvatarSphere`] the shared placeholder mesh and
/// material.
///
/// The spawn path records *that* an avatar is showing a placeholder — the
/// marker component — and this is the only place that knows what a placeholder
/// looks like. Splitting it this way is what lets the avatar bookkeeping and
/// the three systems that drive it stay clear of the render stores: a mesh
/// handle and a material handle are built from [`Assets<Mesh>`] and
/// [`Assets<FaceMaterial>`] and mean nothing to the layer that tracks agents.
///
/// Ordered after the spawning systems, so a sphere is dressed in the frame it
/// appears (the `.after` edges make Bevy flush their commands first).
pub(crate) fn dress_avatar_spheres(
    undressed: Query<Entity, (With<AvatarSphere>, Without<Mesh3d>)>,
    mut assets: ResMut<AvatarPlaceholderAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<FaceMaterial>>,
    mut commands: Commands,
) {
    if undressed.is_empty() {
        return;
    }
    let (mesh, material) = assets.handles(&mut meshes, &mut materials);
    for sphere in &undressed {
        commands
            .entity(sphere)
            .insert((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
    }
}

/// Spawn the floating world-space name-tag billboard for `agent`, anchored
/// to `anchor`, floating `tag_height` metres above it, and pulled toward
/// the camera by `pull_radius` metres so the avatar's own body cannot
/// occlude it ([`sl_viewer_world_objects::name_tag_billboard`]).
fn spawn_label(
    state: &AvatarState,
    agent: AgentKey,
    anchor: Entity,
    tag_height: f32,
    pull_radius: f32,
    commands: &mut Commands,
) -> Entity {
    commands
        .spawn((
            name_tag_render_bundle(pull_radius),
            // The initial content: the resolved (or provisional) name as a
            // plain white line; the content composer refines it.
            TagContent::plain_name(state.label_text(agent)),
            // The head to follow, and how far above it, are filled in by
            // `fit_avatar_tag_heights` once the skeleton is shaped.
            NameTag {
                anchor,
                tag_height,
                head: None,
                head_clearance: 0.0,
            },
            // The name tag is a pick target for its avatar (a click on it is a
            // click on the avatar, matching the reference) — resolved by the
            // `NameTagHitTest` rect test the world pick runs beside the ID
            // target, which does not draw the custom tag meshes.
            AvatarPickTarget { agent },
        ))
        .id()
}

/// Spawn a placeholder sphere and its floating name tag for `agent` at
/// `translation`, returning both entities.
///
/// The sphere is spawned as a *marked position* — [`AvatarSphere`] and a
/// transform — and carries no render handles. [`dress_avatar_spheres`] attaches
/// the shared mesh and material afterwards, which is what keeps the whole
/// spawn path (and the three systems that drive it) free of
/// [`Assets<Mesh>`] / [`Assets<FaceMaterial>`] and of the placeholder-asset
/// resource itself.
fn spawn_sphere(
    state: &AvatarState,
    agent: AgentKey,
    translation: Vec3,
    commands: &mut Commands,
) -> AvatarEntities {
    let sphere = commands
        .spawn((
            Transform::from_translation(translation),
            // Spelled out rather than left to `Mesh3d`'s required components,
            // which no longer arrive with the spawn: the visibility filters
            // (`hide_suppressed_avatars` and the derender hand-off below) must
            // see a sphere from the frame it appears, dressed or not.
            Visibility::default(),
            AvatarSphere,
            AvatarAnchor,
            // Avatars are dynamic content for reflection probes: this whole
            // subtree (here just the placeholder sphere) rides the dynamic
            // probe layer, so local probes capture it only when the setting
            // includes dynamic content (the object entity's own `Propagate`
            // does not reach here — the avatar body is a separate root).
            Propagate(dynamic_render_layers()),
            // The whole sphere *is* the avatar here, so a ray that hits it
            // resolves straight to this agent.
            AvatarPickTarget { agent },
        ))
        .id();
    let label = spawn_label(
        state,
        agent,
        sphere,
        AVATAR_SPHERE_RADIUS + NAME_TAG_GAP,
        AVATAR_SPHERE_RADIUS,
        commands,
    );
    AvatarEntities {
        anchor: sphere,
        label,
    }
}

/// Spawn a rigged base body for `agent` from the shared [`AvatarBody`]
/// assets: a fresh joint-entity skeleton instance under a body-root anchor,
/// with each base part skinned or pinned to it, plus the floating name tag.
///
/// Returns the pair of avatar entities, the fresh joint-entity list (in joint
/// order), and the attachment-point node entities (keyed by raw point id),
/// which the caller records so a worn attachment can be parented to the right
/// joint at its stored offset (P16.1/P16.2).
fn spawn_body(
    state: &AvatarState,
    agent: AgentKey,
    object: &Object,
    body: &AvatarBody,
    region_offset: Vec3,
    commands: &mut Commands,
) -> (AvatarEntities, HashMap<u8, Entity>, Entity) {
    let root_drop = state.plant_drop(agent, body.rest_root_drop);
    let root = commands
        .spawn((
            body_root_transform(object, root_drop, region_offset),
            Visibility::default(),
            AvatarAnchor,
            // Avatars are dynamic content for reflection probes: propagate the
            // dynamic probe layer to the whole body-part / worn-attachment
            // subtree hanging off this body root (a separate root, so the
            // object entity's own `Propagate` does not reach it). A worn
            // attachment carries its own `Propagate` and so overrides this with
            // the static-geometry layer — acceptable, and only visible when the
            // dynamic-content setting is off.
            Propagate(dynamic_render_layers()),
        ))
        .id();
    // Phase 4: no per-avatar joint entities are spawned — each skinned base
    // part binds its palette slots to the single shared dummy joint and is
    // GPU-posed in place (`crate::gpu_avatars`).
    for (index, part) in body.parts.iter().enumerate() {
        spawn_body_part(part, index, agent, body, root, commands);
    }
    // One attachment-point node per point, hanging off the avatar root at the
    // fixed `avatar_lad.xml` offset (Phase 4 §5.4). A worn attachment then
    // parents to the node for its point and carries only its own local
    // transform; the socket writer places the node at its joint each frame,
    // matching the reference viewer's joint → attachment-point → object chain.
    let attachment_nodes: HashMap<u8, Entity> = body
        .attachment_points
        .iter()
        .filter_map(|(&point_id, point)| {
            // Skip a point whose joint the skeleton lacks.
            if point.joint_index >= body.joint_parents.len() {
                return None;
            }
            // Seed the node at its unshaped rest joint × the fixed offset, so
            // it sits at the joint from frame 1 (the socket writer refines it
            // to the shaped/animated pose once the appearance resolves).
            let initial = body
                .rest_world
                .get(point.joint_index)
                .map_or(point.offset, |world| {
                    Transform::from_matrix(world.mul_mat4(&point.offset.to_matrix()))
                });
            let node = commands
                .spawn((
                    initial,
                    Visibility::default(),
                    AttachmentPointNode {
                        visible_in_first_person: point.visible_in_first_person,
                    },
                    ChildOf(root),
                ))
                .id();
            Some((point_id, node))
        })
        .collect();
    // The camera's head-focus socket (Phase 4 §5.4): a root child whose
    // local `Transform` the socket writer sets to the posed `mHead` joint
    // each frame, so the camera holds the animated head without a head joint
    // entity. Seeded at the unshaped rest `mHead` world so the camera focuses
    // the head — never the avatar root/feet — from frame 1, before the pose
    // driver first runs (the feet-then-jump fix).
    let head_local = body
        .joint_index("mHead")
        .and_then(|index| body.rest_world.get(index).copied())
        .map_or_else(Transform::default, Transform::from_matrix);
    let head_socket = commands
        .spawn((head_local, Visibility::default(), ChildOf(root)))
        .id();
    // (The old invisible pick-collider box is gone: the GPU ID-buffer
    // pick — `sl_viewer_world_view::gpu_pick` — picks the drawn, GPU-posed pixels
    // directly, so no rigid stand-in volume is needed.)
    // A rigged body is roughly half a metre across at head height — the
    // camera pull that keeps the avatar's own head from occluding its tag.
    let label = spawn_label(state, agent, root, BODY_TAG_HEIGHT, 0.5, commands);
    (
        AvatarEntities {
            anchor: root,
            label,
        },
        attachment_nodes,
        head_socket,
    )
}

/// Spawn or move a full-object avatar (`pcode` 47): its rigged base body when
/// the [`AvatarBody`] assets are loaded, else the placeholder sphere.
///
/// A full object supersedes any coarse placeholder for the same agent (the
/// object position is precise), so an existing coarse sphere is despawned.
fn apply_object(
    state: &mut AvatarState,
    object: &Object,
    body: Option<&AvatarBody>,
    own: Option<AgentKey>,
    commands: &mut Commands,
) {
    let agent = AgentKey::from(object.full_id.uuid());
    let scoped = object.scoped_id();
    // The **own** avatar is authoritative in the root region (the scene
    // origin) only. A non-root circuit that streams it — most notably the
    // destination during a deferred-teardown teleport handshake, which begins
    // streaming our full object as soon as we send `CompleteAgentMovement`,
    // *before* the commit shifts the origin — reports it in that region's
    // frame. Applying that update would offset the body by a whole inter-
    // region delta (`region_offset` below) and the camera, following it, would
    // leave the visible world: the "own avatar vanishes on a slow / failed
    // teleport, and snaps back on the next move" bug. Ignore an own-avatar
    // update whose region is not the current origin; the root region's stream
    // (and, on commit, the shifted origin) place it correctly.
    if own == Some(agent)
        && state
            .origin
            .is_some_and(|origin| origin != object.region_handle)
    {
        return;
    }
    // A neighbour region's avatar is offset onto the right terrain, exactly
    // like the coarse dots and world objects (zero for the root region).
    let region_offset = region_offset_bevy(object.region_handle, state.origin);
    state.seed_from_name_values(agent, object);
    // The authoritative motion the P31.4 dead-reckoner (`drive_avatar_motion`)
    // extrapolates between updates; re-inserted on every update so its change
    // detection reseeds the prediction. A rigged body root carries the object
    // rotation, a placeholder sphere does not.
    let avatar_motion = AvatarMotion::from_object(object, body.is_some());
    // Seated on an object? A non-zero `ParentID` means this avatar's wire
    // position / rotation are **relative to the seat**, not region-local, and
    // it rides the seat. Record the seat + seat-relative pose so
    // `place_seated_avatars` drives the anchor from the seat's live world
    // transform; a `ParentID` of zero (a stand) clears it, restoring region
    // placement. Self and others alike — several avatars can share one seat.
    let seated = object.parent_id.get() != 0;
    if seated {
        state.seated.insert(
            agent,
            SeatedTarget {
                seat: object.scoped_parent_id(),
                offset: seated_offset(object),
            },
        );
    } else {
        state.seated.remove(&agent);
    }
    // A precise full object takes over from any coarse dot for this agent.
    if let Some(entities) = state.coarse.remove(&agent) {
        despawn_avatar(entities, commands);
    }
    state.coarse_region.remove(&agent);
    if let Some(anchor_entity) = state.objects.get(&agent).map(|existing| existing.anchor) {
        // The avatar may be arriving under a **new** scoped id — the same agent
        // streamed by the region it moved into (a neighbour teleport or a
        // crossing). Its attachments there name that id as their parent, so the
        // agent's mapping moves to it; the old id is the session's superseded
        // copy, whose `ObjectRemoved` then finds nothing mapped.
        state.rekey_avatar(agent, scoped);
        let mut anchor = commands.entity(anchor_entity);
        anchor.insert(avatar_motion);
        if seated {
            // The seat owns the anchor's world pose; just tag it so
            // `place_seated_avatars` drives it and the dead-reckoner leaves it
            // be. The transform is written each frame from the seat, so none is
            // set here. Sitting again ends a lost seat's hold.
            anchor
                .insert(Seated)
                .remove::<sl_viewer_world_api::SeatLost>();
        } else {
            // Move the existing anchor: a body root gets the full position +
            // orientation transform, a sphere just its translation. Standing up
            // drops the seated tag so the dead-reckoner resumes.
            let transform = match body {
                Some(body) => {
                    let root_drop = state.plant_drop(agent, body.rest_root_drop);
                    body_root_transform(object, root_drop, region_offset)
                }
                None => Transform::from_translation(sphere_translation(object, region_offset)),
            };
            // `set_if_neq` via `entry`, NOT a plain `insert`: the simulator
            // streams updates for the own avatar continuously even when it
            // stands still, and re-inserting an identical Transform marks it
            // changed — which re-propagated the whole avatar subtree and
            // woke the pose gate every frame (the "anchor wake, delta 0"
            // signature in the gate meter).
            anchor
                .entry::<Transform>()
                .and_modify(move |mut existing| {
                    existing.set_if_neq(transform);
                })
                .or_insert(transform);
            anchor.remove::<Seated>();
        }
        return;
    }
    state.request_name(agent);
    let entities = match body {
        Some(body) => {
            let (entities, attachment_nodes, head_socket) =
                spawn_body(state, agent, object, body, region_offset, commands);
            // Record the per-point attachment nodes so a worn attachment can be
            // seated at the right joint offset once it arrives (P16.2), plus
            // the camera's head-focus socket. The head socket's presence is the
            // rigged-avatar marker (Phase 4 removed the joint entities).
            state.attachment_nodes.insert(agent, attachment_nodes);
            let _prev = state.head_sockets.insert(agent, head_socket);
            entities
        }
        None => spawn_sphere(
            state,
            agent,
            sphere_translation(object, region_offset),
            commands,
        ),
    };
    commands.entity(entities.anchor).insert(avatar_motion);
    if seated {
        // A freshly-streamed avatar that is already seated: tag it so
        // `place_seated_avatars` drives its world pose from the seat.
        commands.entity(entities.anchor).insert(Seated);
    }
    // Seed the seat drop with the rest pelvis height for a rigged body, so a
    // seated body lands hips-on-target before its own appearance resolves (a
    // sphere has no skeleton, so no drop — its centre sits on the target).
    if let Some(body) = body {
        state.seat_drops.entry(agent).or_insert(body.rest_seat_drop);
    }
    state.by_scoped.insert(scoped, agent);
    state.objects.insert(agent, entities);
    debug!(
        "spawned avatar for {agent} ({} tracked)",
        state.objects.len()
    );
}

/// Despawn the **body** this viewer built for `agent`, because the agent is
/// no longer to be drawn — derendered (`viewer-derender-blacklist`) or hidden
/// by the friends-only filter (`viewer-render-friends-only`) — and put the
/// cheap coarse placeholder in its place, hidden, at `at`.
///
/// The hand-off is the whole point of the `at` argument. Presence and
/// rendering are separate concerns here: the radar and the minimap track an
/// avatar through whatever entity represents it, so if the body simply
/// vanished the avatar would be **absent** until the next
/// `CoarseLocationUpdate` (up to a second later) spawned a dot — and the
/// radar, sweeping in between, would report a leave and then an enter, plus
/// the range-crossing alerts that go with them. Swapping body for
/// placeholder in the same frame keeps the agent continuously present; only
/// its visibility changes.
///
/// The per-agent name / appearance bookkeeping stays too: it costs nothing,
/// is invisible, and makes coming back cheap. A no-op for an avatar that has
/// no body (a coarse-only one already has the placeholder).
pub(crate) fn derender_agent(
    state: &mut AvatarState,
    agent: AgentKey,
    at: Option<Vec3>,
    commands: &mut Commands,
) {
    let scoped = state
        .by_scoped
        .iter()
        .find(|(_scoped, tracked)| **tracked == agent)
        .map(|(scoped, _tracked)| *scoped);
    let Some(scoped) = scoped else {
        return;
    };
    state.remove_object(scoped, commands);
    // Hand over to a placeholder, unless a coarse dot already stands in.
    // Spawned hidden: `hide_suppressed_avatars` would hide it a moment later
    // anyway, and a frame of a visible sphere where a body just was is
    // exactly the flicker this feature must not produce. It is cleaned up
    // like any other dot — `apply_object` despawns it when a full body takes
    // over again.
    if let Some(at) = at
        && !state.coarse.contains_key(&agent)
    {
        let entities = spawn_sphere(state, agent, at, commands);
        commands.entity(entities.anchor).insert(Visibility::Hidden);
        state.coarse.insert(agent, entities);
    }
}

/// Reconcile the coarse-only avatar placeholders with one region's
/// `CoarseLocationUpdate`: spawn/move a sphere for every coarse avatar that is
/// not already a full object (and is not the agent's own `you` entry), and
/// despawn any coarse placeholder **from this region** that has dropped out of
/// its list.
///
/// `region` is the region these locations belong to and `origin` the scene
/// origin (the agent's own region); a neighbour region's coarse `x`/`y` are
/// relative to *its* south-west corner, so its dots are offset by
/// `region − origin` (mirroring the terrain placement) to land on the right
/// neighbour terrain (R24). The reconcile is scoped to `region`, so a
/// neighbour's update never despawns another region's dots — and an empty
/// update for a region (emitted when it is disabled) drops exactly its dots.
fn apply_coarse(
    state: &mut AvatarState,
    region: RegionHandle,
    origin: Option<RegionHandle>,
    own: Option<AgentKey>,
    locations: &[CoarseLocation],
    you: Option<usize>,
    commands: &mut Commands,
) {
    // The neighbour region's south-west corner relative to the scene origin, in
    // Second Life east/north metres (0 for the root region itself).
    let (region_x, region_y) = region.global_coordinates();
    let (origin_x, origin_y) = origin.unwrap_or(region).global_coordinates();
    let offset_east = metres_to_f32(region_x) - metres_to_f32(origin_x);
    let offset_north = metres_to_f32(region_y) - metres_to_f32(origin_y);
    let mut present: HashSet<AgentKey> = HashSet::new();
    for (index, location) in locations.iter().enumerate() {
        let agent = location.agent_id;
        // The agent's own coarse dot is left to the (precise) self-marker
        // path. Skip it by the update's `you` index *and* by the agent id: a
        // region we became a **child** of after a crossing (the region we left)
        // still lists us in its coarse update — sometimes without setting
        // `you` — and without the id check that stale entry would spawn a ghost
        // self-dot back in the old region (viewer-crossing-stale-minimap-self-dot).
        if Some(index) == you || own == Some(agent) {
            continue;
        }
        // A full-object avatar renders from its precise object position.
        if state.objects.contains_key(&agent) {
            continue;
        }
        present.insert(agent);
        state
            .coarse_pos
            .insert(agent, (location.x, location.y, location.z));
        let translation = coarse_translation(location, offset_east, offset_north);
        if let Some(existing) = state.coarse.get(&agent) {
            commands
                .entity(existing.anchor)
                .insert(Transform::from_translation(translation));
        } else {
            state.request_name(agent);
            let entities = spawn_sphere(state, agent, translation, commands);
            state.coarse.insert(agent, entities);
        }
        state.coarse_region.insert(agent, region);
    }
    // Despawn coarse placeholders from THIS region that dropped out of its
    // list; leave other regions' dots untouched.
    let stale: Vec<AgentKey> = state
        .coarse
        .keys()
        .copied()
        .filter(|agent| state.coarse_region.get(agent) == Some(&region) && !present.contains(agent))
        .collect();
    for agent in stale {
        if let Some(entities) = state.coarse.remove(&agent) {
            despawn_avatar(entities, commands);
        }
        state.coarse_region.remove(&agent);
        state.coarse_pos.remove(&agent);
    }
}

/// Re-issue the baked-texture fetches for `agent` — the avatar pies' manual
/// **Tex Refresh**. Each recorded bake slot is re-requested through the
/// [`TextureManager`], which clears any retry-exhausted state and spawns a
/// fresh fetch (`request_from` drops the id
/// from its `retry` map and starts a new task), so an avatar left grey by a
/// transient bake-service failure gets another set of tries without waiting
/// for a fresh `AvatarAppearance`. The recorded COF version is also forgotten
/// so the next appearance resend re-fetches too. A no-op for an agent with no
/// bakes recorded yet. Slots are re-requested by the same rule the initial
/// ingest uses ([`bake_service_slot_name`]): the server bake service when the
/// grid central-bakes and the slot has a service name, else a by-UUID fetch.
pub(crate) fn refetch_bakes(
    state: &mut AvatarState,
    agent: AgentKey,
    manager: &mut TextureManager,
    store: &mut DecodedTextures,
    appearance_service: Option<&url::Url>,
) {
    let Some(bakes) = state.baked_textures.get(&agent) else {
        debug!("tex refresh: no baked textures recorded for {agent} yet");
        return;
    };
    let count = bakes.len();
    // Snapshot the ids: `forget` + the re-request borrow `manager` mutably, so
    // the immutable borrow of `state.baked_textures` must end first.
    let slots: Vec<(usize, TextureKey)> = bakes.iter().map(|(&slot, &id)| (slot, id)).collect();
    for (slot, id) in slots {
        // Evict first so a cached (or retry-exhausted) bake actually re-fetches
        // rather than the request short-circuiting on the cache — a true refresh.
        manager.forget(id, store);
        match appearance_service.zip(bake_service_slot_name(slot)) {
            Some((service, name)) => {
                let url = format!("{service}texture/{}/{name}/{id}", agent.uuid());
                manager.request_server_bake(id, url);
            }
            None => {
                manager.request_boosted(id, sl_viewer_world_api::AVATAR_BOOST_PRIORITY);
            }
        }
    }
    let _forgotten = state.baked_cof_version.remove(&agent);
    info!("tex refresh: re-requested {count} baked texture(s) for {agent}");
}

/// The base-body baked-texture slots draped over the **system** body (P14): the
/// six region bakes — head, upper body, lower body, eyes, hair, and skirt — each
/// with a matching base-mesh region part.
const BODY_BAKE_SLOTS: [usize; 6] = [
    avatar_texture::HEAD_BAKED,
    avatar_texture::UPPER_BAKED,
    avatar_texture::LOWER_BAKED,
    avatar_texture::EYES_BAKED,
    avatar_texture::HAIR_BAKED,
    avatar_texture::SKIRT_BAKED,
];

/// The **universal** baked-texture slots a modern mesh body samples via
/// bake-on-mesh for its arms / legs / detached parts (R22). The system base mesh
/// has no matching region — these bakes are fetched only so a worn mesh body's BoM
/// faces on those slots ([`apply_bom_face_materials`]) can show the real baked skin
/// instead of the flat skin placeholder; they are never draped on a system part.
const UNIVERSAL_BAKE_SLOTS: [usize; 5] = [
    avatar_texture::LEFT_ARM_BAKED,
    avatar_texture::LEFT_LEG_BAKED,
    avatar_texture::AUX1_BAKED,
    avatar_texture::AUX2_BAKED,
    avatar_texture::AUX3_BAKED,
];

/// The appearance-service URL path name for a baked slot — the reference viewer's
/// per-slot `mDefaultImageName`, the `<slot>` segment of a server bake's URL
/// (`<service>texture/<avatar>/<slot>/<uuid>`). `None` for a slot with no service
/// name (the "universal" bakes, which the base body does not fetch).
pub(crate) const fn bake_service_slot_name(slot: usize) -> Option<&'static str> {
    match slot {
        avatar_texture::HEAD_BAKED => Some("head"),
        avatar_texture::UPPER_BAKED => Some("upper"),
        avatar_texture::LOWER_BAKED => Some("lower"),
        avatar_texture::EYES_BAKED => Some("eyes"),
        avatar_texture::HAIR_BAKED => Some("hair"),
        avatar_texture::SKIRT_BAKED => Some("skirt"),
        // The "universal" bakes a modern mesh body samples via bake-on-mesh for its
        // arms / legs / detached parts (R22), fetched from the appearance service by
        // the same `<slot>` URL names the reference viewer uses (`llavatarappearance
        // defines.cpp` `BakedEntry`).
        avatar_texture::LEFT_ARM_BAKED => Some("leftarm"),
        avatar_texture::LEFT_LEG_BAKED => Some("leftleg"),
        avatar_texture::AUX1_BAKED => Some("aux1"),
        avatar_texture::AUX2_BAKED => Some("aux2"),
        avatar_texture::AUX3_BAKED => Some("aux3"),
        _other => None,
    }
}

/// Each baked slot's texture id in an avatar's newly arrived appearance — every
/// `BODY_BAKE_SLOTS` and `UNIVERSAL_BAKE_SLOTS` slot — with the reference
/// viewer's guard against a good bake being replaced by no bake applied.
///
/// `LLVOAvatar::applyParsedAppearanceMessage` "prevent[s] the overwriting of valid
/// baked textures with invalid baked textures": a head, upper, lower, eyes or hair
/// slot the new message leaves undefined
/// ([`is_bake_defined`](avatar_texture::is_bake_defined) — the null id, the
/// `IMG_DEFAULT_AVATAR` "not baked yet" placeholder, the plywood, or no face at
/// all) keeps the last defined texture the avatar had there. The skirt and the
/// universal slots are exempt, as in the reference: a skirt taken off and a
/// mesh body's universal bakes legitimately go undefined.
///
/// The last defined texture is read back from what the previous appearance
/// resolved to — `previous_bakes` (its visible bakes) and `previous_invisible`
/// (its `IMG_INVISIBLE` regions) — so a carried slot keeps being carried.
fn bake_slot_ids(
    texture_entry: &TextureEntry,
    previous_bakes: Option<&HashMap<usize, TextureKey>>,
    previous_invisible: Option<&HashSet<usize>>,
) -> HashMap<usize, TextureKey> {
    let mut ids = HashMap::new();
    for slot in BODY_BAKE_SLOTS.into_iter().chain(UNIVERSAL_BAKE_SLOTS) {
        let incoming = texture_entry.texture_id(slot);
        let undefined = incoming.is_none_or(|id| !avatar_texture::is_bake_defined(id));
        let carried = if undefined && keeps_last_defined_bake(slot) {
            previous_bakes
                .and_then(|bakes| bakes.get(&slot).copied())
                .or_else(|| {
                    previous_invisible
                        .is_some_and(|slots| slots.contains(&slot))
                        .then(|| TextureKey::from(avatar_texture::IMG_INVISIBLE))
                })
        } else {
            None
        };
        if let Some(id) = carried.or(incoming) {
            let _replaced = ids.insert(slot, id);
        }
    }
    ids
}

/// Whether a baked slot keeps its last defined texture when a new appearance
/// leaves it undefined ([`bake_slot_ids`]): the system-body regions do, except
/// the skirt; the universal slots do not (the reference's `BAKED_SKIRT`,
/// `BAKED_LEFT_ARM`, `BAKED_LEFT_LEG` and `BAKED_AUX1`–`3` exemptions).
fn keeps_last_defined_bake(slot: usize) -> bool {
    slot != avatar_texture::SKIRT_BAKED && BODY_BAKE_SLOTS.contains(&slot)
}

/// The base-body region slots whose baked texture is the `IMG_INVISIBLE` sentinel
/// (R22) — a worn system alpha layer carved the region away. The reference viewer's
/// `isTextureVisible` treats these as not visible and hides the region; only the
/// system-body `BODY_BAKE_SLOTS` are checked (a universal slot has no base part).
/// `slot_ids` is an appearance's per-slot ids ([`bake_slot_ids`]).
fn invisible_body_slots(slot_ids: &HashMap<usize, TextureKey>) -> HashSet<usize> {
    BODY_BAKE_SLOTS
        .into_iter()
        .filter(|slot| {
            slot_ids
                .get(slot)
                .is_some_and(|id| id.uuid() == avatar_texture::IMG_INVISIBLE)
        })
        .collect()
}

/// The visible baked texture id in each baked slot of an avatar's appearance —
/// every `BODY_BAKE_SLOTS` (system-body region) and `UNIVERSAL_BAKE_SLOTS`
/// (mesh-body bake-on-mesh) slot of `slot_ids` ([`bake_slot_ids`]) whose id
/// names a real, renderable bake
/// ([`is_bake_visible`](avatar_texture::is_bake_visible)), keyed by baked slot. A
/// slot that is empty, defaulted, or invisible is omitted, so a region with no
/// published bake has nothing to fetch. The universal slots have no system-body
/// part, so they are draped only onto a worn mesh body's BoM faces (R22).
fn visible_body_bakes(slot_ids: &HashMap<usize, TextureKey>) -> HashMap<usize, TextureKey> {
    slot_ids
        .iter()
        .filter(|&(_slot, &id)| avatar_texture::is_bake_visible(id))
        .map(|(&slot, &id)| (slot, id))
        .collect()
}

/// Keep the scene origin on the root region for **avatars**: when the root region
/// changes — a border crossing, or a teleport to an already-connected region —
/// shift every (non-seated) avatar anchor, and its dead-reckoning interpolation,
/// by the same `-shift` the camera, terrain and objects re-base by, and record
/// the new origin so a freshly-streamed avatar is placed against it
/// (`apply_object`).
///
/// Like [`recenter_objects`](sl_viewer_world_objects::objects::recenter_objects) this is
/// belt-and-braces with the per-update placement: a moving avatar re-snaps itself
/// on its next update (with the new offset), so the shift here keeps a *stationary*
/// neighbour avatar — one receiving no update across the handover — in place. A
/// **seated** avatar is skipped: its anchor is driven from its seat object (which
/// [`recenter_objects`](sl_viewer_world_objects::objects::recenter_objects) already re-based), so it
/// follows for free — shifting it here too would double-move it.
///
/// Runs before [`update_avatar_objects`] and the dead-reckoner
/// (`drive_avatar_motion`) so a same-frame
/// update / interpolation step sees the re-based pose.
#[expect(
    clippy::type_complexity,
    reason = "the anchor query pairs each avatar's transform with its optional \
              dead-reckoning interp, filtered to non-seated anchors"
)]
pub fn recenter_avatars(
    identity: Res<SlIdentity>,
    mut state: ResMut<AvatarState>,
    mut anchors: Query<
        (&mut Transform, Option<&mut AvatarInterp>),
        (With<AvatarAnchor>, Without<Seated>),
    >,
) {
    let Some(root) = identity.region_handle else {
        return;
    };
    match state.origin {
        // Unchanged origin: nothing to re-base.
        Some(current) if current == root => {}
        Some(previous) => {
            let shift = origin_shift_bevy(previous, root);
            for (mut transform, interp) in &mut anchors {
                // Per-component (not the glam vector operator) for the
                // `arithmetic_side_effects` lint, matching `recenter_terrain`.
                transform.translation.x -= shift.x;
                transform.translation.y -= shift.y;
                transform.translation.z -= shift.z;
                if let Some(mut interp) = interp {
                    interp.rebase(Vec3::new(-shift.x, -shift.y, -shift.z));
                }
            }
            state.origin = Some(root);
        }
        // First region learned (login): anchor the origin without shifting.
        None => state.origin = Some(root),
    }
}

/// Spawn / move / despawn the placeholder of every avatar the simulator streams
/// as a full in-world object (`pcode` 47), requesting each avatar's legacy name
/// once.
pub fn update_avatar_objects(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    mut state: ResMut<AvatarState>,
    derender: Res<sl_viewer_world_api::DerenderList>,
    body: Option<Res<AvatarBody>>,
    mut commands: Commands,
) {
    let body = body.as_deref();
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ObjectAdded(object) | SlSessionEvent::ObjectUpdated(object) => {
                // Track every object's attachment linkage (an avatar's worn mesh
                // hides base-body regions via `IMG_USE_BAKED_*` faces), then render
                // the avatars themselves.
                state.track_object(object);
                // A derendered avatar (`viewer-derender-blacklist`) is not
                // rendered at all: no body, no skeleton, no bake fetches. Its
                // attachment bookkeeping above is kept (it is free, and the
                // attachments themselves are suppressed by the object mirror's
                // own index).
                if object.pcode == pcode::AVATAR && !derender.hides_in_world(object.full_id.uuid())
                {
                    // R22b diagnostic: record that the simulator streamed a full
                    // object for this agent, and log its arrival, so a live census
                    // can tell "never streamed" apart from "streamed but unrendered".
                    let agent = AgentKey::from(object.full_id.uuid());
                    if log_avatar_interest() {
                        let first = state.ever_full_object.insert(agent);
                        info!(
                            "R22b full avatar object {}agent={agent} region={:?} pos={:?}",
                            if first { "(first) " } else { "" },
                            object.region_handle,
                            object.motion.position,
                        );
                    } else {
                        state.ever_full_object.insert(agent);
                    }
                    apply_object(&mut state, object, body, identity.agent_id, &mut commands);
                }
            }
            SlSessionEvent::ObjectRemoved { local_id, .. } => {
                state.forget_object(*local_id);
                // A removed object might be someone's seat: unseat its riders so
                // they are not left frozen to a seat that no longer exists.
                state.unseat_from_seat(*local_id, &mut commands);
                state.remove_object(*local_id, &mut commands);
            }
            _other => {}
        }
    }
}

/// The seat-chain query `place_seated_avatars` walks to compose a seat's
/// current-frame world transform: every non-anchor entity's local [`Transform`]
/// and optional [`ChildOf`] parent. Aliased so the system signature and the
/// [`seat_world_transform`] helper stay readable and clear of
/// `clippy::type_complexity`. `Without<AvatarAnchor>` keeps it disjoint from the
/// mutable anchor query (a seat object is never an avatar anchor), and
/// `Without<ViewerCamera>` from the camera's mutable transform query — the same
/// helper composes the scripted sit camera's seat pose in
/// `sit_camera_pose`, whose system mutably borrows the camera
/// transform (a seat object is never the camera either).
pub type SeatChainQuery<'world, 'state> = Query<
    'world,
    'state,
    (&'static Transform, Option<&'static ChildOf>),
    (
        Without<AvatarAnchor>,
        Without<sl_viewer_world_api::ViewerCamera>,
    ),
>;

/// Drive every **seated** avatar's world pose from its seat each frame — self and
/// others alike, so a boat full of avatars rides together.
///
/// A seated avatar's wire transform is relative to its seat, not the region, so
/// its anchor is left out of the region-space dead-reckoner ([`Seated`], skipped by
/// `drive_avatar_motion`) and placed here
/// instead: compose the avatar's seat-relative pose ([`SeatedTarget::offset`]) onto
/// the seat object's live world transform, exactly as a linkset child prim at the
/// same offset composes. The seat is resolved from the object scene
/// ([`ObjectState`]) — the seat may stream in after, or independently of, the
/// avatar, so a not-yet-tracked seat simply defers a frame. Mirrors the reference's
/// `LLVOAvatar::sitOnObject` parenting (the avatar root rides the seat's transform,
/// with no pelvis / root correction while seated).
///
/// The seat's world transform is composed **here** from the chain of local
/// [`Transform`]s up its `ChildOf` parents ([`seat_world_transform`]), each of
/// which is this frame's value once its mover has run — deliberately *not* the
/// seat's [`GlobalTransform`], which Bevy only recomputes in `PostUpdate` and so
/// is a frame stale. That one-frame lag is exactly the visible rubber-band on a
/// moving vehicle (`viewer-seated-avatar-vehicle-rubberband`): the seat mesh
/// renders at this frame's pose while a rider read from the stale
/// `GlobalTransform` trails at last frame's, lurching on each of the vehicle's
/// dead-reckon / snap corrections. Composing from the current-frame locals locks
/// the rider to the seat rigidly, with zero lag.
///
/// Ordered after the movers that write the seat's local transform
/// ([`update_objects`](sl_viewer_world_objects::objects::update_objects) for the authoritative snap,
/// `drive_physical_objects`(sl_viewer_world_view::physics::drive_physical_objects) for the
/// between-update dead-reckon) and after
/// `drive_avatar_motion` (whose write it
/// overrides for a seated anchor), and before the camera follow — so both the
/// seat's locals and the seated own avatar's world pose are current when read.
pub fn place_seated_avatars(
    state: Res<AvatarState>,
    objects: Res<ObjectState>,
    // The seat and its linkset ancestors, read to compose the seat's
    // current-frame world pose from local transforms ([`seat_world_transform`]).
    chain: SeatChainQuery,
    // Narrowed to avatar anchors (not every entity with a `Transform`) so this
    // mutable query conflicts with as few other systems as the scheduler allows.
    mut anchors: Query<&mut Transform, With<AvatarAnchor>>,
) {
    for (anchor, seat_scoped, offset, seat_drop) in state.seated_placements() {
        let Some(seat_entity) = objects.entity_by_scoped(&seat_scoped) else {
            continue;
        };
        let Some(seat_world) = seat_world_transform(seat_entity, &chain) else {
            continue;
        };
        // Drop the anchor by the pelvis height so the hips land on the sit target.
        let seated = drop_to_hips(offset, seat_drop);
        let world = seat_world.mul_transform(seated);
        if let Ok(mut transform) = anchors.get_mut(anchor)
            && *transform != world
        {
            *transform = world;
        }
    }
}

/// Compose an object entity's **current-frame** world [`Transform`] from the chain
/// of local transforms up its `ChildOf` parents — the manual equivalent of the
/// `GlobalTransform` Bevy propagates in `PostUpdate`, but read from this frame's
/// local values so a seat driven this frame is not a frame stale (the point of
/// `place_seated_avatars`). SL linksets are flat (a root plus its children), so
/// the chain is at most two deep; the walk is general regardless. Returns `None`
/// if any entity in the chain has lost its [`Transform`] (left the scene
/// mid-frame). Object entities carry no scale (it rides their geometry holder, a
/// separate child), so the composed world transform matches what propagation would
/// produce.
#[must_use]
pub fn seat_world_transform(seat: Entity, chain: &SeatChainQuery) -> Option<Transform> {
    // Collect the chain leaf-first, then compose root-first so each parent's
    // transform pre-multiplies its child's (`world = root · … · seat`).
    let mut locals: Vec<Transform> = Vec::new();
    let mut current = seat;
    loop {
        let (transform, parent) = chain.get(current).ok()?;
        locals.push(*transform);
        match parent {
            Some(child_of) => current = child_of.parent(),
            None => break,
        }
    }
    let mut world = Transform::IDENTITY;
    for local in locals.iter().rev() {
        world = world.mul_transform(*local);
    }
    Some(world)
}

/// Render a placeholder for every coarse-only avatar, keeping the set current with
/// each `CoarseLocationUpdate`.
///
/// Runs after [`update_avatar_objects`] so the full-object set it dedupes against
/// is current within the frame.
pub fn update_coarse_avatars(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    mut state: ResMut<AvatarState>,
    mut commands: Commands,
) {
    let origin = identity.region_handle;
    let own = identity.agent_id;
    for event in events.read() {
        if let SlSessionEvent::CoarseLocationUpdate {
            locations,
            you,
            region_handle,
            ..
        } = &event.0
        {
            apply_coarse(
                &mut state,
                *region_handle,
                origin,
                own,
                locations,
                *you,
                &mut commands,
            );
        }
    }
}

/// R22b diagnostic: on a 5 s cadence (when `SL_VIEWER_LOG_AVATAR_INTEREST=1`), log a
/// census of the coarse-only "blue sphere" avatars that have not resolved to a full
/// object — each flagged with whether the simulator *ever* streamed a full object for
/// it and its coarse `z` (a `z` at the 1020 m ceiling is the "off this region"
/// sentinel). Read against the per-arrival `R22b full avatar object` lines, this
/// pinpoints whether an unresolved sphere is a "never streamed" (interest-list /
/// cross-region) case or a "streamed but unrendered" (viewer) case. A no-op unless the
/// env flag is set.
pub(crate) fn log_avatar_interest_census(
    time: Res<Time>,
    state: Res<AvatarState>,
    mut next_at: Local<f32>,
) {
    if !log_avatar_interest() {
        return;
    }
    let now = time.elapsed_secs();
    if now < *next_at {
        return;
    }
    *next_at = now + 5.0;
    info!(
        "R22b census: {} full-object avatars, {} coarse-only spheres",
        state.objects.len(),
        state.coarse.len()
    );
    for agent in state.coarse.keys() {
        let name = state
            .names
            .get(agent)
            .and_then(NameRecord::preferred_name)
            .unwrap_or("<unresolved>");
        let ever_object = state.ever_full_object.contains(agent);
        let pos = state.coarse_pos.get(agent);
        info!(
            "  sphere agent={agent} name={name:?} ever_full_object={ever_object} coarse_pos={pos:?}"
        );
    }
}

/// Fold resolved legacy and display names into the name cache (the tags
/// themselves refresh via the content composer, which watches this state).
pub fn apply_avatar_names(mut events: MessageReader<SlEvent>, mut state: ResMut<AvatarState>) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::AvatarNames(names) => {
                for name in names {
                    state.set_name(name);
                }
            }
            SlSessionEvent::DisplayNames(names) => {
                for name in names {
                    state.set_display_name(name);
                }
            }
            SlSessionEvent::DisplayNameUpdate(update) => {
                state.set_display_name(&update.name);
            }
            _ => {}
        }
    }
}

/// Send this frame's queued name requests as **one** batched legacy
/// `UUIDNameRequest` and **one** batched `GetDisplayNames` cap call (the cap
/// spawns an HTTP request per command, so batching matters; on grids without
/// the cap — OpenSim — the cap command is a silent no-op and the legacy reply
/// carries the day).
pub fn flush_name_requests(mut state: ResMut<AvatarState>, mut commands: MessageWriter<SlCommand>) {
    if state.pending_name_requests.is_empty() {
        return;
    }
    let batch: Vec<AgentKey> = state.pending_name_requests.drain().collect();
    commands.write(SlCommand(Command::RequestAvatarNames(batch.clone())));
    commands.write(SlCommand(Command::RequestDisplayNames(batch)));
}

/// A request to re-fetch an avatar's baked textures — the avatar pies' manual
/// **Tex Refresh** action, for kicking another set of tries at a bake left grey
/// by a transient bake-service failure.
#[derive(Message, Debug, Clone, Copy)]
pub struct RefetchAvatarTextures {
    /// The avatar whose bakes to re-request.
    pub agent: AgentKey,
}

/// Handle a [`RefetchAvatarTextures`] request by re-issuing the agent's baked-
/// texture fetches (`refetch_bakes`), using the same server-bake /
/// by-UUID rule the initial ingest does.
pub(crate) fn handle_refetch_avatar_textures(
    mut requests: MessageReader<RefetchAvatarTextures>,
    mut state: ResMut<AvatarState>,
    mut manager: ResMut<TextureManager>,
    mut store: ResMut<DecodedTextures>,
    identity: Res<SlIdentity>,
) {
    let service = identity.agent_appearance_service.clone();
    for request in requests.read() {
        refetch_bakes(
            &mut state,
            request.agent,
            &mut manager,
            &mut store,
            service.as_ref(),
        );
    }
}

/// Ingest each avatar's server-published baked textures (P14.1): on an
/// `AvatarAppearance`, read the baked-slot UUIDs from its texture entry
/// (`visible_body_bakes`), fetch each visible bake through the shared
/// [`TextureManager`] (the Phase-6 fetch / off-thread-decode / disk-cache
/// pipeline — deduped, so a bake shared by many avatars is fetched once), and
/// record them per avatar for the region materials (P14.2) to drape over the
/// system body.
///
/// These baked UUIDs are the composited avatar textures other clients render: on
/// Second Life they come from the server "Sunshine" bake, on OpenSim from other
/// avatars' viewers' client-side bakes — either way they are published ids the
/// viewer simply fetches. A slot with no real bake (empty / default / invisible)
/// is skipped, so a region with no published texture keeps its flat skin tint.
pub(crate) fn ingest_avatar_bakes(
    mut events: MessageReader<SlEvent>,
    mut state: ResMut<AvatarState>,
    mut manager: ResMut<TextureManager>,
    identity: Res<SlIdentity>,
) {
    // The server-bake ("Sunshine") appearance service, if the grid central-bakes.
    // Present -> baked textures are fetched from it (`FTT_SERVER_BAKE`); absent
    // (OpenSim) -> the published baked ids are ordinary assets fetched by UUID.
    let appearance_service = identity.agent_appearance_service.clone();
    for event in events.read() {
        if let SlSessionEvent::AvatarAppearance(appearance) = &event.0 {
            // An appearance with no visual params is no appearance at all: the
            // reference discards it whole rather than let it wipe the bakes it
            // already has (`processAvatarAppearance`). Second Life sends one for
            // our own avatar now and then (Firestorm carries a fix for it), and
            // with no bakes left the regions a worn mesh does not cover — a
            // mesh-hair wearer's scalp — fall back to the untextured body.
            if !appearance.has_visual_params() {
                if identity.agent_id == Some(appearance.avatar_id) {
                    warn!(
                        "ignoring an appearance for our own avatar with {} visual param(s); \
                         keeping the last one",
                        appearance.visual_params.len()
                    );
                } else {
                    debug!(
                        "ignoring an appearance for {} with {} visual param(s)",
                        appearance.avatar_id,
                        appearance.visual_params.len()
                    );
                }
                continue;
            }
            // Skip an out-of-order / duplicate resend so a stale appearance cannot
            // clobber a newer bake (P14.4); a newer or equal COF version, or one
            // with no COF version at all, is (re)fetched.
            let seen = state.baked_cof_version.get(&appearance.avatar_id).copied();
            if !should_refetch_bakes(seen, appearance.cof_version) {
                continue;
            }
            let slot_ids = bake_slot_ids(
                &appearance.texture_entry,
                state.baked_textures.get(&appearance.avatar_id),
                state.invisible_regions.get(&appearance.avatar_id),
            );
            let bakes = visible_body_bakes(&slot_ids);
            // The base regions this avatar has baked **invisible** (`IMG_INVISIBLE`)
            // — a worn system alpha layer that carves the system body away so a
            // (non-BOM) mesh body shows through cleanly. The reference viewer's
            // `isTextureVisible` returns false for these, hiding the region; we do
            // the same in `apply_avatar_part_visibility` (R22). Without it the
            // untextured system body renders and z-fights the mesh body (blotches).
            state
                .invisible_regions
                .insert(appearance.avatar_id, invisible_body_slots(&slot_ids));
            for (&slot, &id) in &bakes {
                // On a central-baking grid a baked id is fetched from the appearance
                // service (`<svc>texture/<avatar>/<slot>/<uuid>`), not by UUID from
                // the CDN which rejects it. Fall back to a plain fetch when the grid
                // has no such service or the slot has no service name.
                let slot_name = bake_service_slot_name(slot).unwrap_or("?");
                match appearance_service
                    .as_ref()
                    .zip(bake_service_slot_name(slot))
                {
                    Some((service, name)) => {
                        let url = format!("{service}texture/{}/{name}/{id}", appearance.avatar_id);
                        // Per-slot request log (R22h): correlate a later
                        // `texture <id> fetch/decode failed` warning to the region it
                        // came from — the upper bake specifically fails to resolve on
                        // some avatars while head / lower succeed.
                        debug!("requesting server bake slot {slot} ({slot_name}) = {id}");
                        manager.request_server_bake(id, url);
                    }
                    None => {
                        debug!("requesting bake slot {slot} ({slot_name}) = {id} (by-UUID)");
                        manager.request_boosted(id, sl_viewer_world_api::AVATAR_BOOST_PRIORITY);
                    }
                }
            }
            debug!(
                "requested {} baked texture(s) for {} (server-bake service: {})",
                bakes.len(),
                appearance.avatar_id,
                appearance_service.is_some()
            );
            if let Some(cof_version) = appearance.cof_version {
                state
                    .baked_cof_version
                    .insert(appearance.avatar_id, cof_version);
            }
            state.baked_textures.insert(appearance.avatar_id, bakes);
            // Flag the avatar so its body-region materials are (re)assigned to the
            // new bakes (P14.2); the actual draping is deferred until the textures
            // decode.
            state.bake_dirty.insert(appearance.avatar_id);
        }
    }
}

/// Whether a newly arrived `AvatarAppearance` should have its baked textures
/// (re)fetched (P14.4), given the COF version whose bakes were last fetched for
/// that avatar (`seen`) and the new appearance's COF version (`cof`).
///
/// A later appearance whose COF version is *strictly older* than the one already
/// fetched is an out-of-order / duplicate resend and is skipped, so a stale
/// appearance cannot clobber a newer bake. An *equal* version is still ingested —
/// a same-outfit rebake (e.g. after a `RebakeAvatarTextures`) can republish new
/// baked ids at the same version — and an appearance with *no* COF version
/// (OpenSim / the older path, where there is nothing to compare) always ingests.
const fn should_refetch_bakes(seen: Option<i32>, cof: Option<i32>) -> bool {
    match (seen, cof) {
        (Some(seen), Some(cof)) => cof >= seen,
        _ => true,
    }
}

/// The per-region baked-texture materials draped over the system body (P14.2):
/// one [`StandardMaterial`] per `(avatar, baked slot)`, plus the uploaded baked
/// images (deduped across avatars) and the materials parked on a bake that has
/// not decoded yet.
#[derive(Debug, Resource, Default)]
pub struct AvatarBakeMaterials {
    /// Uploaded baked Bevy images by texture id, so a bake shared by several
    /// avatars (or regions) is turned into a Bevy [`Image`] once.
    images: HashMap<TextureKey, Handle<Image>>,
    /// The material draped on each avatar body region, keyed by
    /// `(avatar, baked slot)`; its `base_color_texture` is filled once the bake
    /// decodes.
    materials: HashMap<(AgentKey, usize), Handle<FaceMaterial>>,
    /// Region materials parked on a not-yet-decoded baked texture id, filled by
    /// [`apply_avatar_bake_textures`] once it decodes.
    pending: HashMap<TextureKey, Vec<Handle<FaceMaterial>>>,
    /// The composited-alpha classification of each decoded baked texture (P14.3),
    /// computed once per id: whether it is opaque, alpha-masked, or wholly carved
    /// away (a worn mesh body's alpha layer). Drives each region material's
    /// [`AlphaMode`] and, when [`Transparent`](BakeAlpha::Transparent), hides the
    /// base region outright ([`apply_avatar_part_visibility`]).
    alpha: HashMap<TextureKey, BakeAlpha>,
    /// The [`uv_grid_image`] handle, built once on first use of the
    /// `DiagnosticSkin::UvGrid` diagnostic mode.
    debug_grid: Option<Handle<Image>>,
}

impl AvatarBakeMaterials {
    /// The diagnostic UV-grid image handle ([`uv_grid_image`]), built and uploaded
    /// once on first use (the `DiagnosticSkin::UvGrid` mode).
    fn debug_grid(&mut self, images: &mut Assets<Image>) -> Handle<Image> {
        self.debug_grid
            .get_or_insert_with(|| images.add(uv_grid_image()))
            .clone()
    }

    /// The uploaded Bevy [`Image`] for a baked texture `id` together with its
    /// composited-alpha classification (P14.3), uploading and classifying it from
    /// the manager's decoded pixels on first use (both cached), or `None` if the
    /// bake is not decoded yet (still in flight or the fetch failed).
    fn ensure_bake(
        &mut self,
        id: TextureKey,
        store: &DecodedTextures,
        images: &mut Assets<Image>,
    ) -> Option<(Handle<Image>, BakeAlpha)> {
        if let Some(handle) = self.images.get(&id) {
            let alpha = self.alpha.get(&id).copied().unwrap_or(BakeAlpha::Opaque);
            return Some((handle.clone(), alpha));
        }
        let decoded = store.get(id)?;
        let alpha = classify_bake_alpha(decoded);
        if log_avatar_faces_enabled() {
            info!(
                "bake {id}: {}x{} {}c discard={:?} -> {alpha:?}",
                decoded.width, decoded.height, decoded.components, decoded.discard_level
            );
        }
        let handle = images.add(upload_decoded(decoded, TextureUpload::WORLD_COLOR));
        let _inserted = self.images.insert(id, handle.clone());
        let _classified = self.alpha.insert(id, alpha);
        Some((handle, alpha))
    }

    /// Whether the decoded bake `id` is wholly transparent — an alpha wearable
    /// carved the entire region away (typically a worn mesh body) — so the base
    /// region mesh it drapes should be hidden (P14.3). `false` for a bake that is
    /// opaque, partly masked, or not yet decoded.
    fn region_transparent(&self, id: TextureKey) -> bool {
        self.alpha
            .get(&id)
            .is_some_and(|alpha| alpha.hides_region())
    }

    /// The material for one avatar body region, keyed by `(agent, slot)`: reused
    /// across the region's parts (and re-pointed on a fresh appearance), with its
    /// baked texture filled immediately when already decoded, else parked on the
    /// bake id so [`apply_avatar_bake_textures`] fills it when it decodes.
    fn region_material(
        &mut self,
        agent: AgentKey,
        slot: usize,
        id: TextureKey,
        store: &DecodedTextures,
        images: &mut Assets<Image>,
        materials: &mut Assets<FaceMaterial>,
    ) -> Handle<FaceMaterial> {
        let handle = self
            .materials
            .entry((agent, slot))
            .or_insert_with(|| materials.add(baked_region_material()))
            .clone();
        match self.ensure_bake(id, store, images) {
            Some((image, alpha)) => {
                drape_bake_image(materials, &handle, image, alpha.alpha_mode());
            }
            None => self.pending.entry(id).or_default().push(handle.clone()),
        }
        handle
    }

    /// The material for one avatar body region draped with a **locally composited**
    /// client-side bake (P15.3) rather than a fetched server bake: reuse (or
    /// create) the `(agent, slot)` region material and set the already-uploaded
    /// composited `image` + its composited-alpha `alpha` mode directly, bypassing
    /// the fetched-UUID [`ensure_bake`](Self::ensure_bake) path. Shares the same
    /// per-region material slot as [`region_material`](Self::region_material), so a
    /// server bake arriving later cleanly replaces the local one.
    fn local_region_material(
        &mut self,
        agent: AgentKey,
        slot: usize,
        image: Handle<Image>,
        alpha: BakeAlpha,
        materials: &mut Assets<FaceMaterial>,
    ) -> Handle<FaceMaterial> {
        let handle = self
            .materials
            .entry((agent, slot))
            .or_insert_with(|| materials.add(baked_region_material()))
            .clone();
        drape_bake_image(materials, &handle, image, alpha.alpha_mode());
        handle
    }
}

/// Drape `image` over the region material `handle` ([`apply_bake_image`]),
/// touching the material only when that changes it.
///
/// [`apply_own_local_bake`] asks for its region materials every frame, and a
/// mutable borrow alone marks the material modified: Bevy then prepares it
/// again and marks every mesh using it as changed, each frame.
fn drape_bake_image(
    materials: &mut Assets<FaceMaterial>,
    handle: &Handle<FaceMaterial>,
    image: Handle<Image>,
    alpha_mode: AlphaMode,
) {
    let draped = materials.get(handle).is_some_and(|current| {
        current.base.base_color == Color::WHITE
            && current.base.base_color_texture.as_ref() == Some(&image)
            && current.base.alpha_mode == alpha_mode
    });
    if draped {
        return;
    }
    if let Some(mut material) = materials.get_mut(handle) {
        apply_bake_image(&mut material.base, image, alpha_mode);
    }
}

/// The un-textured base material for a body region: the skin tint as a fallback
/// until the baked texture decodes and is draped over it (P14.2). Opaque until a
/// bake with alpha overrides it; once the bake fills `base_color_texture`,
/// [`apply_bake_image`] resets the tint to white and sets the region's
/// [`AlphaMode`] from the bake's composited alpha (P14.3).
fn baked_region_material() -> FaceMaterial {
    inert_face_material(StandardMaterial {
        base_color: BODY_COLOR,
        perceptual_roughness: 0.9,
        // Single-sided, matching the prim / base-body surfaces: Second Life
        // renders a face only from its front.
        ..default()
    })
}

/// The initial material for a bake-on-mesh face (R22): each BoM face owns its
/// material (rather than sharing the region's) so [`apply_bom_face_materials`] can
/// give it the reference viewer's per-face tint / blend / hide on the sampled
/// bake. Until the wearer's bake resolves it shows the neutral
/// `BOM_FALLBACK_COLOR` (matching `IMG_DEFAULT`), multiplied by the face `tint`
/// alpha and placed by its `uv` transform. A fully-transparent tint is hidden by
/// visibility, not material, so its base colour is left neutral.
pub(crate) fn bom_face_material(tint: [u8; 4], uv: Affine2) -> FaceMaterial {
    inert_face_material(StandardMaterial {
        base_color: BOM_FALLBACK_COLOR,
        perceptual_roughness: 0.9,
        uv_transform: uv,
        // A rigged face never alpha-masks (reference: `LLFace::canRenderAsMask`
        // returns false for rigged faces); a non-opaque tint blends, else opaque.
        alpha_mode: if tint[3] < 255 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        },
        ..default()
    })
}

/// The [`AlphaMode`] for a mesh-body BoM face, from the face's TE tint alpha and
/// whether the wearer's region bake carries alpha (a worn alpha layer carved it
/// transparent — `BakeAlpha::Masked` / `Transparent`).
///
/// A translucent tint blends (the reference's `color_alpha` → alpha pool).
/// Otherwise a **carved** bake masks at the reference cutoff so the hidden region
/// (e.g. the feet under mesh boots) does not render, while bare skin — an
/// opaque bake — stays opaque so it never goes see-through and no UV-seam ring
/// appears on an un-alpha'd arm. That is the fix for the earlier blanket-opaque
/// behaviour: R22d broke because it masked an *un-carved* bake; gating on
/// `bake_has_alpha` masks only where a layer actually carved transparency.
const fn bom_face_alpha_mode(tint_alpha: u8, bake_has_alpha: bool) -> AlphaMode {
    if tint_alpha < 255 {
        AlphaMode::Blend
    } else if bake_has_alpha {
        AlphaMode::Mask(BAKE_ALPHA_MASK_THRESHOLD)
    } else {
        AlphaMode::Opaque
    }
}

/// Drape a decoded baked texture over a region material: set its diffuse image,
/// reset `base_color` to white so the composited bake (which already carries the
/// skin / clothing colour) is shown unmodified rather than tinted by the fallback
/// skin colour, and set its [`AlphaMode`] from the bake's composited alpha (P14.3)
/// so an alpha wearable carved into the bake turns that part of the region
/// invisible.
fn apply_bake_image(material: &mut StandardMaterial, image: Handle<Image>, alpha_mode: AlphaMode) {
    material.base_color = Color::WHITE;
    material.base_color_texture = Some(image);
    material.alpha_mode = alpha_mode;
}

/// The alpha threshold, as a fraction, below which a baked-texture fragment is
/// discarded — an alpha wearable carved it away. This is the reference viewer's
/// avatar alpha-mask cutoff `LLDrawPoolAvatar::sMinimumAlpha` (`0.2`), the
/// `minimum_alpha` uniform the rigged / avatar alpha-mask shader discards below;
/// a body bake's alpha *at or above* it renders fully opaque (which is why bare
/// mesh-body skin is not see-through — R22d). Matches [`BAKE_ALPHA_CUTOFF`].
const BAKE_ALPHA_MASK_THRESHOLD: f32 = 0.2;

/// The 8-bit alpha value below which a baked-texture pixel counts as carved away
/// when classifying a bake ([`classify_bake_alpha`]) — `0.2 * 255`, rounded, to
/// match the reference viewer's `sMinimumAlpha` and [`BAKE_ALPHA_MASK_THRESHOLD`].
const BAKE_ALPHA_CUTOFF: u8 = 51;

/// How a decoded baked texture's composited alpha channel renders its body
/// region (P14.3): the alpha wearables the grid composited into the bake carve
/// pixels away, and the region is drawn accordingly.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BakeAlpha {
    /// Fully opaque — no alpha channel, or every pixel at or above the cutoff.
    /// Rendered as [`AlphaMode::Opaque`] (cheapest, and correct for plain skin).
    Opaque,
    /// A mix of kept and carved pixels — an alpha wearable cut part of the region
    /// away. Rendered as [`AlphaMode::Mask`] so the carved pixels vanish.
    Masked,
    /// Every pixel carved away — the whole region is invisible (typically a worn
    /// mesh body's alpha layer). The base region mesh is hidden outright.
    Transparent,
}

impl BakeAlpha {
    /// The Bevy [`AlphaMode`] to render a region bake with: opaque skin stays in
    /// the cheap opaque pass, anything carved uses masking (a wholly transparent
    /// region also masks, though it is normally hidden by
    /// [`hides_region`](Self::hides_region) before it draws).
    const fn alpha_mode(self) -> AlphaMode {
        match self {
            Self::Opaque => AlphaMode::Opaque,
            Self::Masked | Self::Transparent => AlphaMode::Mask(BAKE_ALPHA_MASK_THRESHOLD),
        }
    }

    /// Whether the region this bake drapes should be hidden entirely — true only
    /// when the whole bake is carved away ([`Transparent`](Self::Transparent)).
    const fn hides_region(self) -> bool {
        matches!(self, Self::Transparent)
    }
}

/// Classify a decoded baked texture's composited alpha (P14.3) from its source
/// component count and RGBA8 pixels: a source with no alpha channel
/// (`components < 4`) is always [`Opaque`](BakeAlpha::Opaque); otherwise the
/// alpha bytes are scanned once — all at or above the cutoff is `Opaque`, all
/// below is [`Transparent`](BakeAlpha::Transparent), and any mix is
/// [`Masked`](BakeAlpha::Masked).
const fn classify_bake_alpha(decoded: &DecodedTexture) -> BakeAlpha {
    // No alpha channel: the decoder filled alpha to fully opaque.
    if decoded.components < 4 {
        return BakeAlpha::Opaque;
    }
    // O(1) off the precomputed alpha range (the pixel scan happened once in
    // the decode / composite task, never on the frame thread). Checked
    // min-first so an empty image (range `(255, 0)`) classifies opaque.
    if decoded.min_alpha >= BAKE_ALPHA_CUTOFF {
        // Nothing carved (or no pixels at all) → opaque.
        BakeAlpha::Opaque
    } else if decoded.max_alpha < BAKE_ALPHA_CUTOFF {
        // Every pixel carved → wholly transparent.
        BakeAlpha::Transparent
    } else {
        // A mix of kept and carved pixels → masked.
        BakeAlpha::Masked
    }
}

/// Drape each avatar's server-published baked textures over its system body
/// (P14.2): give every base part a per-`(avatar, region)` material carrying that
/// region's baked texture (head → head bake, upper → upper-body bake, …), so the
/// avatar renders skin- and clothing-textured instead of flat skin tone. A region
/// with no published bake keeps the shared un-textured skin material.
///
/// Deferred and idempotent, mirroring [`apply_avatar_appearance`]: a fresh
/// appearance (or a body part that just spawned, matched by [`Added`]) flags the
/// avatar, and its region materials are (re)assigned from the tracked bakes — so a
/// bake ingested before the body still lands once the body exists. The baked
/// image itself is filled in when it decodes ([`apply_avatar_bake_textures`]). A
/// no-op when no avatar asset library / body loaded (avatars stay spheres).
pub(crate) fn assign_avatar_bake_materials(
    mut state: ResMut<AvatarState>,
    body: Option<Res<AvatarBody>>,
    store: Res<DecodedTextures>,
    complexity: Res<crate::avatar_complexity::AvatarComplexityModel>,
    mut paint: BakePaint,
    added: Query<&AvatarBodyPart, Added<AvatarBodyPart>>,
    mut parts: Query<(&AvatarBodyPart, &mut MeshMaterial3d<FaceMaterial>)>,
) {
    // A newly spawned part needs its region material assigned (the bakes can
    // arrive before the body object does).
    for part in &added {
        if state.baked_textures.contains_key(&part.agent) {
            state.bake_dirty.insert(part.agent);
        }
    }
    if state.bake_dirty.is_empty() {
        return;
    }
    let Some(body) = body else {
        state.bake_dirty.clear();
        return;
    };
    let mut draped = 0_usize;
    for (part, mut material) in &mut parts {
        if !state.bake_dirty.contains(&part.agent) {
            continue;
        }
        // A jellydoll's body wears the flat silhouette material
        // ([`crate::avatar_complexity`]); it hands the region materials back —
        // by marking the avatar bake-dirty again — when it stops.
        if complexity.is_jellied(part.agent) {
            continue;
        }
        let slot = part.region.baked_slot();
        let desired = match state
            .baked_textures
            .get(&part.agent)
            .and_then(|bakes| bakes.get(&slot))
        {
            // A published bake for this region: its per-avatar region material.
            Some(&id) => paint.bake_mats.region_material(
                part.agent,
                slot,
                id,
                &store,
                &mut paint.images,
                &mut paint.materials,
            ),
            // No bake for this region: the shared un-textured skin material.
            None => body.material.clone(),
        };
        if material.0 != desired {
            *material = MeshMaterial3d(desired);
            draped = draped.saturating_add(1);
        }
    }
    if draped > 0 {
        debug!("assigned bake material to {draped} avatar body part(s)");
    }
    state.bake_dirty.clear();
}

/// Fill each decoded avatar bake into the region materials parked on it (P14.2):
/// upload (and cache) the baked [`Image`], then drop it into every parked material's
/// `base_color_texture`. Mirrors
/// [`patch_parked_decoded_textures`](sl_viewer_world_objects::textures::patch_parked_decoded_textures)
/// — it re-scans the parked set for **any** decoded bake (not just a fresh decode
/// event), so a region material parked *after* its bake decoded is still filled, and
/// the per-frame overflow simply stays parked. A decode that failed leaves the
/// parked materials on their fallback skin tint.
///
/// New-image uploads spend the shared image budget
/// (`TextureApplyBudget::take_image`): a crowd rez that decodes many avatars'
/// bakes in one frame would otherwise upload every bake at once, adding to the
/// serial `extract_render_asset<GpuImage>` spike. A bake already uploaded (cached)
/// is free to reuse, so it always applies even with the budget spent.
pub(crate) fn apply_avatar_bake_textures(
    store: Res<DecodedTextures>,
    mut bake_mats: ResMut<AvatarBakeMaterials>,
    mut budget: ResMut<TextureApplyBudget>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<FaceMaterial>>,
) {
    let ready: Vec<TextureKey> = bake_mats
        .pending
        .keys()
        .copied()
        .filter(|id| bake_mats.images.contains_key(id) || store.get(*id).is_some())
        .collect();
    let mut filled = 0_usize;
    for id in ready {
        // A cached bake image is free; only a first-use upload spends image budget.
        // When the budget is spent, leave the uncached bake parked for a later frame.
        if !bake_mats.images.contains_key(&id) && !budget.take_image() {
            continue;
        }
        let Some(parked) = bake_mats.pending.remove(&id) else {
            continue;
        };
        let Some((image, alpha)) = bake_mats.ensure_bake(id, &store, &mut images) else {
            // The fetch failed: the parked regions keep their flat skin tint.
            continue;
        };
        for material_handle in parked {
            if let Some(mut material) = materials.get_mut(&material_handle) {
                apply_bake_image(&mut material.base, image.clone(), alpha.alpha_mode());
                filled = filled.saturating_add(1);
            }
        }
    }
    if filled > 0 {
        debug!("draped {filled} decoded bake(s) onto avatar body region material(s)");
    }
}

/// Our own avatar's **client-side** composited bake (P15.3): one uploaded
/// [`Image`] plus its composited-alpha classification per baked slot, built once
/// the client-side bake inputs ([`OwnBakeInputs`]) are assembled.
///
/// On a grid that publishes no server "Sunshine" bake for our own avatar
/// (OpenSim, and any grid without central baking) our own avatar would otherwise
/// stay an untextured cloud: the P14 `ingest_avatar_bakes` path finds no baked
/// UUIDs in our own appearance, so `assign_avatar_bake_materials` leaves our
/// body on the flat skin material. This resource instead holds the bake the
/// *viewer* composited from the worn wearable layers (P15.1/P15.2), which
/// `apply_own_local_bake` drapes over our own body regions — the client-bake
/// counterpart of the server bake other avatars (and our own on Second Life)
/// carry.
#[derive(Debug, Resource, Default)]
pub struct OwnLocalBake {
    /// The composited region image + its alpha classification, keyed by baked
    /// slot ([`BakeRegion::slot`]); a region with no worn layers is absent (so its
    /// body part keeps the flat skin material rather than a transparent bake).
    regions: HashMap<usize, (Handle<Image>, BakeAlpha)>,
    /// The [`OwnBakeInputs`] generation the composite was last built from, or `None`
    /// before the first build. When the inputs re-assemble (a runtime outfit change,
    /// or an appearance-editor live edit) their generation advances past this and
    /// [`apply_own_local_bake`] re-composites.
    built_generation: Option<u64>,
    /// The background composite task and the [`OwnBakeInputs`] generation it is
    /// compositing, while it runs — the composite is done off the frame thread
    /// (never blocked on) and its images installed on completion, a later frame.
    /// `None` when no composite is in flight; a newer generation supersedes an
    /// older in-flight one.
    task: Option<(u64, Task<CompositedRegions>)>,
}

/// The per-slot composited region images a background bake job produces: each
/// baked slot ([`BakeRegion::slot`]) with its not-yet-uploaded Bevy [`Image`] and
/// the composited-alpha classification for that region.
type CompositedRegions = Vec<(usize, Image, BakeAlpha)>;

impl OwnLocalBake {
    /// How many base-body regions the client-side composite actually produced —
    /// the own avatar's answer to "how many baked regions does this body have".
    ///
    /// The render-cost model ([`crate::avatar_complexity`]) charges per visible
    /// baked region, and reads those from the *published* bakes an
    /// `AvatarAppearance` carries. Your own avatar has no published bakes on a
    /// grid that does not central-bake — this client composites them locally
    /// instead (P15.3) — so without this its own cost would read zero while its
    /// body plainly renders. The reference has the same split and resolves it
    /// the same way, counting the own avatar's *local* textures
    /// (`isIndexLocalTexture` / `isTextureDefined(index, 0)`).
    pub(crate) fn region_count(&self) -> usize {
        self.regions.len()
    }

    /// Whether the composite covers the region of baked slot `slot`. The own
    /// name tag's rez state counts it as a defined bake, for the same reason
    /// [`region_count`](Self::region_count) exists.
    pub(crate) fn has_region(&self, slot: usize) -> bool {
        self.regions.contains_key(&slot)
    }

    /// Force the client-side bake to re-composite on the next
    /// `apply_own_local_bake` — the appearance editor calls this after a live
    /// texture / tint edit changes the worn bake inputs.
    pub const fn invalidate(&mut self) {
        self.built_generation = None;
    }
}

/// Composite one bake region of our own avatar from its ready client-side bake
/// inputs (P15.2) into the canonical baked RGBA image for that region, or `None`
/// when the region has no worn layers (an empty composite is wholly transparent
/// and would wrongly carve the region away).
///
/// The result is the orientation a Second Life baked texture is stored and
/// consumed in — the same bytes are both draped onto our own body (P15.3) and,
/// when published, J2C-encoded and uploaded (P15.4):
///
/// - **Vertical flip.** SL avatar `.llm` UVs are authored bottom-up (V = 0 at the
///   bottom), so the body samples a baked texture upside down relative to a
///   top-down decoded image. The compositor works top-down (like a fetched J2C),
///   which would land the head bake's chin/teeth on the forehead, so its rows are
///   flipped — matching how a server-published bake is stored (the reference
///   viewer bakes into a bottom-up GL surface), which is why the P14 fetched-bake
///   drape path renders straight without a flip.
/// - **Opaque eyes.** The eyeball is an opaque surface, but our simplified eye
///   composite carries only the iris layer (not the opaque sclera base the
///   reference eye layer-set builds), whose transparent surround would classify
///   the bake as masked and carve the eyeballs into empty sockets — so the eye
///   region is forced fully opaque.
pub(crate) fn composite_own_region(
    inputs: &OwnBakeInputs,
    region: BakeRegion,
) -> Option<DecodedTexture> {
    composite_region_from_layers(region, inputs.region_layers(region))
}

/// Composite one bake region from an owned layer list — the layer-list form of
/// `composite_own_region`, borrowing no ECS state so it runs on the background
/// composite task (`run_local_bake_job`). `None` for an empty region (no worn
/// layers). See `composite_own_region` for the flip / opaque-eye rationale.
fn composite_region_from_layers(region: BakeRegion, layers: &[Layer]) -> Option<DecodedTexture> {
    bake_region(region, layers)
}

/// Composite our own avatar's ready client-side bake inputs (P15.2) into one
/// image + alpha classification per baked slot: composite each bake region
/// ([`composite_region_from_layers`]), classify the composited alpha (so an alpha
/// wearable carved into the bake renders masked, P14.3), and build (not yet upload)
/// a Bevy [`Image`]. Runs on a background [`AsyncComputeTaskPool`] task off the
/// frame thread ([`apply_own_local_bake`] uploads the images on completion) — the
/// per-region composite (layer blend + resample + V-flip + alpha classification)
/// is the ~55 ms hitch this avoids stalling on. A region with no worn layers is
/// skipped.
fn run_local_bake_job(job: &LocalBakeJob) -> CompositedRegions {
    let mut regions: CompositedRegions = Vec::new();
    let mut summary: Vec<String> = Vec::new();
    for (region, layers) in &job.regions {
        let Some(decoded) = composite_region_from_layers(*region, layers) else {
            continue;
        };
        let alpha = classify_bake_alpha(&decoded);
        regions.push((
            region.slot(),
            upload_decoded(&decoded, TextureUpload::WORLD_COLOR),
            alpha,
        ));
        summary.push(format!(
            "{}={} layer(s)/{alpha:?}",
            region.name(),
            layers.len()
        ));
    }
    info!(
        "composited client-side bake for own avatar: {}",
        summary.join(" ")
    );
    regions
}

/// The owned inputs a background client-side bake composite needs: each non-empty
/// bake region's layer list, cloned out of [`OwnBakeInputs`] so the composite runs
/// on an [`AsyncComputeTaskPool`] task without borrowing ECS state.
struct LocalBakeJob {
    /// Each bake region paired with its (owned) composite layer list.
    regions: Vec<(BakeRegion, Vec<Layer>)>,
}

/// Drape our own avatar's locally composited client-side bake (P15.3) over its
/// body regions when the grid publishes no server bake for us (OpenSim).
///
/// Once the bake inputs are assembled (`OwnBakeInputs::is_ready`) the composite
/// is built on a background task (`run_local_bake_job`) and, for each of our own
/// body parts whose
/// region the grid did **not** bake for us, the composited region image is set as
/// that region's material — reusing the same per-`(agent, slot)` material slot the
/// P14 server-bake path uses, so a server bake (Second Life) cleanly wins over the
/// local one. Runs every frame but idempotent: it only re-assigns a body part
/// whose material actually differs, so it self-heals after
/// [`assign_avatar_bake_materials`] resets a part on a fresh appearance, and lands
/// on parts that spawn after the composite is ready.
pub(crate) fn apply_own_local_bake(
    identity: Res<SlIdentity>,
    inputs: Res<OwnBakeInputs>,
    state: Res<AvatarState>,
    body: Option<Res<AvatarBody>>,
    mut local: ResMut<OwnLocalBake>,
    mut paint: BakePaint,
    mut parts: Query<(&AvatarBodyPart, &mut MeshMaterial3d<FaceMaterial>)>,
) {
    // Nothing to drape until the body assets loaded, the bake inputs are ready,
    // and we know which agent is our own avatar.
    if body.is_none() || !inputs.is_ready() {
        return;
    }
    let Some(agent) = identity.agent_id else {
        return;
    };
    // Spawn a background composite when the current inputs generation is not built
    // and none is already compositing it (a fresh outfit → new generation
    // supersedes an in-flight older one). The composite runs off the frame thread;
    // a region with no worn layers (a server-bake grid, where the layers are gated
    // off, or an empty outfit) composites nothing, so skip the task and mark built.
    let generation = inputs.generation();
    if local.built_generation != Some(generation)
        && local
            .task
            .as_ref()
            .is_none_or(|(task_gen, _task)| *task_gen != generation)
    {
        let regions: Vec<(BakeRegion, Vec<Layer>)> = BakeRegion::ALL
            .into_iter()
            .filter_map(|region| {
                let layers = inputs.region_layers(region);
                (!layers.is_empty()).then(|| (region, layers.to_vec()))
            })
            .collect();
        if regions.is_empty() {
            local.regions.clear();
            local.built_generation = Some(generation);
        } else {
            let job = LocalBakeJob { regions };
            local.task = Some((
                generation,
                AsyncComputeTaskPool::get().spawn(async move { run_local_bake_job(&job) }),
            ));
        }
    }
    // Install a finished composite (never blocking on it — `poll_once` yields
    // `None` while it is still running, so its images land a later frame).
    let finished = local
        .task
        .as_mut()
        .and_then(|(task_gen, task)| block_on(poll_once(task)).map(|regions| (*task_gen, regions)));
    if let Some((task_generation, composited)) = finished {
        let mut regions = HashMap::new();
        for (slot, image, alpha) in composited {
            let handle = paint.images.add(image);
            let _prev = regions.insert(slot, (handle, alpha));
        }
        local.regions = regions;
        local.built_generation = Some(task_generation);
        local.task = None;
    }
    if local.regions.is_empty() {
        return;
    }
    let mut draped = 0_usize;
    for (part, mut material) in &mut parts {
        if part.agent != agent {
            continue;
        }
        let slot = part.region.baked_slot();
        // A server-published bake for this region wins (P14 / Second Life); the
        // local composite only fills regions the grid did not bake for us.
        if state
            .baked_textures
            .get(&agent)
            .is_some_and(|bakes| bakes.contains_key(&slot))
        {
            continue;
        }
        let Some((image, alpha)) = local.regions.get(&slot) else {
            continue;
        };
        let desired = paint.bake_mats.local_region_material(
            agent,
            slot,
            image.clone(),
            *alpha,
            &mut paint.materials,
        );
        if material.0 != desired {
            *material = MeshMaterial3d(desired);
            draped = draped.saturating_add(1);
        }
    }
    if draped > 0 {
        debug!("draped client-side bake onto {draped} own avatar body part(s)");
    }
}

/// Render our own avatar from its worn shape rather than the server's echoed
/// appearance (R12).
///
/// On a legacy-bake grid the `AvatarAppearance.visual_params` the sim broadcasts
/// for our own avatar is only ever what *we* last published, so a placeholder
/// there deforms our own body (an all-`128` set half-applies every asymmetric
/// body morph → a bloated, spiking avatar). Resolve the real transmitted vector
/// from the worn wearables ([`OwnBakeInputs::visual_params`] — the same bytes
/// [`drive_bake_publish`](crate::bake_publish::drive_bake_publish) advertises) and
/// install it as our own avatar's cached appearance whenever it differs, flagging
/// the avatar for re-shaping. Self-healing: it re-asserts the worn shape if a
/// later server appearance overwrites it, and picks up a re-outfit; a param no
/// worn wearable sets falls back to its table default (the neutral Ruth shape).
pub(crate) fn apply_own_shape_from_wearables(
    identity: Res<SlIdentity>,
    inputs: Res<OwnBakeInputs>,
    library: Option<Res<AvatarAssetLibrary>>,
    mut state: ResMut<AvatarState>,
) {
    if !inputs.is_ready() {
        return;
    }
    let (Some(library), Some(agent)) = (library, identity.agent_id) else {
        return;
    };
    let bytes = inputs.visual_params(library.params());
    if state.appearances.get(&agent) == Some(&bytes) {
        return;
    }
    let _prev = state.appearances.insert(agent, bytes);
    state.appearance_dirty.insert(agent);
    debug!("resolved own avatar shape from worn wearables");
}

/// How long a re-marked avatar's dirty state must stay quiet (no further
/// marks) before its appearance is re-applied — coalesces the appearance →
/// body-spawn → bake-decode trigger cascade, whose triggers land frames
/// apart, into one rebuild instead of one per trigger.
const APPEARANCE_QUIET_SECS: f64 = 0.3;

/// The longest a re-marked avatar may be deferred by the quiet window — a
/// steady re-mark stream (e.g. a live appearance edit) still resolves at
/// least this often.
const APPEARANCE_MAX_WAIT_SECS: f64 = 1.0;

/// The default for [`AppearanceApplyBudget`]: resolving an avatar's shape
/// re-morphs every base body part and re-uploads their meshes (multi-ms for a
/// heavy avatar), so a crowd streaming in is spread across frames rather than
/// resolved in one.
const DEFAULT_APPEARANCE_APPLY_BUDGET: usize = 2;

/// The per-frame cap on avatars whose appearance
/// `apply_avatar_appearance` resolves and re-meshes (see
/// `DEFAULT_APPEARANCE_APPLY_BUDGET`).
#[derive(Debug, Resource)]
pub struct AppearanceApplyBudget {
    /// How many avatars may be resolved + re-meshed each frame.
    per_frame: usize,
}

impl Default for AppearanceApplyBudget {
    fn default() -> Self {
        let per_frame = std::env::var("SL_VIEWER_APPEARANCE_APPLY_BUDGET")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_APPEARANCE_APPLY_BUDGET);
        Self { per_frame }
    }
}

/// The three read-only facts an appearance fold is paced by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the clock, the per-frame
/// budget that spreads a crowd across frames, and our own agent id (whose
/// appearance jumps the queue).
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct AppearanceFold<'w> {
    /// The frame clock.
    time: Res<'w, Time>,
    /// How many avatars may re-fold per frame.
    budget: Res<'w, AppearanceApplyBudget>,
    /// Our own agent, folded first.
    identity: Res<'w, SlIdentity>,
}

/// What an appearance fold is rebuilt *from*, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the avatar asset library the
/// morph targets and skeleton come out of, the decoded textures a clothing mask
/// is sampled from, and the debug gain applied to the collision-volume
/// displacement.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct AppearanceAssets<'w> {
    /// The skeleton / morph / wearable library; absent when none loaded, which
    /// makes the whole fold a no-op.
    library: Option<Res<'w, AvatarAssetLibrary>>,
    /// The decoded textures, for the baked clothing masks.
    store: Res<'w, DecodedTextures>,
    /// The live A/B gain on the collision-volume displacement (P34.3).
    volume_gain: Res<'w, VolumeMorphGain>,
    /// The run's debug avatar knobs: whether body physics is forced on.
    overrides: Res<'w, crate::avatar_overrides::AvatarOverrides>,
}

/// The body entities an appearance fold rebuilds, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the parts whose morphed
/// meshes are replaced, the roots re-planted by a shoe lift, the mesh store the
/// new geometry is uploaded into, and the commands that carry the rest.
#[expect(
    missing_debug_implementations,
    reason = "the mesh store is a Bevy `Assets<T>` collection, which does not implement \
              Debug; a hand-written impl could only print the field names"
)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct AppearanceBody<'w, 's> {
    /// The mesh store the re-morphed geometry is uploaded into.
    meshes: ResMut<'w, Assets<Mesh>>,
    /// What re-describes the rebuilt parts.
    commands: Commands<'w, 's>,
    /// Newly spawned parts, which need their first morphed mesh.
    added: Query<'w, 's, &'static AvatarBodyPart, Added<AvatarBodyPart>>,
    /// Every base body part and the mesh it draws.
    parts: Query<'w, 's, (Entity, &'static AvatarBodyPart, &'static mut Mesh3d)>,
    /// The rigged body roots, re-planted when their shape's plant changes.
    anchors: PlantedAnchors<'w, 's>,
}

/// The rigged body roots, as something that moves their plant needs them;
/// disjoint from the sphere anchors and the body parts.
pub(crate) type PlantedAnchors<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, Option<&'static mut AvatarInterp>),
    (
        With<AvatarAnchor>,
        Without<AvatarSphere>,
        Without<AvatarBodyPart>,
    ),
>;

/// Move `agent`'s already-spawned body up by `lift` metres.
///
/// The dead-reckoner writes the anchor from its [`AvatarInterp`] every frame, so
/// the interpolation is shifted with the transform. Shifting the transform alone
/// lasts one frame on a stationary avatar, until its next object update.
pub(crate) fn replant_body(
    state: &AvatarState,
    anchors: &mut PlantedAnchors,
    agent: AgentKey,
    lift: f32,
) {
    if lift.abs() <= f32::EPSILON {
        return;
    }
    let Some(entities) = state.objects.get(&agent) else {
        return;
    };
    if let Ok((mut transform, interp)) = anchors.get_mut(entities.anchor) {
        transform.translation.y += lift;
        if let Some(mut interp) = interp {
            interp.rebase(Vec3::new(0.0, lift, 0.0));
        }
    }
}

/// Apply each rigged avatar's appearance (P13.3 morphs + P13.4 skeletal shape):
/// resolve an `AvatarAppearance.visual_params` vector once into its
/// driver-propagated, sex-gated weights, then (a) rebuild every affected base
/// part's mesh from the morph-target deltas so the body takes its real shape and
/// (b) re-deform the skeleton instance's joint transforms so the avatar's
/// proportions (height, limb / head scale, hips) match. Re-applied whenever a
/// newer appearance arrives.
///
/// The work is deferred and idempotent: a fresh appearance (or a body part that
/// just spawned, matched by [`Added`]) marks the avatar dirty, and the
/// appearance is (re)built from the cached vector — so an appearance that arrives
/// before the body still lands once the body exists. A no-op when no avatar asset
/// library loaded (avatars stay as un-shaped bodies or spheres).
///
/// The rebuild is budgeted and debounced: at most [`AppearanceApplyBudget`]
/// avatars resolve per frame (own avatar first), a never-shaped avatar
/// resolves immediately, and a re-marked one waits `APPEARANCE_QUIET_SECS`
/// of quiet (capped at `APPEARANCE_MAX_WAIT_SECS`) so the appearance →
/// body-spawn → bake-decode cascade coalesces instead of re-meshing the whole
/// body once per trigger. Deferral is safe: a later pass re-reads the newest
/// cached appearance vector.
pub(crate) fn apply_avatar_appearance(
    mut events: MessageReader<SlEvent>,
    mut decoded: MessageReader<TextureDecoded>,
    assets: AppearanceAssets,
    mut state: ResMut<AvatarState>,
    fold: AppearanceFold,
    mut bodies: AppearanceBody,
) {
    // A decoded baked texture of a masked body region (head / upper / lower)
    // supplies the clothing-morph mask, so re-shape any avatar wearing it: its
    // flared morphs were applied unmasked until the bake decoded (P14.5).
    for &TextureDecoded(id) in decoded.read() {
        let wearers: Vec<AgentKey> = state
            .baked_textures
            .iter()
            .filter(|(_, bakes)| {
                bakes
                    .iter()
                    .any(|(&slot, &bake)| bake == id && is_masked_body_slot(slot))
            })
            .map(|(&agent, _)| agent)
            .collect();
        for agent in wearers {
            state.appearance_dirty.insert(agent);
        }
    }
    // Fold any fresh appearance vectors into the cache and flag those avatars.
    for event in events.read() {
        if let SlSessionEvent::AvatarAppearance(appearance) = &event.0 {
            // No visual params, no appearance: keep the last one (the reference
            // discards the whole message; `ingest_avatar_bakes` logs it).
            if !appearance.has_visual_params() {
                continue;
            }
            state
                .appearances
                .insert(appearance.avatar_id, appearance.visual_params.clone());
            // The base skirt mesh renders only when the skirt bake is visible (the
            // reference viewer's `isWearingWearableType(WT_SKIRT) &&
            // isTextureVisible(TEX_SKIRT_BAKED)`, which for another avatar reduces
            // to the baked slot holding a real, non-invisible texture).
            let skirt_visible = appearance
                .texture_entry
                .texture_id(avatar_texture::SKIRT_BAKED)
                .is_some_and(avatar_texture::is_bake_visible);
            state
                .skirt_visible
                .insert(appearance.avatar_id, skirt_visible);
            debug!(
                "appearance for {}: skirt {}",
                appearance.avatar_id,
                if skirt_visible { "worn" } else { "not worn" }
            );
            state.appearance_dirty.insert(appearance.avatar_id);
        }
    }
    // A body part that just spawned needs its cached appearance applied (the
    // appearance can arrive before the body object does). The joints spawn with
    // the same body, so this one signal covers both morphs and skeleton.
    for part in &bodies.added {
        if state.appearances.contains_key(&part.agent) {
            state.appearance_dirty.insert(part.agent);
        }
    }
    // Fold this frame's fresh marks into the debounce ledger. The marking
    // sites stay cheap set-inserts; draining the set here means a re-mark of
    // a still-pending avatar refreshes its `last` stamp and restarts the
    // quiet window.
    let now = fold.time.elapsed_secs_f64();
    let marks = std::mem::take(&mut state.appearance_dirty);
    for agent in marks {
        state
            .appearance_pending
            .entry(agent)
            .and_modify(|stamps| stamps.last = now)
            .or_insert(AppearanceDirtyStamps {
                first: now,
                last: now,
            });
    }
    if state.appearance_pending.is_empty() {
        return;
    }
    let Some(library) = assets.library else {
        state.appearance_pending.clear();
        return;
    };
    // Pick this frame's avatars: a never-shaped avatar (no recorded
    // deformations) resolves immediately — first visibility wins — while a
    // re-marked one waits for its trigger cascade to go quiet (bounded by the
    // max wait). The own avatar goes first so our own body never queues
    // behind a crowd, and the per-frame budget spreads a crowd across frames.
    let mut eligible: Vec<AgentKey> = state
        .appearance_pending
        .iter()
        .filter(|(agent, stamps)| {
            !state.deformations.contains_key(agent)
                || now - stamps.last >= APPEARANCE_QUIET_SECS
                || now - stamps.first >= APPEARANCE_MAX_WAIT_SECS
        })
        .map(|(&agent, _)| agent)
        .collect();
    if eligible.is_empty() {
        return;
    }
    if let Some(own) = fold.identity.agent_id
        && let Some(position) = eligible.iter().position(|&agent| agent == own)
    {
        eligible.swap(0, position);
    }
    eligible.truncate(fold.budget.per_frame);
    // The chosen avatars' deformations / volumes / physics are about to be
    // re-resolved below: wake the pose gate so it re-poses them next frame.
    state.bump_pose_inputs();
    // Piggybacks on the pose-gate diagnostics: a steady stream here means some
    // caller re-marks appearances dirty (each re-apply rebuilds part meshes and
    // re-resolves the shape — real per-event cost worth tracing).
    if std::env::var_os("SL_VIEWER_LOG_POSE_GATE").is_some() {
        info!(
            "appearance re-apply: {} of {} pending avatar(s)",
            eligible.len(),
            state.appearance_pending.len()
        );
    }
    // Resolve each dirty avatar's appearance once into its morph weights and the
    // deformed joint transforms (both share one `ResolvedParams`).
    let log_geometry = std::env::var_os("SL_VIEWER_LOG_AVATAR_GEOMETRY").is_some();
    // The reference viewer's `physics_test` switch (P34.2): every `Max_Effect` is
    // zero unless a tuned physics wearable turns it on, so this is what makes the
    // bounce visible on an avatar that wears none.
    let force_physics = assets.overrides.motion.body_physics_forced;
    // The debug A/B knob for the collision-volume displacement (P34.3), live-toggled
    // by the `V` key.
    let volume_gain = assets.volume_gain.gain;
    let mut morph_weights: HashMap<AgentKey, MorphWeights> = HashMap::new();
    // The rest weights of the per-frame runtime morph params (P31.12a), kept
    // apart from the baked shape so a part's render-time morph targets start at
    // the avatar's own resolved values rather than zero.
    let mut runtime_weights: HashMap<AgentKey, MorphWeights> = HashMap::new();
    let mut deformations: HashMap<AgentKey, SkeletalDeformations> = HashMap::new();
    // The per-avatar root drop resolved from the shape (R23).
    let mut root_drops: HashMap<AgentKey, f32> = HashMap::new();
    // The per-avatar seat drop (pelvis rest height above the root) resolved from
    // the shape — the seated placement drops the anchor by this (hips on target).
    let mut seat_drops: HashMap<AgentKey, f32> = HashMap::new();
    // The shape's collision-volume displacements per avatar (P34.3).
    let mut volumes: HashMap<AgentKey, VolumeDeformations> = HashMap::new();
    // The ingested body-physics configuration per avatar (P34.1).
    let mut physics: HashMap<AgentKey, BodyPhysics> = HashMap::new();
    // The rest deformed joint **world** matrices per avatar, for the geometry
    // diagnostic (R13) to name an outlier vertex by. Only the log reads them: the
    // standing check on the same skinning is the render harness's.
    let mut world_matrices: HashMap<AgentKey, Vec<Mat4>> = HashMap::new();
    for &agent in &eligible {
        if let Some(bytes) = state.appearances.get(&agent) {
            let resolved = ResolvedParams::from_appearance(library.params(), bytes);
            // Bake every shape morph except the per-frame runtime params, which
            // the render-time morph pipeline (P31.12a) drives instead.
            morph_weights.insert(
                agent,
                MorphWeights::from_resolved_static(library.params(), &resolved),
            );
            runtime_weights.insert(
                agent,
                MorphWeights::from_resolved_runtime(library.params(), &resolved),
            );
            // Ingest the physics wearable off the same resolved appearance (P34.1):
            // the spring-damper settings and driven morph params the body-physics
            // motions need. The morph targets they drive are among the runtime
            // params above, so the bounce needs no re-bake.
            let mut body = BodyPhysics::from_resolved(library.params(), &resolved);
            if force_physics {
                body.force_max_effect(crate::body_physics::FORCED_MAX_EFFECT);
            }
            physics.insert(agent, body);
            let deform = SkeletalDeformations::from_resolved(library.params(), &resolved);
            // The shape's collision-volume displacements: the volumes are bindable
            // joints, so this is what makes a worn rigged-mesh body follow the shape
            // sliders — the system body's morph targets cannot reach it. Both the
            // morph params' `<volume_morph>` children (P34.3, the chest / belly /
            // butt / head sliders) and the skeletal params' inherited bone scale
            // (P34.4, height / thickness / limb length) land in the one accumulation.
            let mut volume = VolumeDeformations::from_resolved_with_skeleton(
                library.params(),
                &resolved,
                library.character_skeleton(),
            );
            if (volume_gain - 1.0).abs() > f32::EPSILON {
                volume.amplify(volume_gain);
            }
            // Fold in the worn rigged meshes' joint position overrides (R1) so a
            // fitted mesh body/head poses the skeleton to the positions its
            // inverse-bind matrices were baked against, rather than the plain shape.
            let overrides = state.effective_joint_overrides(agent).unwrap_or_default();
            // The shape's root plant (R23): the `computeBodySize` quantities of
            // the deformed (and override-posed) chain, lifted by the shape's
            // `Hover` param, decide how far below the wire Z (the capsule
            // centre) the body root sits. Worn-shoe foot offsets (R17) fold in
            // through the metrics' foot term.
            if let Some(metrics) = library.skeleton().body_size_metrics(&deform, &overrides) {
                let hover = resolved.weight(AVATAR_HOVER_PARAM).unwrap_or(0.0);
                root_drops.insert(
                    agent,
                    root_drop_from_metrics(&metrics, hover, overrides.pelvis_fixup()),
                );
                seat_drops.insert(agent, metrics.pelvis_local_z);
            }
            if log_geometry {
                world_matrices.insert(
                    agent,
                    library.skeleton().deformed_world_matrices(
                        &deform,
                        &volume,
                        &overrides,
                        &AnimationPose::default(),
                    ),
                );
            }
            deformations.insert(agent, deform);
            volumes.insert(agent, volume);
        }
    }
    // Record each avatar's resolved deformations so the animation driver (P18.3)
    // can re-run the skeletal recurrence with the playing motion folded in.
    for (agent, deform) in deformations {
        let _prev = state.deformations.insert(agent, deform);
    }
    // Re-plant each avatar whose resolved root drop changed (R23): the shape
    // (height sliders, hover, worn shoes, a mesh body's joint overrides) moves
    // the plant, so an already-spawned (possibly stationary) body is re-planted
    // straight away rather than waiting for its next position update. The rest
    // drop is the previous value for an avatar whose appearance resolves for
    // the first time — the drop its body was spawned with.
    let rest_drop = library
        .skeleton()
        .body_size_metrics(&SkeletalDeformations::default(), &JointOverrides::default())
        .map_or_else(
            || library.pelvis_height(),
            |metrics| root_drop_from_metrics(&metrics, 0.0, 0.0),
        );
    for (agent, drop) in root_drops {
        let previous = state.root_drops.insert(agent, drop).unwrap_or(rest_drop);
        replant_body(&state, &mut bodies.anchors, agent, previous - drop);
    }
    // The seat drop needs no re-plant: a seated avatar's anchor is rewritten every
    // frame by `place_seated_avatars`, which reads this straight back.
    for (agent, drop) in seat_drops {
        let _previous = state.seat_drops.insert(agent, drop);
    }
    // …and its resolved collision-volume displacements, which the same per-frame
    // recurrence folds into the volume joints a rigged mesh body rides (P34.3).
    for (agent, volume) in volumes {
        if !volume.is_empty() {
            debug!(
                "shape displaces {} collision volume(s) for {agent}",
                volume.len()
            );
            if log_geometry {
                for (name, deform) in volume.iter() {
                    let [sx, sy, sz] = deform.scale;
                    let [px, py, pz] = deform.position;
                    debug!(
                        "  volume {name}: scale ({sx:+.4},{sy:+.4},{sz:+.4}) \
                         pos ({px:+.4},{py:+.4},{pz:+.4})"
                    );
                }
            }
        }
        let _prev = state.volume_deformations.insert(agent, volume);
    }
    // Record each avatar's ingested body physics (P34.1) for the per-frame
    // simulation to drive (P34.2).
    for (agent, body) in physics {
        if !body.motions().is_empty() {
            let active = body
                .motions()
                .iter()
                .filter(|config| config.settings.is_active())
                .count();
            debug!(
                "body physics for {agent}: {active} of {} motion(s) active",
                body.motions().len()
            );
        }
        let _prev = state.body_physics.insert(agent, body);
    }
    // Rebuild the mesh of every part belonging to a resolved avatar, masking its
    // clothing morphs by the region's decoded bake where one is available (P14.5).
    let mut morphed_parts = 0_usize;
    for (entity, part, mut mesh) in &mut bodies.parts {
        if let Some(weights) = morph_weights.get(&part.agent)
            && let Some(loaded) = library.parts().get(part.part)
        {
            let morphed = match part_clothing_mask(
                &library,
                &assets.store,
                state.baked_textures.get(&part.agent),
                part.region,
                &loaded.mesh,
            ) {
                Some(mask) => weights.apply_masked(&loaded.mesh, &mask),
                None => weights.apply(&loaded.mesh),
            };
            if log_geometry {
                let skin = match &loaded.binding {
                    LoadedBinding::Skinned(skin) => Some(skin),
                    LoadedBinding::Rigid(_) => None,
                };
                log_geometry_outliers(
                    part.region,
                    &loaded.mesh,
                    morphed.positions(),
                    skin,
                    world_matrices.get(&part.agent).map(Vec::as_slice),
                    library.skeleton(),
                );
            }
            let mut bevy_mesh = to_bevy_morphed_mesh(&loaded.mesh, &morphed);
            // Layer the per-frame runtime morphs this part carries onto the baked
            // geometry as Bevy native morph targets (P31.12a), and give the part
            // a `MeshMorphWeights` seeded at each param's resolved rest weight so
            // an un-driven avatar renders identically while a driver can still
            // animate blink / physics without re-baking the body.
            attach_runtime_morphs(
                &mut bodies.commands,
                entity,
                &mut bevy_mesh,
                &loaded.mesh,
                runtime_weights.get(&part.agent),
            );
            *mesh = Mesh3d(bodies.meshes.add(bevy_mesh));
            morphed_parts = morphed_parts.saturating_add(1);
        }
    }
    // Phase 4: there are no per-avatar joint entities to re-set — the resolved
    // deformations recorded above feed the GPU-avatar rest solve
    // (`compose_rest_joints`), which the staging pass re-composes on the
    // `pose_inputs_generation` bump `bump_pose_inputs` raised.
    if morphed_parts > 0 {
        debug!(
            "shaped {morphed_parts} body part(s) across {} avatar(s)",
            morph_weights.len()
        );
    }
    for agent in &eligible {
        let _stamps = state.appearance_pending.remove(agent);
    }
}

/// Per-frame overrides for avatar runtime morph params (P31.12a): the eye-blink
/// ([[viewer-p31-12b]]) and body-physics ([[viewer-p34-1]]) drivers write a named
/// param's target weight here, keyed by avatar, and `apply_avatar_runtime_morphs`
/// folds each into the affected parts' `MeshMorphWeights` every frame. A param
/// with no entry stays at its appearance-resolved rest weight.
#[derive(Resource, Debug, Default)]
pub struct AvatarRuntimeMorphs {
    /// Per avatar, the current override weight of each runtime param it drives.
    by_agent: HashMap<AgentKey, HashMap<String, f32>>,
}

impl AvatarRuntimeMorphs {
    /// Set the per-frame weight of one runtime morph `param` on `agent` (a
    /// driver calls this every frame it wants the param off its rest value).
    ///
    /// An already-known param is updated in place: the drivers push every param they
    /// own each frame (the hand-pose cross-fade alone drives thirteen), so the naive
    /// `insert(param.to_owned(), …)` would allocate a `String` per param per avatar
    /// per frame just to overwrite the key it already has.
    pub fn set(&mut self, agent: AgentKey, param: &str, weight: f32) {
        let params = self.by_agent.entry(agent).or_default();
        if let Some(slot) = params.get_mut(param) {
            *slot = weight;
        } else {
            let _absent = params.insert(param.to_owned(), weight);
        }
    }

    /// Drop the override of one runtime morph `param` on `agent`, letting it fall
    /// back to its appearance-resolved rest weight.
    ///
    /// The body-physics driver (P34.2) releases the params of a motion that is
    /// switched off this way, rather than leaving them where the last bounce put
    /// them.
    pub fn clear(&mut self, agent: AgentKey, param: &str) {
        if let Some(params) = self.by_agent.get_mut(&agent) {
            let _dropped = params.remove(param);
        }
    }

    /// Drop every override of every avatar not in `live` (they have despawned),
    /// so a long session does not accumulate the drivers' state for avatars that
    /// left.
    pub(crate) fn retain(&mut self, live: &impl Fn(AgentKey) -> bool) {
        self.by_agent.retain(|&agent, _params| live(agent));
    }

    /// The current override weight of `param` on `agent`, if a driver set one.
    fn weight(&self, agent: AgentKey, param: &str) -> Option<f32> {
        self.by_agent.get(&agent)?.get(param).copied()
    }
}

/// The per-frame runtime morph params attached to one avatar base part
/// (P31.12a), parallel to the part mesh's Bevy morph targets and its
/// `MeshMorphWeights` weight slots.
///
/// Recorded when [`apply_avatar_appearance`] rebuilds a part that carries any
/// runtime morph, so [`apply_avatar_runtime_morphs`] can map an avatar's named
/// override weights onto the right weight index without touching the mesh asset.
#[derive(Component, Debug, Clone)]
pub(crate) struct RuntimeMorphParams {
    /// Runtime morph-target names, in the mesh's morph-target (weight) order.
    names: Vec<String>,
    /// Each param's rest (appearance-resolved) weight — the value the per-frame
    /// driver falls back to when it is not overriding that param.
    rest: Vec<f32>,
}

/// Attach the per-frame runtime morph targets a base part carries to its rebuilt
/// `bevy_mesh`, and (re)seed the part entity's `MeshMorphWeights` +
/// [`RuntimeMorphParams`] at the avatar's resolved rest weights (P31.12a).
///
/// A part with none of the [`RUNTIME_MORPH_PARAMS`] gets no morph machinery. The
/// rest weight of a target comes from the avatar's runtime [`MorphWeights`]
/// (`0.0` for an un-driven param such as an open-eye blink), so the seeded mesh
/// renders identically to the fully-baked body until a driver moves a weight.
fn attach_runtime_morphs(
    commands: &mut Commands,
    entity: Entity,
    bevy_mesh: &mut Mesh,
    base: &BaseMesh,
    runtime_weights: Option<&MorphWeights>,
) {
    let Some(targets) = to_bevy_runtime_morph_targets(base, RUNTIME_MORPH_PARAMS) else {
        return;
    };
    let rest: Vec<f32> = targets
        .names()
        .iter()
        .map(|name| runtime_weights.map_or(0.0, |weights| weights.weight(name)))
        .collect();
    let names = targets.names().to_vec();
    targets.attach_to(bevy_mesh);
    commands.entity(entity).insert((
        MeshMorphWeights::Value {
            weights: rest.clone(),
        },
        RuntimeMorphParams { names, rest },
    ));
}

/// Fold each avatar's per-frame runtime morph overrides ([`AvatarRuntimeMorphs`])
/// into its parts' `MeshMorphWeights` every frame (P31.12a).
///
/// For each part with runtime morphs, every weight slot is set to its driver
/// override if one is present, else to its appearance-resolved rest weight — so
/// a driver need only push the params it is currently animating and everything
/// else holds the avatar's own shape.
///
/// The weights are compared before any mutable deref: a `Mut` deref alone marks
/// `MeshMorphWeights` changed and re-uploads the part's morph weights, so an
/// idle avatar (no blink mid-cycle, no body-physics displacement) must take the
/// read-only path and upload nothing.
pub(crate) fn apply_avatar_runtime_morphs(
    morphs: Res<AvatarRuntimeMorphs>,
    mut parts: Query<(&AvatarBodyPart, &RuntimeMorphParams, &mut MeshMorphWeights)>,
) {
    for (part, params, mut weights) in &mut parts {
        let MeshMorphWeights::Value { weights: current } = weights.as_ref() else {
            continue;
        };
        let desired = |index: usize, name: &String| {
            let rest = params.rest.get(index).copied().unwrap_or(0.0);
            morphs.weight(part.agent, name).unwrap_or(rest)
        };
        // A slot missing from the weight vector cannot be written below either,
        // so it never counts as a difference (else it would force the mutable
        // pass every frame without effect). Bit-equality is deliberate: the
        // question is "would the write change the stored value", not a numeric
        // tolerance.
        let unchanged = params.names.iter().enumerate().all(|(index, name)| {
            current
                .get(index)
                .is_none_or(|slot| slot.to_bits() == desired(index, name).to_bits())
        });
        if unchanged {
            continue;
        }
        let MeshMorphWeights::Value { weights } = &mut *weights else {
            continue;
        };
        for (index, name) in params.names.iter().enumerate() {
            let value = desired(index, name);
            if let Some(slot) = weights.get_mut(index) {
                *slot = value;
            }
        }
    }
}

/// Env-gated (`SL_VIEWER_LOG_AVATAR_GEOMETRY`) diagnostic for localising a
/// rest-pose base-body geometry artifact (R13): reproduce the GPU matrix-palette
/// skinning on the CPU for each vertex of a skinned part and log the vertices the
/// skinning displaces furthest from their (morphed) rest position.
///
/// At a true bind pose every skin matrix is identity, so this displacement is
/// ~0; but the skeletal-deformation visual params move the joints off the
/// bindpose the base part's inverse-binds were baked against, so a vertex bound to
/// the *wrong* joint (the reference viewer's joint-render-data list is per-side)
/// is dragged away and spikes even at rest. Each logged vertex carries the
/// render-list index its weight selects and the skeleton joint that index
/// resolves to, so the offending part / vertex / joint is named directly.
///
/// The skinning itself is [`cpu_skin_vertex`], which the render harness's
/// `cpu_skinning_violations` holds every vertex of the avatar scenes to — so
/// that check, not this log, is the standing R13 detector, and this stays as the
/// tool for *naming* the vertex once a live body shows one.
fn log_geometry_outliers(
    region: BodyRegion,
    base: &BaseMesh,
    morphed_positions: &[[f32; 3]],
    skin: Option<&BaseMeshSkin>,
    world_matrices: Option<&[Mat4]>,
    skeleton: &BevySkeleton,
) {
    let weights = base.weights();
    let (Some(skin), Some(world)) = (skin, world_matrices) else {
        return;
    };
    // One-shot dump of the reconstructed joint-render-data list (raw weight index
    // -> skeleton joint), the table the per-vertex weight's integer part indexes.
    let render_list: Vec<(usize, Option<&str>)> = skin
        .joints
        .iter()
        .map(|&joint| (joint, skeleton.joint_name(joint)))
        .collect();
    info!("geom[{region:?}] render-data list: {render_list:?}");
    let count = weights.len().min(morphed_positions.len());
    let mut displacements: Vec<(f32, usize, usize)> = Vec::with_capacity(count);
    for index in 0..count {
        let (Some(&weight), Some(rest)) = (weights.get(index), morphed_positions.get(index)) else {
            continue;
        };
        let rest = Vec3::from_array(*rest);
        let Some(skinned) = cpu_skin_vertex(rest, weight, skin, world) else {
            continue;
        };
        // `distance` is glam's own subtraction/length, so it stays clear of the
        // workspace `arithmetic_side_effects` lint the `Vec3` `-` operator trips.
        displacements.push((skinned.distance(rest), index, weight.joint));
    }
    displacements.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for &(distance, index, slot) in displacements.iter().take(10) {
        let joint = skin.joints.get(slot).copied();
        let name = joint.and_then(|joint| skeleton.joint_name(joint));
        let rest = morphed_positions.get(index).copied().unwrap_or_default();
        info!(
            "geom[{region:?}] v{index} skin-disp {distance:.3} \
             at rest ({:.3},{:.3},{:.3}) render-slot {slot} -> joint {joint:?} {name:?}",
            rest[0], rest[1], rest[2]
        );
    }
}

/// Whether a baked-texture `slot` supplies a clothing-morph mask (P14.5) — the
/// head, upper-body and lower-body region bakes, whose alpha channel masks the
/// flared clothing morphs. A decode of one of these re-shapes the wearing avatar.
const fn is_masked_body_slot(slot: usize) -> bool {
    slot == avatar_texture::HEAD_BAKED
        || slot == avatar_texture::UPPER_BAKED
        || slot == avatar_texture::LOWER_BAKED
}

/// The per-vertex clothing-morph mask (P14.5) for one base part, sampled from its
/// region's decoded baked texture, or `None` when the part has no masked morphs,
/// no published bake for its region, or the bake has not decoded yet (its morphs
/// then apply unmasked — the full flare — until the bake arrives and re-shapes it).
fn part_clothing_mask(
    library: &AvatarAssetLibrary,
    store: &DecodedTextures,
    baked: Option<&HashMap<usize, TextureKey>>,
    region: BodyRegion,
    mesh: &BaseMesh,
) -> Option<PartMorphMask> {
    let region_name = region.morph_mask_region()?;
    if !library.masks().has_region(region_name) {
        return None;
    }
    let id = *baked?.get(&region.baked_slot())?;
    let decoded = store.get(id)?;
    let texture = morph_mask_texture(decoded);
    let mask = library.masks().sample_part(mesh, region_name, &texture);
    if mask.is_empty() { None } else { Some(mask) }
}

/// The channel of a decoded region bake the clothing-morph mask (P14.5) samples.
///
/// A Second Life server bake is a **5-component** `R G B alpha M` image: the
/// fifth channel is the clothing-coverage mask, which the reference viewer
/// decodes separately (`decodeChannels(aux, .., 4, ..)` into `mAuxRawImage`) and
/// feeds to `LLAvatarAppearance::applyMorphMask` as a single-component image. So
/// when the decode kept that channel, the mask is the aux plane at stride 1.
///
/// Everything else — a four-component bake, an OpenSim region that never
/// composites a fifth channel, a placeholder texture — samples the RGBA alpha at
/// stride 4 instead. A source with no alpha channel at all decodes to opaque
/// alpha (255), which masks nothing: the correct fallback when a bake carries no
/// clothing coverage (Firestorm's null-aux path), where the morphs apply at full
/// flare.
fn morph_mask_texture(decoded: &DecodedTexture) -> MaskTexture<'_> {
    let (pixels, components) = decoded.aux.as_ref().map_or_else(
        || (&*decoded.pixels, RGBA_CHANNELS),
        |aux| (&**aux, MASK_CHANNELS),
    );
    MaskTexture {
        pixels,
        width: usize::try_from(decoded.width).unwrap_or(0),
        height: usize::try_from(decoded.height).unwrap_or(0),
        components,
    }
}

/// Show or hide each rigged base-part mesh from the avatar's worn items (P13.5
/// whole-mesh show/hide): hide a whole base region (head / hair / eyes / upper /
/// lower / skirt) when a worn attachment face carries the matching
/// `IMG_USE_BAKED_*` sentinel (a mesh body replacing it), and render the skirt
/// part only when the avatar's `TEX_SKIRT_BAKED` slot holds a visible bake.
///
/// A region is also hidden when its whole baked texture is transparent (P14.3):
/// an alpha wearable carved the entire region away (typically a worn mesh body),
/// which the `IMG_USE_BAKED_*` sentinel path may not signal on its own.
///
/// Runs every frame — cheap (a handful of parts per avatar, and only the rare
/// `IMG_USE_BAKED_*`-bearing attachment is chased) and idempotent: it only writes
/// a [`Visibility`] that actually changed, so it never churns change-detection.
/// The clothing-morph alpha masks (P14.5) — the per-vertex flared-cuff carving —
/// are a *geometry* mask applied in [`apply_avatar_appearance`], not a visibility
/// toggle, so they are not handled here.
pub(crate) fn apply_avatar_part_visibility(
    state: Res<AvatarState>,
    bake_mats: Res<AvatarBakeMaterials>,
    complexity: Res<crate::avatar_complexity::AvatarComplexityModel>,
    mut parts: Query<(&AvatarBodyPart, &mut Visibility)>,
) {
    let hidden = state.hidden_slots_per_agent();
    let mut changed = 0_usize;
    for (part, mut visibility) in &mut parts {
        // A jellydoll shows every region it has and no hair, whatever its worn
        // items say — its attachments are hidden, so honouring their region
        // hides would leave a mesh-body wearer with no silhouette at all
        // (the reference's `updateMeshVisibility` jellydoll branch).
        if complexity.is_jellied(part.agent) {
            let desired = if crate::avatar_complexity::jellied_region_visible(part.region) {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if *visibility != desired {
                *visibility = desired;
                changed = changed.saturating_add(1);
            }
            continue;
        }
        let slot = part.region.baked_slot();
        // Hidden either by a worn mesh's `IMG_USE_BAKED_*` sentinel (P13.5) or by
        // the region's own bake being wholly carved away by alpha (P14.3).
        let alpha_hidden = state
            .baked_textures
            .get(&part.agent)
            .and_then(|bakes| bakes.get(&slot))
            .is_some_and(|&id| bake_mats.region_transparent(id));
        // A region baked `IMG_INVISIBLE` by a worn system alpha layer is hidden
        // outright (R22), matching the reference viewer's `isTextureVisible`.
        let invisible = state
            .invisible_regions
            .get(&part.agent)
            .is_some_and(|slots| slots.contains(&slot));
        let region_hidden = alpha_hidden
            || invisible
            || hidden
                .get(&part.agent)
                .is_some_and(|slots| slots.contains(&slot));
        let visible = match part.region {
            // A skirt shows only when worn (and not itself replaced by a mesh).
            BodyRegion::Skirt => {
                !region_hidden
                    && state
                        .skirt_visible
                        .get(&part.agent)
                        .copied()
                        .unwrap_or(false)
            }
            _other => !region_hidden,
        };
        let desired = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != desired {
            *visibility = desired;
            changed = changed.saturating_add(1);
        }
    }
    if changed > 0 {
        debug!("updated visibility of {changed} avatar body part(s)");
    }
}

/// Texture each bake-on-mesh (BoM) rigged-mesh face from its wearer's own baked
/// texture (P17.3 / R22): a modern mesh body's faces carry an `IMG_USE_BAKED_*`
/// sentinel meaning "show the avatar's own baked skin here". Each such [`BomFace`]
/// owns its material (built by `bom_face_material`); this system fills it every
/// frame to reproduce the reference viewer's per-face handling of the sampled bake:
///
/// - **Per-face tint.** The reference multiplies the baked texture by the face's
///   `TextureEntry` colour (its vertex colour, `llface.cpp`). A fully-transparent
///   tint (alpha `0`) makes the face invisible — the mechanism a mesh body uses to
///   hide its unused alpha-cut / "onion shell" layers — so such a face is hidden by
///   visibility rather than drawn as opaque skin (R22d/R22e). A non-white tint
///   multiplies the bake.
/// - **Opaque — the bake alpha is ignored.** A 5-channel server bake never
///   satisfies `getPoolTypeFromTE`'s `getComponents()==4` alpha test, so a
///   BoM face with an opaque tint and no material is batched into `sSimpleFaces`
///   (`llvovolume.cpp`) — the opaque simple pass, which does *not* alpha-test. The
///   bake's composited alpha carves the *system* avatar body (and drives region
///   hiding), not this mesh-body attachment; applying it here made bare skin
///   see-through and cut UV-seam rings into the arm (R22d). Only a non-opaque
///   *tint* blends; a fully-transparent tint hides the face (above).
/// - **Neutral fallback.** Until the wearer's bake resolves the face shows the
///   neutral `BOM_FALLBACK_COLOR` (matching the reference `IMG_DEFAULT`), not the
///   reddish skin placeholder (R22f).
/// - **UV placement.** The face's `TextureEntry` UV transform is applied, as the
///   reference applies `xform` to a baked face like any other.
///
/// The sampled bake comes from the wearer's fetched server / universal bake
/// (`AvatarBakeMaterials::ensure_bake`, covering both the classic
/// `BODY_BAKE_SLOTS` and the `UNIVERSAL_BAKE_SLOTS` a mesh body's arms / legs
/// use), falling back to the material draped on the wearer's matching base-body
/// region by the client-side composite (OpenSim own avatar,
/// [`apply_own_local_bake`]). Runs every frame and is idempotent.
pub(crate) fn apply_bom_face_materials(
    state: Res<AvatarState>,
    store: Res<DecodedTextures>,
    mut paint: BakePaint,
    parts: Query<(&AvatarBodyPart, &MeshMaterial3d<FaceMaterial>), Without<BomFace>>,
    mut faces: Query<
        (&BomFace, &MeshMaterial3d<FaceMaterial>, &mut Visibility),
        Without<AvatarBodyPart>,
    >,
    overrides: Res<crate::avatar_overrides::AvatarOverrides>,
    // Diagnostic-only (R22h): the last per-(agent, slot) resolution tally logged,
    // so the summary is emitted only when it changes (see the loop below).
    mut last_tally: Local<String>,
) {
    if faces.is_empty() {
        return;
    }
    // The material each avatar base-body region currently wears, keyed by (agent,
    // baked slot) — used only as the fallback bake source for a classic-slot face on
    // a grid whose bake reached the body region but not `baked_textures` (the
    // OpenSim own-avatar client-side composite).
    let mut part_materials: HashMap<(AgentKey, usize), Handle<FaceMaterial>> = HashMap::new();
    for (part, material) in &parts {
        let _prev =
            part_materials.insert((part.agent, part.region.baked_slot()), material.0.clone());
    }
    // Phase 1: resolve the bake each needed (agent, slot) samples to its decoded
    // image + whether it carries alpha (so the face blends). Prefer the wearer's
    // fetched bake — this covers both classic and universal slots — else read the
    // image already draped on the base-body region material.
    let mut needed: HashSet<(AgentKey, usize)> = HashSet::new();
    for (face, _, _) in &faces {
        let _new = needed.insert((face.agent, face.slot));
    }
    let mut region_bake: HashMap<(AgentKey, usize), (Handle<Image>, bool)> = HashMap::new();
    for &(agent, slot) in &needed {
        if let Some(&id) = state
            .baked_textures
            .get(&agent)
            .and_then(|bakes| bakes.get(&slot))
            && let Some((image, alpha)) = paint.bake_mats.ensure_bake(id, &store, &mut paint.images)
        {
            let _prev = region_bake.insert((agent, slot), (image, alpha != BakeAlpha::Opaque));
            continue;
        }
        if let Some(handle) = part_materials.get(&(agent, slot))
            && let Some(material) = paint.materials.get(handle)
            && let Some(image) = material.base.base_color_texture.clone()
        {
            let has_alpha = !matches!(material.base.alpha_mode, AlphaMode::Opaque);
            let _prev = region_bake.insert((agent, slot), (image, has_alpha));
        }
    }
    // Phase 2: fill each face's own material + drive its visibility.
    let mut retextured = 0_usize;
    // Diagnostic tally (R22h): per (agent, slot), how many visible BoM faces the
    // wearer's bake resolved vs fell back to the neutral placeholder — the direct
    // signal for "this avatar's `upper` never textures" (gated by
    // `SL_VIEWER_LOG_AVATAR_FACES`; logged after the loop only when it changes).
    let mut tally: HashMap<(AgentKey, usize), (usize, usize)> = HashMap::new();
    for (face, material, mut visibility) in &mut faces {
        // Alpha-cut / onion-shell hiding: a face the wearer set fully transparent
        // (TE tint alpha 0) is invisible in the reference — hide it rather than
        // drawing opaque skin over the layer it was meant to reveal.
        if face.tint[3] == 0 {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            continue;
        }
        if *visibility == Visibility::Hidden {
            *visibility = Visibility::Inherited;
        }
        // A mesh-body BoM face is opaque for bare skin, but alpha-**masks** when a
        // worn alpha layer has carved the bake transparent (`BakeAlpha::Masked` /
        // `Transparent`), so a region the wearer hid — e.g. the feet under mesh
        // boots — does not render. Only the *carved* case masks: bare skin
        // classifies as `BakeAlpha::Opaque` and stays opaque, so it never goes
        // see-through and no UV-seam ring appears on an un-alpha'd arm (the R22d
        // regression came from masking an *un-carved* bake). The per-face TE tint
        // still wins: a non-opaque tint blends (reference `color_alpha` → alpha
        // pool); a fully-transparent tint is hidden by visibility above.
        let bake = region_bake.get(&(face.agent, face.slot));
        let bake_has_alpha = bake.is_some_and(|&(_, has_alpha)| has_alpha);
        let alpha_mode = bom_face_alpha_mode(face.tint[3], bake_has_alpha);
        let (texture, base_color) = if overrides.diagnostic_skin
            == Some(crate::avatar_overrides::DiagnosticSkin::UvGrid)
        {
            // Diagnostic (R22): render the mesh's UV mapping as a grid, so a broken
            // grid (UV-mapping problem) can be told apart from a continuous one
            // (seams are baked skin content). Same per-face UV transform as the bake.
            (
                Some(paint.bake_mats.debug_grid(&mut paint.images)),
                Color::WHITE,
            )
        } else if overrides.diagnostic_skin == Some(crate::avatar_overrides::DiagnosticSkin::Flat) {
            // Diagnostic (R22): drop the bake and render a flat neutral skin so a
            // texture/UV-seam artifact (vanishes) can be told apart from a
            // geometry/normals one (persists — still lit by the mesh normals).
            (None, Color::srgb(0.6, 0.6, 0.6))
        } else {
            match bake {
                Some((image, _)) => (Some(image.clone()), tint_color(face.tint)),
                // No bake resolved yet: neutral fallback (reference IMG_DEFAULT), not
                // the reddish skin placeholder.
                None => (None, BOM_FALLBACK_COLOR),
            }
        };
        if log_avatar_faces_enabled() {
            let resolved = region_bake.contains_key(&(face.agent, face.slot));
            let counts = tally.entry((face.agent, face.slot)).or_insert((0, 0));
            counts.0 = counts.0.saturating_add(1);
            if resolved {
                counts.1 = counts.1.saturating_add(1);
            }
        }
        // Only touch the material when something actually changed — `get_mut` marks
        // the asset modified (rebuilding its bind group), so an unconditional write
        // every frame would needlessly re-upload every BoM face.
        let up_to_date = paint.materials.get(&material.0).is_some_and(|current| {
            current.base.base_color_texture == texture
                && current.base.base_color == base_color
                && current.base.alpha_mode == alpha_mode
                && current.base.uv_transform == face.uv
        });
        if up_to_date {
            continue;
        }
        let Some(mut material) = paint.materials.get_mut(&material.0) else {
            continue;
        };
        material.base.base_color_texture = texture;
        material.base.base_color = base_color;
        material.base.alpha_mode = alpha_mode;
        material.base.uv_transform = face.uv;
        retextured = retextured.saturating_add(1);
    }
    if retextured > 0 {
        debug!("retextured {retextured} bake-on-mesh face(s) from their wearer's bake");
    }
    if log_avatar_faces_enabled() && !tally.is_empty() {
        let mut lines: Vec<String> = tally
            .iter()
            .map(|(&(agent, slot), &(total, resolved))| {
                let name = bake_service_slot_name(slot).unwrap_or("?");
                format!("{agent} {slot}({name}) {resolved}/{total}")
            })
            .collect();
        lines.sort();
        let summary = lines.join("; ");
        if *last_tally != summary {
            info!("BoM face bake resolution [agent slot(name) textured/total]: {summary}");
            *last_tally = summary;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AvatarEntities, AvatarState, BAKE_ALPHA_MASK_THRESHOLD, BakeAlpha, BodySizeMetrics,
        HashMap, HashSet, MASK_CHANNELS, RGBA_CHANNELS, SeatChainQuery, Seated, SeatedTarget,
        SlEvent, SlIdentity, SlSessionEvent, TextureManager, bake_slot_ids, body_root_transform,
        bom_face_alpha_mode, classify_bake_alpha, coarse_translation, drop_to_hips,
        ingest_avatar_bakes, invisible_body_slots, morph_mask_texture, root_drop_from_metrics,
        seat_world_transform, seated_offset, should_refetch_bakes, visible_body_bakes,
    };
    use bevy::ecs::message::Messages;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::ecs::world::World;
    use bevy::math::{Quat, Vec3};
    use bevy::prelude::{AlphaMode, Transform};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::AvatarAppearance;
    use sl_client_bevy::{
        AgentKey, BakeRegion, CircuitId, CoarseLocation, Object, ObjectMotion, RegionHandle,
        RegionLocalObjectId, Rotation, ScopedObjectId, TextureEntry, TextureFace, TextureKey, Uuid,
        Vector, avatar_texture,
    };
    use sl_viewer_kit::avatar_assets::BodyRegion;
    use sl_viewer_kit::coords::{sl_rotation_to_quat, sl_to_bevy_rotation};
    use sl_viewer_world_api::NameAlias;

    /// The zero vector (`Vector` does not derive `Default`).
    const fn zero() -> Vector {
        Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }
    }

    /// A minimal avatar object at `position` with an identity (facing) rotation.
    fn avatar_object_at(position: Vector) -> Object {
        Object {
            region_handle: RegionHandle(0),
            local_id: RegionLocalObjectId(1),
            circuit: CircuitId::new(1),
            full_id: Uuid::from_u128(1).into(),
            parent_id: RegionLocalObjectId(0),
            pcode: sl_client_bevy::pcode::AVATAR,
            state: 0,
            crc: 0,
            material: 0,
            click_action: 0,
            update_flags: 0,
            scale: Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
            motion: ObjectMotion {
                position,
                velocity: zero(),
                acceleration: zero(),
                rotation: Rotation {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                    s: 1.0,
                },
                angular_velocity: zero(),
                collision_plane: None,
            },
            owner_id: Uuid::from_u128(0),
            sound: Uuid::from_u128(0),
            gain: 0.0,
            sound_flags: 0,
            sound_radius: 0.0,
            text: String::new(),
            text_color: [0; 4],
            name_value: String::new(),
            media_url: None,
            texture_entry: Vec::new(),
            texture_anim: Vec::new(),
            texture_animation: None,
            shape: sl_client_bevy::PrimShapeParams::default(),
            particle_system: Vec::new(),
            particles: None,
            data: Vec::new(),
            extra_params: Vec::new(),
            extra: sl_client_bevy::ObjectExtraParams::default(),
            properties: None,
            joint_type: 0,
            joint_pivot: zero(),
            joint_axis_or_anchor: zero(),
        }
    }

    /// A seated avatar's offset is its wire pose in **pure Second Life space** — the
    /// parent-relative position with no axis swap and no root drop, plus the SL
    /// rotation — so composing it under the seat entity's basis change places it
    /// exactly like a linkset child prim at the same offset (the reference's
    /// `sitOnObject` `rel_pos` / `rel_rot`). A regression that applied the SL→Bevy
    /// axis swap here (double-swapping under the seat) or subtracted a root drop (the
    /// pelvis correction the reference skips while seated) would trip this.
    #[test]
    fn seated_offset_is_pure_sl_with_no_root_drop() {
        let mut object = avatar_object_at(Vector {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        });
        // A quarter turn about Second Life Z, to check the rotation is the SL
        // quaternion, not the axis-swapped object rotation.
        let rotation = Rotation {
            x: 0.0,
            y: 0.0,
            z: core::f32::consts::FRAC_1_SQRT_2,
            s: core::f32::consts::FRAC_1_SQRT_2,
        };
        object.motion.rotation = rotation.clone();
        let offset = seated_offset(&object);
        assert_eq!(
            offset.translation,
            Vec3::new(1.0, 2.0, 3.0),
            "pure Second Life translation — no axis swap, no root drop",
        );
        assert_eq!(
            offset.rotation,
            sl_rotation_to_quat(&rotation),
            "the Second Life rotation, not the axis-swapped object rotation",
        );
        assert_eq!(offset.scale, Vec3::ONE);
    }

    /// Removing a seat object unseats exactly its riders: their seated state clears
    /// and the [`Seated`] tag is stripped (so the dead-reckoner resumes), while an
    /// avatar seated on a *different* object is untouched. This is the guard against
    /// an avatar left frozen, invisibly parented, to a seat that was deleted or
    /// culled without the simulator's own stand update.
    #[test]
    fn removing_a_seat_unseats_only_its_riders() -> Result<(), Box<dyn core::error::Error>> {
        use bevy::ecs::world::CommandQueue;
        use bevy::prelude::{App, Commands, Transform};

        let mut app = App::new();
        // A dummy anchor tagged `Seated`, standing in for the rider's body root.
        let rider_anchor = app.world_mut().spawn(Seated).id();
        let rider_label = app.world_mut().spawn_empty().id();
        let other_anchor = app.world_mut().spawn(Seated).id();
        let other_label = app.world_mut().spawn_empty().id();

        let seat = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(42));
        let other_seat = ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(99));
        let rider = AgentKey::from(Uuid::from_u128(7));
        let other = AgentKey::from(Uuid::from_u128(8));

        let mut state = AvatarState::default();
        state.seated.insert(
            rider,
            SeatedTarget {
                seat,
                offset: Transform::IDENTITY,
            },
        );
        state.objects.insert(
            rider,
            AvatarEntities {
                anchor: rider_anchor,
                label: rider_label,
            },
        );
        state.seated.insert(
            other,
            SeatedTarget {
                seat: other_seat,
                offset: Transform::IDENTITY,
            },
        );
        state.objects.insert(
            other,
            AvatarEntities {
                anchor: other_anchor,
                label: other_label,
            },
        );

        // Remove the seat and apply the deferred `Seated`-tag removal.
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, app.world());
            state.unseat_from_seat(seat, &mut commands);
        }
        queue.apply(app.world_mut());

        assert!(!state.is_seated(rider), "the seat's rider was unseated");
        assert!(
            app.world().get::<Seated>(rider_anchor).is_none(),
            "the rider's Seated tag was stripped",
        );
        assert!(
            state.is_seated(other),
            "an avatar on a different seat is untouched",
        );
        assert!(
            app.world().get::<Seated>(other_anchor).is_some(),
            "the untouched rider keeps its Seated tag",
        );
        Ok(())
    }

    /// A vehicle handed over to a neighbour region carries its rider with it:
    /// the session announces the region entered's copy (same key, a new scoped
    /// id) before it retires the copy left behind, and the rider — re-sent
    /// seated on the new copy only a moment later — must already be riding it
    /// when the old copy's removal comes, not be unseated by it and drawn where
    /// it stood before it sat. Another object arriving, and a rider of another
    /// seat, are left alone.
    #[test]
    fn a_seat_handed_over_carries_its_rider_to_the_new_copy()
    -> Result<(), Box<dyn core::error::Error>> {
        use bevy::ecs::world::CommandQueue;
        use bevy::prelude::{App, Commands, Transform};

        let mut app = App::new();
        let rider_anchor = app.world_mut().spawn(Seated).id();
        let rider_label = app.world_mut().spawn_empty().id();
        let rider = AgentKey::from(Uuid::from_u128(7));
        let other = AgentKey::from(Uuid::from_u128(8));

        // The vehicle as the region left streamed it, and a bystander prim.
        let vehicle_key = 0xBEA7_u128;
        let mut left = avatar_object_at(zero());
        left.pcode = sl_client_bevy::pcode::PRIMITIVE;
        left.full_id = Uuid::from_u128(vehicle_key).into();
        left.local_id = RegionLocalObjectId(42);
        let mut bystander = left.clone();
        bystander.full_id = Uuid::from_u128(0x0B5E).into();
        bystander.local_id = RegionLocalObjectId(99);

        let mut state = AvatarState::default();
        state.track_object(&left);
        state.track_object(&bystander);
        state.seated.insert(
            rider,
            SeatedTarget {
                seat: left.scoped_id(),
                offset: Transform::IDENTITY,
            },
        );
        state.seated.insert(
            other,
            SeatedTarget {
                seat: bystander.scoped_id(),
                offset: Transform::IDENTITY,
            },
        );
        state.objects.insert(
            rider,
            AvatarEntities {
                anchor: rider_anchor,
                label: rider_label,
            },
        );

        // Another prim arriving next door moves nobody.
        let mut stranger = left.clone();
        stranger.circuit = CircuitId::new(2);
        stranger.full_id = Uuid::from_u128(0x5A1D).into();
        stranger.local_id = RegionLocalObjectId(7);
        state.track_object(&stranger);
        assert_eq!(
            state.seated.get(&rider).map(|target| target.seat),
            Some(left.scoped_id()),
            "an unrelated arrival leaves the rider where it sat"
        );

        // The region entered's copy arrives, then the old copy is removed.
        let mut entered = left.clone();
        entered.circuit = CircuitId::new(2);
        entered.local_id = RegionLocalObjectId(1042);
        state.track_object(&entered);
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, app.world());
            state.forget_object(left.scoped_id());
            state.unseat_from_seat(left.scoped_id(), &mut commands);
        }
        queue.apply(app.world_mut());

        assert_eq!(
            state.seated.get(&rider).map(|target| target.seat),
            Some(entered.scoped_id()),
            "the rider rides the region entered's copy"
        );
        assert!(
            app.world().get::<Seated>(rider_anchor).is_some(),
            "the rider keeps its Seated tag through the removal of the old copy",
        );
        assert_eq!(
            state.seated.get(&other).map(|target| target.seat),
            Some(bystander.scoped_id()),
            "a rider of another seat is untouched"
        );
        Ok(())
    }

    /// The seated pose drops by the pelvis height along the **sit orientation's
    /// up**, so the hips land on the sit target. Upright (identity sit rotation),
    /// the drop is straight down Second Life Z; the sit rotation is preserved. A
    /// regression that dropped along world up (ignoring a reclined seat) or by the
    /// wrong amount — the ~1 m "avatar floats above the seat" bug — would trip here.
    #[test]
    fn drop_to_hips_lowers_by_the_pelvis_height_along_the_sit_up() {
        let seat_drop = 1.067;
        // Upright sit at (1, 2, 3) in the seat frame.
        let upright = Transform {
            translation: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let dropped = drop_to_hips(upright, seat_drop);
        // Pure-SL space: up is +Z, so the drop subtracts from Z only.
        assert_eq!(dropped.translation, Vec3::new(1.0, 2.0, 3.0 - seat_drop));
        assert_eq!(dropped.rotation, Quat::IDENTITY, "the sit rotation is kept");

        // A quarter-turn about SL X tips the avatar's up (+Z) onto +Y, so the drop
        // moves along Y instead — the reclined-seat case.
        let tipped = Transform {
            rotation: Quat::from_rotation_x(-core::f32::consts::FRAC_PI_2),
            ..upright
        };
        let dropped = drop_to_hips(tipped, seat_drop);
        assert!(
            (dropped.translation.y - (2.0 - seat_drop)).abs() < 1.0e-5
                && (dropped.translation.z - 3.0).abs() < 1.0e-5,
            "a tilted seat drops along the avatar's up, got {:?}",
            dropped.translation,
        );
    }

    /// [`seat_world_transform`] composes the seat's world pose from the chain of
    /// **local** transforms, matching exactly what Bevy's `PostUpdate` propagation
    /// produces for the same hierarchy — but read from this frame's locals rather
    /// than the frame-late `GlobalTransform`. That is what locks a seated rider
    /// rigidly to a moving vehicle (`viewer-seated-avatar-vehicle-rubberband`). A
    /// child-prim seat (the avatar sat on a non-root prim of a linkset) must compose
    /// `root · child`, so this checks a root seat and a child seat alike against the
    /// propagated ground truth.
    #[test]
    fn seat_world_transform_matches_propagation() -> Result<(), Box<dyn core::error::Error>> {
        use bevy::ecs::system::SystemState;
        use bevy::prelude::{App, ChildOf, GlobalTransform, TransformPlugin};

        let mut app = App::new();
        app.add_plugins(TransformPlugin);

        // A linkset: a moved-and-rotated root prim, plus a child prim at a local
        // offset — the two seat topologies a rider can sit on.
        let root_local = Transform::from_translation(Vec3::new(10.0, 0.0, 5.0))
            .with_rotation(Quat::from_rotation_y(core::f32::consts::FRAC_PI_2));
        let child_local = Transform::from_translation(Vec3::new(0.0, 0.0, 2.0));
        let root = app.world_mut().spawn(root_local).id();
        let child = app.world_mut().spawn((child_local, ChildOf(root))).id();

        // Let propagation compute the ground-truth `GlobalTransform`s.
        app.update();

        let mut system_state: SystemState<SeatChainQuery> = SystemState::new(app.world_mut());
        // `SystemState::get` is fallible and `expect` is denied workspace-wide.
        let chain = system_state
            .get(app.world())
            .ok()
            .ok_or("the seat-chain query must build")?;

        for entity in [root, child] {
            let composed =
                seat_world_transform(entity, &chain).ok_or("entity should be in the chain")?;
            let propagated = app
                .world()
                .get::<GlobalTransform>(entity)
                .ok_or("entity should have a propagated global transform")?
                .compute_transform();
            assert!(
                composed
                    .translation
                    .abs_diff_eq(propagated.translation, 1.0e-5),
                "composed translation {:?} matches propagation {:?}",
                composed.translation,
                propagated.translation,
            );
            assert!(
                composed.rotation.abs_diff_eq(propagated.rotation, 1.0e-5),
                "composed rotation {:?} matches propagation {:?}",
                composed.rotation,
                propagated.rotation,
            );
        }
        Ok(())
    }

    /// The placeholder's render handles are attached by the render pass, not the
    /// spawn: a bare [`AvatarSphere`] marker is enough to be dressed, every sphere
    /// shares the one mesh and the one material (so the stores hold exactly one of
    /// each however many avatars appear), and an already-dressed sphere keeps the
    /// handles it has rather than being re-inserted every frame.
    #[test]
    fn spheres_are_dressed_from_the_marker_and_share_one_mesh()
    -> Result<(), Box<dyn core::error::Error>> {
        use super::{AvatarPlaceholderAssets, AvatarSphere, dress_avatar_spheres};
        use bevy::prelude::{App, Assets, Handle, Mesh, Mesh3d, MeshMaterial3d, Update};
        use sl_viewer_kit::face_material::FaceMaterial;

        let mut app = App::new();
        app.init_resource::<AvatarPlaceholderAssets>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<FaceMaterial>>()
            .add_systems(Update, dress_avatar_spheres);

        let first = app.world_mut().spawn(AvatarSphere).id();
        app.update();

        let second = app.world_mut().spawn(AvatarSphere).id();
        app.update();

        let handles = |app: &App, entity| -> Option<(Handle<Mesh>, Handle<FaceMaterial>)> {
            let mesh = app.world().get::<Mesh3d>(entity)?;
            let material = app.world().get::<MeshMaterial3d<FaceMaterial>>(entity)?;
            Some((mesh.0.clone(), material.0.clone()))
        };
        let (first_mesh, first_material) =
            handles(&app, first).ok_or("the first sphere must be dressed")?;
        let (second_mesh, second_material) =
            handles(&app, second).ok_or("the second sphere must be dressed")?;
        assert_eq!(first_mesh, second_mesh);
        assert_eq!(first_material, second_material);
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
        assert_eq!(app.world().resource::<Assets<FaceMaterial>>().len(), 1);

        // A third pass leaves the dressed spheres exactly as they are.
        app.update();
        assert_eq!(
            handles(&app, first).ok_or("the first sphere stays dressed")?,
            (first_mesh, first_material),
        );
        Ok(())
    }

    /// The client-side bake asks for its region materials every frame; only a
    /// call that changes a material may mark it modified, since a modified
    /// material marks every mesh using it as changed.
    #[test]
    fn an_unchanged_local_bake_leaves_its_material_untouched()
    -> Result<(), Box<dyn core::error::Error>> {
        use super::{AvatarBakeMaterials, BakeAlpha};
        use bevy::asset::{AssetApp as _, AssetEvent, AssetPlugin};
        use bevy::prelude::{App, Assets, Handle, Image, Messages, TaskPoolPlugin};
        use sl_viewer_kit::face_material::FaceMaterial;

        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .init_asset::<FaceMaterial>();
        let mut bakes = AvatarBakeMaterials::default();
        let agent: super::AgentKey = Uuid::from_u128(0x77).into();
        let mut cursor = app
            .world()
            .resource::<Messages<AssetEvent<FaceMaterial>>>()
            .get_cursor();
        // Whether draping `alpha` reported the material modified.
        let mut drape = |alpha: BakeAlpha| -> bool {
            let _handle = bakes.local_region_material(
                agent,
                0,
                Handle::<Image>::default(),
                alpha,
                &mut app.world_mut().resource_mut::<Assets<FaceMaterial>>(),
            );
            app.update();
            cursor
                .read(app.world().resource::<Messages<AssetEvent<FaceMaterial>>>())
                .any(|event| matches!(event, AssetEvent::Modified { .. }))
        };

        assert!(drape(BakeAlpha::Opaque), "the first drape fills it");
        assert!(!drape(BakeAlpha::Opaque), "the same bake again is no write");
        assert!(drape(BakeAlpha::Masked), "a new alpha mode is one");
        Ok(())
    }

    /// A coarse location maps its whole-metre region-relative position through the
    /// Second Life → Bevy axis map (Second Life `(x, y, z)` → Bevy `(x, z, -y)`),
    /// with no region offset for a same-region (root) dot.
    #[test]
    fn coarse_translation_maps_through_axis_swap() {
        let location = CoarseLocation {
            agent_id: AgentKey::from(Uuid::from_u128(1)),
            x: 10,
            y: 20,
            z: 24,
        };
        assert_eq!(
            coarse_translation(&location, 0.0, 0.0),
            Vec3::new(10.0, 24.0, -20.0)
        );
    }

    /// A neighbour region's coarse dot is offset by the region's east/north metres
    /// from the scene origin before the axis swap, so it lands on that neighbour's
    /// terrain (R24): a dot one region (256 m) east and 256 m north maps its local
    /// `(10, 20)` to Bevy `(266, 24, -276)`.
    #[test]
    fn coarse_translation_offsets_a_neighbour_region() {
        let location = CoarseLocation {
            agent_id: AgentKey::from(Uuid::from_u128(1)),
            x: 10,
            y: 20,
            z: 24,
        };
        assert_eq!(
            coarse_translation(&location, 256.0, 256.0),
            Vec3::new(266.0, 24.0, -276.0)
        );
    }

    /// A NameValue seed fills the legacy name instantly, never clobbers a
    /// record the display-name cap already resolved, and only touches the
    /// title when a `Title` pair is present.
    #[test]
    fn name_value_seed_merges_without_clobbering() {
        use sl_client_bevy::DisplayName;

        let agent: super::AgentKey = Uuid::from_u128(0x51).into();
        let mut state = AvatarState::default();

        state.seed_name_fields(
            agent,
            Some("Avatar".to_owned()),
            Some("Tester".to_owned()),
            Some("Crew Chief".to_owned()),
        );
        assert_eq!(state.name_of(agent), Some("Avatar Tester"));
        assert_eq!(state.title_of(agent), Some("Crew Chief"));
        assert_eq!(state.label_text(agent), "Avatar Tester");

        // The cap answers: display name + username take over, legacy refreshed.
        let record = DisplayName {
            id: agent,
            username: "avatar.tester".to_owned(),
            display_name: "Shiny Name".to_owned(),
            legacy_first_name: "Avatar".to_owned(),
            legacy_last_name: "Tester".to_owned(),
            is_display_name_default: false,
            ..DisplayName::default()
        };
        assert!(state.merge_display_name_record(&record));
        assert_eq!(state.label_text(agent), "Shiny Name");
        // `name_of` (the wire-facing accessor) still answers the LEGACY name.
        assert_eq!(state.name_of(agent), Some("Avatar Tester"));

        // A later NameValue seed must not clobber the cap record.
        state.seed_name_fields(
            agent,
            Some("Avatar".to_owned()),
            Some("Tester".to_owned()),
            Some("Crew Chief".to_owned()),
        );
        assert_eq!(state.label_text(agent), "Shiny Name");

        // A `Title`-less update leaves the title alone; an empty one clears it.
        state.seed_name_fields(
            agent,
            Some("Avatar".to_owned()),
            Some("Tester".to_owned()),
            None,
        );
        assert_eq!(state.title_of(agent), Some("Crew Chief"));
        state.seed_name_fields(agent, None, None, Some(String::new()));
        assert_eq!(state.title_of(agent), None);
    }

    /// A `missing` display-name placeholder changes nothing — the legacy
    /// fallback (OpenSim, unresolvable ids) stays authoritative.
    #[test]
    fn missing_display_name_keeps_legacy_fallback() {
        use sl_client_bevy::DisplayName;

        let agent: super::AgentKey = Uuid::from_u128(0x52).into();
        let mut state = AvatarState::default();
        state.names.entry(agent).or_default().legacy = Some("Old Timer".to_owned());
        let record = DisplayName {
            id: agent,
            missing: true,
            ..DisplayName::default()
        };
        assert!(!state.merge_display_name_record(&record));
        assert_eq!(state.label_text(agent), "Old Timer");
    }

    /// An alias renames someone everywhere a name is drawn, and nowhere a name
    /// is *used*: the shown name becomes the quoted alias, the grid's own
    /// answers stay exactly as they were, and the wire-facing accessor still
    /// carries the legacy name.
    #[test]
    fn an_alias_renames_the_shown_name_only() -> Result<(), Box<dyn core::error::Error>> {
        use sl_client_bevy::DisplayName;

        let agent: super::AgentKey = Uuid::from_u128(0x54).into();
        let mut state = AvatarState::default();
        let resolved = DisplayName {
            id: agent,
            username: "avatar.tester".to_owned(),
            display_name: "Shiny Name".to_owned(),
            legacy_first_name: "Avatar".to_owned(),
            legacy_last_name: "Tester".to_owned(),
            is_display_name_default: false,
            ..DisplayName::default()
        };
        assert!(state.merge_display_name_record(&resolved));

        state.set_name_aliases(HashMap::from([(
            agent,
            NameAlias::Pseudonym("'Neighbour'".to_owned()),
        )]));
        assert_eq!(state.label_text(agent), "'Neighbour'");
        assert_eq!(state.shown_name_of(agent), Some("'Neighbour'"));
        assert_eq!(
            state.name_of(agent),
            Some("Avatar Tester"),
            "a wire action still carries the grid's name"
        );
        let record = state.name_record(agent).ok_or("the record survives")?;
        assert_eq!(record.grid_name(), Some("Shiny Name"));
        assert_eq!(
            record.legacy_display_name(),
            Some("'Neighbour'"),
            "display names off still shows the user's own name for them"
        );
        assert!(
            record.has_custom_display_name(),
            "so the username line shows"
        );

        // Display-name removal is the other kind: the legacy name, and no
        // username line under it.
        state.set_name_aliases(HashMap::from([(agent, NameAlias::LegacyOnly)]));
        assert_eq!(state.label_text(agent), "Avatar Tester");
        let record = state.name_record(agent).ok_or("the record survives")?;
        assert!(!record.has_custom_display_name());

        // Cleared: the grid's answer is back.
        state.set_name_aliases(HashMap::new());
        assert_eq!(state.label_text(agent), "Shiny Name");
        Ok(())
    }

    /// An avatar first seen *after* the alias was given is aliased too — the
    /// record the ingest path creates picks the alias up as it is made.
    #[test]
    fn an_alias_survives_a_record_that_did_not_exist_yet() {
        let agent: super::AgentKey = Uuid::from_u128(0x55).into();
        let mut state = AvatarState::default();
        state.set_name_aliases(HashMap::from([(
            agent,
            NameAlias::Pseudonym("'Neighbour'".to_owned()),
        )]));
        state.seed_name_fields(
            agent,
            Some("Avatar".to_owned()),
            Some("Tester".to_owned()),
            None,
        );
        assert_eq!(state.label_text(agent), "'Neighbour'");
        assert_eq!(state.name_of(agent), Some("Avatar Tester"));
    }

    /// A single-name ("Resident") account seeds as just the first name,
    /// mirroring `legacy_name()`.
    #[test]
    fn resident_last_name_collapses_in_seed() {
        let agent: super::AgentKey = Uuid::from_u128(0x53).into();
        let mut state = AvatarState::default();
        state.seed_name_fields(
            agent,
            Some("bobsmith123".to_owned()),
            Some("Resident".to_owned()),
            None,
        );
        assert_eq!(state.name_of(agent), Some("bobsmith123"));
    }

    /// A body root maps the object position through the Second Life → Bevy axis
    /// swap and lowers it by the resolved root drop (R23) — the wire Z is the
    /// physics-capsule centre, not the pelvis; with an identity facing
    /// rotation, the root carries just the basis change.
    #[test]
    fn body_root_plants_the_capsule_centre_at_the_object_position() {
        // The rest-shape drop: 0.5·1.707 − 0.979 + 1.067 ≈ 0.94.
        let root_drop = 0.9415;
        let object = avatar_object_at(Vector {
            x: 10.0,
            y: 20.0,
            z: 30.0,
        });
        // No region offset (root region) → the raw region-local placement.
        let transform = body_root_transform(&object, root_drop, Vec3::ZERO);
        // Second Life (10, 20, 30) → Bevy (10, 30, -20), then lowered in Y by the
        // root drop.
        assert_eq!(
            transform.translation,
            Vec3::new(10.0, 30.0 - root_drop, -20.0)
        );
        // An identity object rotation leaves only the basis change at the root.
        assert!(
            transform
                .rotation
                .abs_diff_eq(sl_to_bevy_rotation(), 1.0e-6)
        );
    }

    /// The root drop places the soles at `reported_z − 0.5·body_size_z + hover`
    /// (R23): with the pelvis `pelvis_local_z` above the root and the soles
    /// `pelvis_to_foot` below the pelvis, the sole height under the drop is
    /// independent of `pelvis_to_foot` — the reference's cancellation — and a
    /// positive hover raises the plant.
    #[test]
    fn root_drop_matches_the_reference_sole_height() {
        let metrics = BodySizeMetrics {
            pelvis_to_foot: 0.979,
            body_size_z: 1.707,
            pelvis_local_z: 1.067,
        };
        let drop = root_drop_from_metrics(&metrics, 0.0, 0.0);
        // Sole (SL Z) for a report at z: `z − drop` is the root; the pelvis sits
        // `pelvis_local_z` above it and the sole `pelvis_to_foot` below that.
        let sole = -drop + metrics.pelvis_local_z - metrics.pelvis_to_foot;
        assert!((sole - (-0.5 * metrics.body_size_z)).abs() < 1.0e-6);
        // A worn shoe grows both `pelvis_to_foot` and `body_size_z` by its lift
        // (the reference folds the foot offset into both), which *raises* the
        // root by half the lift.
        let shod = BodySizeMetrics {
            pelvis_to_foot: 0.979 + 0.08,
            body_size_z: 1.707 + 0.08,
            pelvis_local_z: 1.067,
        };
        let shod_drop = root_drop_from_metrics(&shod, 0.0, 0.0);
        assert!((drop - shod_drop - 0.04).abs() < 1.0e-6);
        // Hover lifts the whole body directly.
        let hovered = root_drop_from_metrics(&metrics, 0.25, 0.0);
        assert!((drop - hovered - 0.25).abs() < 1.0e-6);
        // So does a worn rig's pelvis fixup, and the two add.
        let fixed_up = root_drop_from_metrics(&metrics, 0.0, 0.1);
        assert!((drop - fixed_up - 0.1).abs() < 1.0e-6);
        let both = root_drop_from_metrics(&metrics, 0.25, 0.1);
        assert!((drop - both - 0.35).abs() < 1.0e-6);
    }

    /// Each body region keys its visibility off its own baked slot — the head
    /// (and eyelashes) off the head bake, the eyes off the eyes bake, and so on.
    #[test]
    fn body_region_maps_to_its_baked_slot() {
        assert_eq!(BodyRegion::Head.baked_slot(), avatar_texture::HEAD_BAKED);
        assert_eq!(BodyRegion::Hair.baked_slot(), avatar_texture::HAIR_BAKED);
        assert_eq!(BodyRegion::Eyes.baked_slot(), avatar_texture::EYES_BAKED);
        assert_eq!(BodyRegion::Upper.baked_slot(), avatar_texture::UPPER_BAKED);
        assert_eq!(BodyRegion::Lower.baked_slot(), avatar_texture::LOWER_BAKED);
        assert_eq!(BodyRegion::Skirt.baked_slot(), avatar_texture::SKIRT_BAKED);
    }

    /// The client-side bake (P15.3) keys its composited regions by
    /// [`BakeRegion::slot`], and looks them up per body part by
    /// [`BodyRegion::baked_slot`]; the two slot mappings must agree for every
    /// region, or a composited bake would never be found for its body part.
    #[test]
    fn body_region_baked_slots_round_trip_through_bake_region() {
        for region in [
            BodyRegion::Head,
            BodyRegion::Hair,
            BodyRegion::Eyes,
            BodyRegion::Upper,
            BodyRegion::Lower,
            BodyRegion::Skirt,
        ] {
            let slot = region.baked_slot();
            // Every body region's baked slot names a bake region, and that bake
            // region reports the same slot the local composite is keyed by.
            assert_eq!(
                BakeRegion::from_slot(slot).map(BakeRegion::slot),
                Some(slot)
            );
        }
    }

    /// Only the head, upper-body and lower-body regions carry masked clothing
    /// morphs (P14.5); their bakes are the ones whose decode re-shapes the body,
    /// and they map to the `<morph_masks>` `body_region` names.
    #[test]
    fn masked_body_regions_map_to_morph_mask_names() {
        assert_eq!(BodyRegion::Head.morph_mask_region(), Some("head"));
        assert_eq!(BodyRegion::Upper.morph_mask_region(), Some("upper_body"));
        assert_eq!(BodyRegion::Lower.morph_mask_region(), Some("lower_body"));
        assert_eq!(BodyRegion::Hair.morph_mask_region(), None);
        assert_eq!(BodyRegion::Eyes.morph_mask_region(), None);
        assert_eq!(BodyRegion::Skirt.morph_mask_region(), None);

        // The masked slots are exactly the head / upper / lower bakes.
        assert!(super::is_masked_body_slot(avatar_texture::HEAD_BAKED));
        assert!(super::is_masked_body_slot(avatar_texture::UPPER_BAKED));
        assert!(super::is_masked_body_slot(avatar_texture::LOWER_BAKED));
        assert!(!super::is_masked_body_slot(avatar_texture::HAIR_BAKED));
        assert!(!super::is_masked_body_slot(avatar_texture::EYES_BAKED));
        assert!(!super::is_masked_body_slot(avatar_texture::SKIRT_BAKED));
    }

    /// `visible_body_bakes` picks out the visible baked texture in each base-body
    /// region slot (keyed by slot) and skips a slot left empty or set to the
    /// invisible / default sentinel.
    #[test]
    fn visible_body_bakes_reads_the_region_slots() {
        let head = TextureKey::from(Uuid::from_u128(0xabc));
        let upper = TextureKey::from(Uuid::from_u128(0xdef));
        // Build a full-length face table so every baked slot index exists, with a
        // real bake in head/upper, the invisible sentinel in lower, and the null
        // id everywhere else (built by index to avoid slice indexing).
        let faces = (0..avatar_texture::COUNT)
            .map(|slot| {
                let id = if slot == avatar_texture::HEAD_BAKED {
                    head
                } else if slot == avatar_texture::UPPER_BAKED {
                    upper
                } else if slot == avatar_texture::LOWER_BAKED {
                    TextureKey::from(avatar_texture::IMG_INVISIBLE)
                } else {
                    TextureKey::from(Uuid::nil())
                };
                TextureFace::new(id)
            })
            .collect();
        let bakes = visible_body_bakes(&bake_slot_ids(&TextureEntry { faces }, None, None));
        assert_eq!(bakes.get(&avatar_texture::HEAD_BAKED), Some(&head));
        assert_eq!(bakes.get(&avatar_texture::UPPER_BAKED), Some(&upper));
        // The invisible-sentinel lower slot and the empty eyes/hair/skirt slots
        // are not visible bakes.
        assert!(!bakes.contains_key(&avatar_texture::LOWER_BAKED));
        assert!(!bakes.contains_key(&avatar_texture::EYES_BAKED));
        assert_eq!(bakes.len(), 2, "only the two real bakes are picked up");
    }

    /// A region whose baked slot is the `IMG_INVISIBLE` sentinel (a worn system
    /// alpha layer) is reported as invisible so the system body is hidden (R22);
    /// a real bake, the null id, and a non-body (universal) slot are not.
    #[test]
    fn invisible_body_slots_flags_only_the_invisible_regions() {
        let faces = (0..avatar_texture::COUNT)
            .map(|slot| {
                let id = if slot == avatar_texture::LOWER_BAKED {
                    TextureKey::from(avatar_texture::IMG_INVISIBLE)
                } else if slot == avatar_texture::HEAD_BAKED {
                    TextureKey::from(Uuid::from_u128(0xabc))
                } else if slot == avatar_texture::LEFT_ARM_BAKED {
                    // A universal slot baked invisible must NOT flag a base region.
                    TextureKey::from(avatar_texture::IMG_INVISIBLE)
                } else {
                    TextureKey::from(Uuid::nil())
                };
                TextureFace::new(id)
            })
            .collect();
        let invisible = invisible_body_slots(&bake_slot_ids(&TextureEntry { faces }, None, None));
        assert!(invisible.contains(&avatar_texture::LOWER_BAKED));
        assert!(!invisible.contains(&avatar_texture::HEAD_BAKED));
        assert!(!invisible.contains(&avatar_texture::LEFT_ARM_BAKED));
        assert_eq!(invisible.len(), 1);
    }

    /// A texture entry with `set` ids in their baked slots and the null id in
    /// every other slot, full length so every baked slot index exists.
    fn baked_entry(set: &[(usize, TextureKey)]) -> TextureEntry {
        let faces = (0..avatar_texture::COUNT)
            .map(|slot| {
                let id = set
                    .iter()
                    .find_map(|&(index, id)| (index == slot).then_some(id))
                    .unwrap_or_else(|| TextureKey::from(Uuid::nil()));
                TextureFace::new(id)
            })
            .collect();
        TextureEntry { faces }
    }

    /// A body-region slot a new appearance leaves undefined — the "not baked yet"
    /// placeholder, the plywood, the null id, or no face at all — keeps the last
    /// defined bake, as the reference's `applyParsedAppearanceMessage` does; a
    /// newly defined bake still replaces the old one.
    #[test]
    fn an_undefined_region_slot_keeps_its_last_bake() {
        let hair = TextureKey::from(Uuid::from_u128(0x4a1));
        let head = TextureKey::from(Uuid::from_u128(0x4ead));
        let new_head = TextureKey::from(Uuid::from_u128(0x4eae));
        let previous: HashMap<usize, TextureKey> = [
            (avatar_texture::HAIR_BAKED, hair),
            (avatar_texture::HEAD_BAKED, head),
        ]
        .into_iter()
        .collect();
        for placeholder in [
            avatar_texture::IMG_DEFAULT_AVATAR,
            sl_client_bevy::DEFAULT_PRIM_TEXTURE,
            Uuid::nil(),
        ] {
            let entry = baked_entry(&[
                (avatar_texture::HAIR_BAKED, TextureKey::from(placeholder)),
                (avatar_texture::HEAD_BAKED, new_head),
            ]);
            let ids = bake_slot_ids(&entry, Some(&previous), None);
            assert_eq!(
                ids.get(&avatar_texture::HAIR_BAKED),
                Some(&hair),
                "a hair slot at {placeholder} must keep the last hair bake"
            );
            assert_eq!(ids.get(&avatar_texture::HEAD_BAKED), Some(&new_head));
        }
        // An entry with no faces at all says nothing about any region either.
        let ids = bake_slot_ids(&TextureEntry { faces: Vec::new() }, Some(&previous), None);
        assert_eq!(visible_body_bakes(&ids), previous);
    }

    /// A region last baked `IMG_INVISIBLE` stays invisible when a new appearance
    /// leaves it undefined — invisible is a defined bake, not an absent one.
    #[test]
    fn an_undefined_region_slot_stays_invisible() {
        let previous_invisible: HashSet<usize> = [avatar_texture::HAIR_BAKED].into_iter().collect();
        let entry = baked_entry(&[(
            avatar_texture::HAIR_BAKED,
            TextureKey::from(avatar_texture::IMG_DEFAULT_AVATAR),
        )]);
        let ids = bake_slot_ids(&entry, None, Some(&previous_invisible));
        assert_eq!(invisible_body_slots(&ids), previous_invisible);
        assert!(visible_body_bakes(&ids).is_empty());
    }

    /// The skirt and the universal slots are exempt, as in the reference: a
    /// skirt taken off and a mesh body's universal bakes legitimately go away.
    #[test]
    fn the_skirt_and_universal_slots_do_not_keep_a_bake() {
        let previous: HashMap<usize, TextureKey> = [
            (
                avatar_texture::SKIRT_BAKED,
                TextureKey::from(Uuid::from_u128(0x5c1)),
            ),
            (
                avatar_texture::LEFT_ARM_BAKED,
                TextureKey::from(Uuid::from_u128(0x1a)),
            ),
            (
                avatar_texture::AUX3_BAKED,
                TextureKey::from(Uuid::from_u128(0xa3)),
            ),
        ]
        .into_iter()
        .collect();
        let entry = baked_entry(&[
            (
                avatar_texture::SKIRT_BAKED,
                TextureKey::from(avatar_texture::IMG_DEFAULT_AVATAR),
            ),
            (
                avatar_texture::LEFT_ARM_BAKED,
                TextureKey::from(avatar_texture::IMG_DEFAULT_AVATAR),
            ),
        ]);
        let ids = bake_slot_ids(&entry, Some(&previous), None);
        assert!(visible_body_bakes(&ids).is_empty());
    }

    /// The avatar state `ingest_avatar_bakes` reads and writes, with no grid
    /// capabilities (so a bake request parks instead of fetching).
    fn bake_ingest_world() -> World {
        let mut world = World::new();
        world.init_resource::<Messages<SlEvent>>();
        world.init_resource::<AvatarState>();
        world.init_resource::<TextureManager>();
        world.insert_resource(SlIdentity::default());
        world
    }

    /// An appearance for `agent` with `params` visual params and hair bake `hair`.
    fn hair_appearance(agent: AgentKey, params: usize, hair: TextureKey) -> SlEvent {
        SlEvent(SlSessionEvent::AvatarAppearance(Box::new(
            AvatarAppearance {
                avatar_id: agent,
                is_trial: false,
                texture_entry: baked_entry(&[(avatar_texture::HAIR_BAKED, hair)]),
                visual_params: vec![128; params],
                appearance_version: Some(1),
                cof_version: Some(7),
                appearance_flags: Some(0),
                hover_height: None,
                attachments: Vec::new(),
            },
        )))
    }

    /// An appearance with no visual params is discarded whole, as the reference
    /// discards it: the bakes the avatar already had stay, where applying it left
    /// the hair region on the untextured default body for the session
    /// (viewer-hair-dome-stays-grey).
    #[test]
    fn an_appearance_without_visual_params_keeps_the_bakes()
    -> Result<(), Box<dyn core::error::Error>> {
        let agent = AgentKey::from(Uuid::from_u128(0xa9e));
        let hair = TextureKey::from(Uuid::from_u128(0x4a1));
        let mut world = bake_ingest_world();
        let _written = world.write_message(hair_appearance(agent, 218, hair));
        world
            .run_system_once(ingest_avatar_bakes)
            .map_err(|error| format!("the bake ingest must run: {error}"))?;
        // A different, defined hair bake: only discarding the message keeps the
        // first one (the slot carry-over alone would take this one).
        let other_hair = TextureKey::from(Uuid::from_u128(0x4a2));
        let _written = world.write_message(hair_appearance(agent, 0, other_hair));
        world
            .run_system_once(ingest_avatar_bakes)
            .map_err(|error| format!("the bake ingest must run: {error}"))?;
        let state = world.resource::<AvatarState>();
        assert_eq!(
            state
                .baked_textures
                .get(&agent)
                .and_then(|bakes| bakes.get(&avatar_texture::HAIR_BAKED)),
            Some(&hair)
        );
        Ok(())
    }

    /// An appearance that does carry visual params but has not baked the hair
    /// yet keeps the hair bake it had, through the same system.
    #[test]
    fn an_unbaked_hair_slot_keeps_the_hair_bake() -> Result<(), Box<dyn core::error::Error>> {
        let agent = AgentKey::from(Uuid::from_u128(0xa9e));
        let hair = TextureKey::from(Uuid::from_u128(0x4a1));
        let mut world = bake_ingest_world();
        let _written = world.write_message(hair_appearance(agent, 218, hair));
        world
            .run_system_once(ingest_avatar_bakes)
            .map_err(|error| format!("the bake ingest must run: {error}"))?;
        let placeholder = TextureKey::from(avatar_texture::IMG_DEFAULT_AVATAR);
        let _written = world.write_message(hair_appearance(agent, 218, placeholder));
        world
            .run_system_once(ingest_avatar_bakes)
            .map_err(|error| format!("the bake ingest must run: {error}"))?;
        let state = world.resource::<AvatarState>();
        assert_eq!(
            state
                .baked_textures
                .get(&agent)
                .and_then(|bakes| bakes.get(&avatar_texture::HAIR_BAKED)),
            Some(&hair)
        );
        Ok(())
    }

    /// The clothing-morph mask (P14.5) samples a server bake's **auxiliary**
    /// plane when the decode kept one — the fifth `M` channel of an `RGBHM`
    /// bake, at stride 1 — and falls back to the RGBA alpha at stride 4 only
    /// when there is none. Sampling the alpha of a 5-component bake would read
    /// composited transparency where the reference reads clothing coverage.
    #[test]
    fn morph_mask_prefers_the_auxiliary_plane() {
        /// A 2x1 bake with `components` source channels and an optional aux plane.
        fn bake(components: u16, aux: Option<&[u8]>) -> sl_client_bevy::DecodedTexture {
            sl_client_bevy::DecodedTexture::new(
                2,
                1,
                components,
                sl_client_bevy::DiscardLevel::FULL,
                // Two opaque pixels: alpha 255, which masks nothing.
                bytes::Bytes::from_static(&[10, 20, 30, 255, 40, 50, 60, 255]),
                aux.map(bytes::Bytes::copy_from_slice),
            )
        }
        // A four-component bake has no aux plane: the alpha channel is the mask,
        // read at the RGBA stride, and an opaque bake masks nothing.
        let rgba = bake(4, None);
        let texture = morph_mask_texture(&rgba);
        assert_eq!(texture.components, RGBA_CHANNELS);
        assert!((texture.alpha_at([0.0, 0.0]) - 1.0).abs() < 1.0e-6);
        assert!((texture.alpha_at([1.0, 0.0]) - 1.0).abs() < 1.0e-6);
        // A five-component server bake carries the coverage mask in its aux
        // plane: stride 1, and the carved texel reads as carved even though the
        // RGBA alpha beside it is fully opaque.
        let server = bake(5, Some(&[0, 255]));
        let texture = morph_mask_texture(&server);
        assert_eq!(texture.components, MASK_CHANNELS);
        assert_eq!(texture.width, 2);
        assert!(texture.alpha_at([0.0, 0.0]).abs() < 1.0e-6);
        assert!((texture.alpha_at([1.0, 0.0]) - 1.0).abs() < 1.0e-6);
    }

    /// A baked texture's composited alpha (P14.3) is classified from its source
    /// component count and RGBA8 pixels: no alpha channel is opaque, an all-carved
    /// alpha is wholly transparent, an all-kept alpha is opaque, and any mix is
    /// masked.
    #[test]
    fn classify_bake_alpha_reads_the_alpha_channel() {
        /// A one-row bake stand-in whose alpha range is computed from `pixels`
        /// exactly as the decode task does ([`DecodedTexture::new`]).
        fn bake(components: u16, pixels: &[u8]) -> sl_client_bevy::DecodedTexture {
            sl_client_bevy::DecodedTexture::new(
                u32::try_from(pixels.len() / 4).unwrap_or(0),
                1,
                components,
                sl_client_bevy::DiscardLevel::FULL,
                bytes::Bytes::copy_from_slice(pixels),
                None,
            )
        }
        // No alpha channel (RGB source): opaque regardless of the filled byte.
        assert_eq!(
            classify_bake_alpha(&bake(3, &[10, 20, 30, 0])),
            BakeAlpha::Opaque
        );
        // Every alpha at/above the cutoff → opaque.
        assert_eq!(
            classify_bake_alpha(&bake(4, &[0, 0, 0, 255, 1, 1, 1, 200])),
            BakeAlpha::Opaque
        );
        // Every alpha below the cutoff → wholly transparent (hide the region).
        assert_eq!(
            classify_bake_alpha(&bake(4, &[9, 9, 9, 0, 9, 9, 9, 10])),
            BakeAlpha::Transparent
        );
        // A mix of kept and carved pixels → masked.
        assert_eq!(
            classify_bake_alpha(&bake(4, &[9, 9, 9, 255, 9, 9, 9, 0])),
            BakeAlpha::Masked
        );
        // The cutoff is the reference `sMinimumAlpha` (0.2 → 51): a pixel at alpha
        // 60 is *kept* (opaque), where the old 0.5 cutoff (128) would have carved it
        // — which is what stopped bare mesh-body skin rendering see-through (R22d).
        assert_eq!(
            classify_bake_alpha(&bake(4, &[0, 0, 0, 60, 1, 1, 1, 255])),
            BakeAlpha::Opaque
        );
        // A pixel just below the cutoff (40 < 51) still carves, so it masks.
        assert_eq!(
            classify_bake_alpha(&bake(4, &[0, 0, 0, 40, 1, 1, 1, 255])),
            BakeAlpha::Masked
        );
        // No pixels at all → opaque (nothing is carved away).
        assert_eq!(classify_bake_alpha(&bake(4, &[])), BakeAlpha::Opaque);
    }

    /// Each classification maps to the right render behaviour: opaque skin stays
    /// opaque, a carved bake masks, and only a wholly transparent bake hides its
    /// region.
    #[test]
    fn bake_alpha_drives_render_mode_and_hiding() {
        assert_eq!(BakeAlpha::Opaque.alpha_mode(), AlphaMode::Opaque);
        assert!(matches!(BakeAlpha::Masked.alpha_mode(), AlphaMode::Mask(_)));
        assert!(matches!(
            BakeAlpha::Transparent.alpha_mode(),
            AlphaMode::Mask(_)
        ));
        assert!(!BakeAlpha::Opaque.hides_region());
        assert!(!BakeAlpha::Masked.hides_region());
        assert!(BakeAlpha::Transparent.hides_region());
    }

    /// A BoM mesh-body face masks only when a worn alpha layer carved the bake:
    /// bare skin (opaque bake, opaque tint) stays opaque so it is never
    /// see-through (the R22d failure), a carved bake masks so the hidden region
    /// (feet under boots) vanishes, and a translucent tint always blends.
    #[test]
    fn bom_face_alpha_mode_masks_only_carved_bakes() {
        // Bare skin: opaque tint, no carved alpha in the bake -> stays opaque.
        assert_eq!(bom_face_alpha_mode(255, false), AlphaMode::Opaque);
        // A worn alpha layer carved the bake -> mask the carved (feet) region.
        assert_eq!(
            bom_face_alpha_mode(255, true),
            AlphaMode::Mask(BAKE_ALPHA_MASK_THRESHOLD)
        );
        // A translucent TE tint blends regardless of the bake's alpha.
        assert_eq!(bom_face_alpha_mode(128, false), AlphaMode::Blend);
        assert_eq!(bom_face_alpha_mode(128, true), AlphaMode::Blend);
    }

    /// Bake re-fetch is gated on the COF version (P14.4): a first appearance and
    /// any appearance without a COF version always ingest, a newer or equal COF
    /// version re-fetches, and only a strictly-older (out-of-order / duplicate)
    /// appearance is skipped.
    #[test]
    fn should_refetch_bakes_gates_on_cof_version() {
        // No COF version seen yet, or none on the appearance: always ingest.
        assert!(should_refetch_bakes(None, Some(15)));
        assert!(should_refetch_bakes(None, None));
        assert!(should_refetch_bakes(Some(15), None));
        // Newer and equal COF versions re-fetch (equal covers a same-outfit
        // rebake republishing new baked ids).
        assert!(should_refetch_bakes(Some(15), Some(16)));
        assert!(should_refetch_bakes(Some(15), Some(15)));
        // A strictly-older appearance is a stale resend and is skipped.
        assert!(!should_refetch_bakes(Some(15), Some(14)));
    }

    /// An attachment's `IMG_USE_BAKED_*` hide is attributed to the avatar it hangs
    /// off, by chasing the parent chain up (through nested linkset prims) to the
    /// avatar root; an object whose chain does not reach an avatar is ignored.
    #[test]
    fn hidden_slots_chase_the_attachment_chain_to_the_avatar() {
        let mut state = AvatarState::default();
        let agent = AgentKey::from(Uuid::from_u128(0xa5));
        let circuit = CircuitId::new(1);
        let avatar = ScopedObjectId::new(circuit, RegionLocalObjectId(100));
        let attachment = ScopedObjectId::new(circuit, RegionLocalObjectId(200));
        let child_prim = ScopedObjectId::new(circuit, RegionLocalObjectId(300));
        let orphan = ScopedObjectId::new(circuit, RegionLocalObjectId(400));

        state.by_scoped.insert(avatar, agent);
        // child prim -> attachment root -> avatar root.
        state.object_parents.insert(attachment, avatar);
        state.object_parents.insert(child_prim, attachment);
        // A deep child prim of the worn mesh replaces the upper region.
        state
            .baked_hides
            .insert(child_prim, vec![avatar_texture::UPPER_BAKED]);
        // An object whose chain does not reach any avatar is not attributed.
        state
            .baked_hides
            .insert(orphan, vec![avatar_texture::HEAD_BAKED]);

        let hidden = state.hidden_slots_per_agent();
        assert_eq!(hidden.len(), 1, "only the one avatar gets a hide set");
        let slots = hidden.get(&agent).cloned().unwrap_or_default();
        assert!(slots.contains(&avatar_texture::UPPER_BAKED));
        assert!(
            !slots.contains(&avatar_texture::HEAD_BAKED),
            "the orphan's hide must not leak onto the avatar"
        );
    }
}
