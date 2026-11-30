//! The **synthetic-crowd debug spawner** (`SL_VIEWER_CROWD=N`, GPU-avatar
//! Phase 5, step 1): spawns `N` GPU-instanced copies of the local avatar laid
//! out on a grid, so the payoff of Phases 1–4 (extract → stage → compute → draw
//! at crowd scale) can finally be measured — every live test so far was 1–3
//! avatars.
//!
//! **Manual trigger** (`sl_client_bevy_viewer::crowd_debug_button`). The crowd copies the
//! local avatar's *currently visible* submeshes verbatim, so it must be captured
//! only once the avatar is **fully** rezzed. A timing heuristic can't tell:
//! asynchronous BOM bakes (client-side on OpenSim, server-side on the SL grids)
//! flip body/head/clothing parts visible over many seconds with no reliable
//! "done" signal, and an auto-capture repeatedly fired mid-load and froze a
//! half-dressed crowd. So capture is **user-driven**: while a crowd is armed a
//! "Spawn crowd" button sits on the bottom toolbar showing the live visible-part
//! count; the user watches it plateau, confirms the avatar looks complete, and
//! clicks to capture + spawn. Nothing is captured until that click.
//!
//! **Same-body instancing.** Each copy reuses the local avatar's **exact**
//! skinned submesh `Mesh3d` + `MeshMaterial3d` handles (captured once into
//! `GpuCrowd::submeshes`), so Bevy batches all copies of one submesh into a
//! single instanced draw rather than `N` draws — the whole point of the
//! instancing work. The copies are full GPU-avatar instances: dummy-joint
//! `SkinnedMesh` palettes, their own `PoseSlotKey::Crowd` slot, and their
//! pose fed through the same passes A–D as a real avatar (see
//! `crate::gpu_avatars::stage::stage_gpu_avatars`).
//!
//! **Live materials.** A bake does not repaint a body part's material, it gives
//! the part another one (`crate::avatars::assign_avatar_bake_materials`,
//! `crate::avatars::apply_own_local_bake`), so the handles captured at the click
//! go stale when a bake lands, or lands again, after it: the copies stayed on
//! the un-textured skin while the local avatar was textured.
//! `follow_template_materials` moves every copy onto the handle its source
//! submesh now wears. All copies of a submesh move together, so they still
//! share one handle and one draw. A source that despawns (an attachment taken
//! off or rebuilt) leaves its copies on the last handle it wore.
//!
//! **Desynced motion.** Body and appearance are necessarily shared (they are
//! copies of the local avatar), so the crowd's variety lives in animation
//! phase: every copy plays the local avatar's clips but starts at a distinct
//! per-index **phase offset** and advances at a slightly different **playback
//! rate** (both from a deterministic golden-ratio sequence — no RNG), so the
//! copies never sit in lockstep and Phase 5's phase-bucket temporal LOD has a
//! spread of phases to bucket.
//!
//! **Zero cost when unset.** With `SL_VIEWER_CROWD` unset or `0` the target is
//! zero, [`GpuCrowd`] stays empty, no `PoseSlotKey::Crowd` slot is ever
//! allocated, and every crowd system early-returns — a normal run is untouched.

use std::sync::Arc;

use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use sl_client_bevy::{AgentKey, SlIdentity};

use super::stage::{GpuAvatarPoseFeed, GpuSkinBinding};
use crate::avatars::AvatarBody;
use sl_viewer_kit::face_material::FaceMaterial;
use sl_viewer_world_api::AvatarState;
use sl_viewer_world_api::PoseSlotKey;

/// The env var selecting the synthetic-crowd copy count (`SL_VIEWER_CROWD=N`).
const ENV_CROWD: &str = "SL_VIEWER_CROWD";

/// Grid cell size, metres — compact enough that `ceil(sqrt(N))²` copies fit in
/// a ~15–20 m block a normal camera pull-back frames at once.
const CELL_METRES: f32 = 1.75;

/// How many copies to spawn per frame while ramping up to the target, so a
/// large `N` does not stall one frame with thousands of spawn commands.
const SPAWN_BATCH: u32 = 16;

/// The clip-phase spread, seconds: per-copy phase offsets fan out across this
/// window so the crowd starts visibly desynced (roughly one long clip length).
const PHASE_SPREAD_SECS: f32 = 4.0;

/// The peak per-copy playback-rate jitter (fraction): a copy's clip advances at
/// `1 ± PLAYBACK_RATE_JITTER`, so copies drift apart over time rather than
/// holding a fixed phase separation. A few percent keeps them recognisably the
/// same motion.
const PLAYBACK_RATE_JITTER: f32 = 0.06;

/// A deterministic low-discrepancy fraction in `[0, 1)` for `index` — the
/// golden-ratio additive (Weyl) sequence, which spreads successive copies'
/// phases evenly without RNG (reproducible per index). Wraps every 65536
/// copies, far past any real crowd.
fn crowd_fraction(index: u32) -> f32 {
    /// The golden-ratio conjugate, the sequence's additive step.
    const GOLDEN: f32 = 0.618_034;
    let wrapped = u16::try_from(index % 0x1_0000).unwrap_or(0);
    (f32::from(wrapped) * GOLDEN).fract()
}

/// One skinned submesh captured from the local avatar, cloned into every crowd
/// copy. The `Mesh3d` + material handles are **shared** (not rebuilt), so all
/// copies of one submesh batch into a single instanced draw.
#[derive(Debug)]
struct CrowdSubmesh {
    /// The local avatar's submesh this was captured from, whose material the
    /// copies keep following ([`follow_template_materials`]).
    source: Entity,
    /// The shared render mesh handle (identical across every copy → batched).
    mesh: Mesh3d,
    /// The shared face-material handle (identical across every copy → batched).
    material: MeshMaterial3d<FaceMaterial>,
    /// The submesh's inverse-bindpose asset (shared; every copy's `SkinnedMesh`
    /// points at it).
    inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
    /// The palette length (`SkinnedMesh.joints` count).
    joint_count: usize,
    /// The per-palette-slot canonical joint indices pass D resolves from, taken
    /// verbatim from the source submesh's [`GpuSkinBinding`].
    canonical: Arc<[u32]>,
}

/// Marks one submesh entity of a crowd copy with the index of the template
/// submesh (`GpuCrowd::submeshes`) it draws, so a material change on the
/// template reaches it ([`follow_template_materials`]).
#[derive(Debug, Component)]
pub(crate) struct CrowdCopySubmesh(usize);

/// One spawned crowd copy: the deterministic per-copy motion desync the stage
/// applies to its playback (its submesh entities hang off a root owned by the
/// ECS; the crowd never despawns, so no handle is kept).
#[derive(Debug)]
pub(crate) struct CrowdCopy {
    /// The clip-phase offset (seconds) added to this copy's sampling clock.
    phase_offset: f32,
    /// The playback-rate multiplier (~1.0) this copy's sampling clock advances
    /// at, so it drifts away from its neighbours over time.
    rate: f32,
}

impl CrowdCopy {
    /// The copy's per-frame clip-phase desync `(offset seconds, rate)` the
    /// [`stage`](crate::gpu_avatars::stage) applies when building its sample
    /// jobs.
    pub(crate) const fn desync(&self) -> (f32, f32) {
        (self.phase_offset, self.rate)
    }
}

/// The synthetic-crowd debug state (`SL_VIEWER_CROWD`): the target copy count,
/// the resolved local-avatar template, the captured body submeshes, and the
/// spawned copies. Empty (target 0) unless the env selects a crowd, so every
/// consumer is a no-op on a normal run.
#[derive(Debug, Resource)]
pub struct GpuCrowd {
    /// The requested copy count (`0` = disabled).
    target: u32,
    /// The local avatar the crowd copies (its shape, clips and body submesh
    /// handles), once its rigged body has resolved.
    template: Option<AgentKey>,
    /// The captured body submeshes cloned into each copy (shared handles).
    submeshes: Vec<CrowdSubmesh>,
    /// The spawned copies, in crowd-index order (index = position).
    copies: Vec<CrowdCopy>,
    /// Set by the [Spawn crowd button](sl_client_bevy_viewer::crowd_debug_button) when the user
    /// confirms the local avatar is fully rezzed: the template is captured on the
    /// next frame the avatar has visible submeshes. Nothing spawns until this is
    /// set — no timing heuristic (bakes give no reliable "done" signal).
    spawn_requested: bool,
    /// The local avatar's current visible skinned-submesh count, refreshed each
    /// frame while a crowd is armed — the number the button shows so the user can
    /// watch it plateau before clicking.
    visible_parts: usize,
}

impl Default for GpuCrowd {
    fn default() -> Self {
        let target = std::env::var(ENV_CROWD)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(0);
        Self {
            target,
            template: None,
            submeshes: Vec::new(),
            copies: Vec::new(),
            spawn_requested: false,
            visible_parts: 0,
        }
    }
}

impl GpuCrowd {
    /// Whether a crowd was requested (`SL_VIEWER_CROWD` ≥ 1).
    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.target > 0
    }

    /// The requested crowd size (`SL_VIEWER_CROWD`), for the button label.
    #[must_use]
    pub const fn target(&self) -> u32 {
        self.target
    }

    /// Whether the crowd is **armed but not yet captured** — a crowd was
    /// requested and no template has been taken, so the Spawn crowd button is
    /// live and the user's click still matters.
    #[must_use]
    pub const fn awaiting_trigger(&self) -> bool {
        self.enabled() && self.template.is_none()
    }

    /// The local avatar's current visible skinned-submesh count (what the button
    /// shows so the user can watch it plateau before spawning).
    #[must_use]
    pub const fn visible_parts(&self) -> usize {
        self.visible_parts
    }

    /// Arm the capture: the user has confirmed the avatar is fully rezzed. The
    /// template is taken on the next frame it has visible submeshes.
    pub const fn request_spawn(&mut self) {
        self.spawn_requested = true;
    }

    /// The local avatar whose shape / clips the crowd copies, once resolved.
    pub(crate) const fn template(&self) -> Option<AgentKey> {
        self.template
    }

    /// The number of spawned copies (the count of live `PoseSlotKey::Crowd`
    /// slots).
    pub(crate) fn copy_count(&self) -> u32 {
        u32::try_from(self.copies.len()).unwrap_or(u32::MAX)
    }

    /// The crowd indices of every spawned copy (`0 .. copy_count`).
    pub(crate) fn slots(&self) -> std::ops::Range<u32> {
        0..self.copy_count()
    }

    /// The copy at crowd `index`, for the stage's per-copy phase desync.
    pub(crate) fn copy(&self, index: u32) -> Option<&CrowdCopy> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.copies.get(index))
    }
}

/// The grid offset (Bevy world metres, on the ground plane) of crowd copy
/// `index` within a `cols × cols` square block centred on the origin — a
/// left-multiplied world translation lays the copies out around the local
/// avatar. Copies spread in X/Z (Bevy up is Y), so the block is flat on the
/// ground.
fn grid_offset(index: u32, cols: u32) -> Vec3 {
    let cols = cols.max(1);
    let col = index.checked_rem(cols).unwrap_or(0);
    let row = index.checked_div(cols).unwrap_or(0);
    let half = f32::from(u16::try_from(cols.saturating_sub(1)).unwrap_or(0)) * 0.5;
    let x = (f32::from(u16::try_from(col).unwrap_or(0)) - half) * CELL_METRES;
    let z = (f32::from(u16::try_from(row).unwrap_or(0)) - half) * CELL_METRES;
    Vec3::new(x, 0.0, z)
}

/// The query the crowd systems scan: every skinned avatar/worn submesh, with
/// its entity, shared render handles, GPU skin binding and inherited
/// visibility.
type CrowdSourceQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Mesh3d,
        &'static MeshMaterial3d<FaceMaterial>,
        &'static SkinnedMesh,
        &'static GpuSkinBinding,
        &'static InheritedVisibility,
    ),
>;

/// Gather the local avatar's currently **visible** skinned submeshes. A modern
/// mesh-body avatar hides its system-body base parts where a worn mesh covers the
/// region (`apply_avatar_part_visibility` sets them `Visibility::Hidden`), and
/// its BOM mesh body/head stay hidden until their bake resolves asynchronously —
/// the crowd copies are not `AvatarBodyPart` entities, so neither hide reaches
/// them, so the visible set is filtered here. This reads `InheritedVisibility`
/// (the propagated Hidden/Inherited chain), which is independent of frustum
/// culling — so the captured template set does not depend on where the local
/// avatar's parts happen to sit in the camera frustum (Phase 5 gave those parts a
/// real posed `Aabb`; `ViewVisibility`, not `InheritedVisibility`, carries that
/// cull). The count is what the Spawn crowd button shows; the user watches it
/// plateau before capturing.
fn visible_submeshes(local: AgentKey, sources: &CrowdSourceQuery<'_, '_>) -> Vec<CrowdSubmesh> {
    let slot = PoseSlotKey::Avatar(local);
    let mut submeshes: Vec<CrowdSubmesh> = Vec::new();
    for (source, mesh, material, skin, binding, visibility) in sources {
        if binding.slot != slot || !visibility.get() {
            continue;
        }
        submeshes.push(CrowdSubmesh {
            source,
            mesh: mesh.clone(),
            material: material.clone(),
            inverse_bindposes: skin.inverse_bindposes.clone(),
            joint_count: skin.joints.len(),
            canonical: Arc::clone(&binding.canonical),
        });
    }
    submeshes
}

/// Refresh [`GpuCrowd::visible_parts`] (the count the button shows) and, **only
/// once the user has clicked Spawn crowd** ([`GpuCrowd::request_spawn`]), capture
/// the local avatar's currently-visible skinned submeshes (shared handles) into
/// `GpuCrowd::submeshes` as the crowd template. There is no timing heuristic:
/// asynchronous bakes give no reliable "fully rezzed" signal (an auto-capture
/// repeatedly froze a half-loaded crowd), so the user is the oracle — they watch
/// the live part count plateau and click. Returns whether the template is ready.
fn resolve_template(
    crowd: &mut GpuCrowd,
    identity: &SlIdentity,
    state: &AvatarState,
    sources: &CrowdSourceQuery<'_, '_>,
) -> bool {
    if crowd.template.is_some() {
        return true;
    }
    let Some(local) = identity.agent_id else {
        return false;
    };
    // Wait until the local avatar is rigged and its appearance has resolved
    // (a shape is present) before counting / capturing its visible set.
    if !state.is_rigged(local) || state.deformations(local).is_none() {
        return false;
    }
    let submeshes = visible_submeshes(local, sources);
    // Keep the button's live part count current every frame while armed, so the
    // user can watch it climb and plateau as bakes / attachments flip on.
    crowd.visible_parts = submeshes.len();
    // Capture only on the user's explicit click, and only once something is
    // actually drawn (an early click before any submesh is visible is held —
    // `spawn_requested` stays set and captures on the first frame it has parts).
    if !crowd.spawn_requested || submeshes.is_empty() {
        return false;
    }
    info!(
        "SL_VIEWER_CROWD={}: captured {} visible local-avatar submesh(es) as the crowd \
         template on user request (hidden system-body parts excluded, BOM body/head \
         included once baked)",
        crowd.target,
        submeshes.len(),
    );
    crowd.submeshes = submeshes;
    crowd.template = Some(local);
    true
}

/// Spawn synthetic-crowd copies up to `SL_VIEWER_CROWD`, `SPAWN_BATCH` per
/// frame, each a full GPU-avatar instance reusing the local avatar's shared
/// submesh handles under its own `PoseSlotKey::Crowd` slot. A no-op when the
/// env is unset or the template has not resolved.
pub(crate) fn spawn_crowd(
    mut crowd: ResMut<GpuCrowd>,
    identity: Res<SlIdentity>,
    state: Res<AvatarState>,
    body: Option<Res<AvatarBody>>,
    sources: CrowdSourceQuery<'_, '_>,
    mut commands: Commands,
) {
    if !crowd.enabled() || crowd.copy_count() >= crowd.target {
        return;
    }
    let Some(body) = body else {
        return;
    };
    if !resolve_template(&mut crowd, &identity, &state, &sources) {
        return;
    }
    let dummy = body.dummy_joint();
    // The square-ish grid: ceil(sqrt(N)) columns, so 100 → 10×10.
    let cols = isqrt_ceil(crowd.target).max(1);
    let end = crowd
        .target
        .min(crowd.copy_count().saturating_add(SPAWN_BATCH));
    for index in crowd.copy_count()..end {
        let root = commands
            .spawn((
                // The root transform is organisational only: a skinned mesh is
                // rendered from its world-space skin palette (which pass C
                // composes under the fed crowd root), so the copy's on-screen
                // position comes from `publish_crowd`, not this transform.
                Transform::from_translation(grid_offset(index, cols)),
                Visibility::default(),
            ))
            .id();
        for (part, submesh) in crowd.submeshes.iter().enumerate() {
            commands.spawn((
                CrowdCopySubmesh(part),
                submesh.mesh.clone(),
                submesh.material.clone(),
                Transform::default(),
                Visibility::Inherited,
                SkinnedMesh {
                    inverse_bindposes: submesh.inverse_bindposes.clone(),
                    joints: vec![dummy; submesh.joint_count],
                },
                // Frustum culling is driven by the GPU-computed posed AABB
                // (`crate::gpu_avatars::stage::apply_gpu_avatar_bounds`) via this
                // copy's `GpuSkinBinding` slot, exactly like a real avatar
                // submesh — so, like it, no `NoFrustumCulling` opt-out (Phase 5).
                GpuSkinBinding {
                    slot: PoseSlotKey::Crowd(index),
                    canonical: Arc::clone(&submesh.canonical),
                },
                ChildOf(root),
            ));
        }
        crowd.copies.push(CrowdCopy {
            phase_offset: crowd_fraction(index) * PHASE_SPREAD_SECS,
            // A second, decorrelated sequence term for the rate jitter.
            rate: 1.0
                + (crowd_fraction(index.wrapping_mul(3).wrapping_add(1)) - 0.5)
                    * 2.0
                    * PLAYBACK_RATE_JITTER,
        });
    }
    if crowd.copy_count() >= crowd.target {
        info!(
            "SL_VIEWER_CROWD: {} synthetic crowd copies spawned ({} submesh instances each)",
            crowd.copy_count(),
            crowd.submeshes.len()
        );
    }
}

/// Move the crowd onto the materials the local avatar wears now: where a
/// template submesh's source has been given another material handle since the
/// last frame (a bake landed), take that handle into the template, for the
/// copies still to be spawned, and onto every copy already spawned.
///
/// Runs after every pass that settles an avatar's materials, so it never reads
/// the un-textured skin a fresh appearance resets a part to before the bake is
/// draped again. The copies are only walked when a handle changed: an unchanged
/// frame costs one lookup per template submesh whatever the crowd's size, which
/// keeps it out of the frame times the crowd exists to measure.
pub(crate) fn follow_template_materials(
    mut crowd: ResMut<GpuCrowd>,
    sources: Query<&MeshMaterial3d<FaceMaterial>, Without<CrowdCopySubmesh>>,
    mut copies: Query<(&CrowdCopySubmesh, &mut MeshMaterial3d<FaceMaterial>)>,
) {
    let mut changed = false;
    for submesh in &mut crowd.submeshes {
        let Ok(worn) = sources.get(submesh.source) else {
            continue;
        };
        if worn.0 != submesh.material.0 {
            submesh.material = worn.clone();
            changed = true;
        }
    }
    if !changed {
        return;
    }
    for (part, mut material) in &mut copies {
        let Some(submesh) = crowd.submeshes.get(part.0) else {
            continue;
        };
        if material.0 != submesh.material.0 {
            *material = submesh.material.clone();
        }
    }
}

/// Publish each spawned crowd copy's GPU-pose feed entry — the local avatar's
/// current root matrix translated to the copy's grid cell, plus the template's
/// sparse adjuster corrections — so `stage_gpu_avatars`
/// stages the copy this frame. Runs after the pose driver (the template feed is
/// published) and before the stage. A no-op when no copies exist.
pub(crate) fn publish_crowd(crowd: Res<GpuCrowd>, mut feed: ResMut<GpuAvatarPoseFeed>) {
    if crowd.copy_count() == 0 {
        return;
    }
    let Some(template) = crowd.template else {
        return;
    };
    // The local avatar's just-published root + corrections this frame.
    let Some((base_root, corrections)) = feed.template_entry(PoseSlotKey::Avatar(template)) else {
        return;
    };
    let cols = isqrt_ceil(crowd.target).max(1);
    for index in crowd.slots() {
        let root = Mat4::from_translation(grid_offset(index, cols)).mul_mat4(&base_root);
        feed.publish_real(PoseSlotKey::Crowd(index), root, corrections.clone());
    }
}

/// `ceil(sqrt(n))` for a `u32`, without floats — the square-grid column count.
const fn isqrt_ceil(n: u32) -> u32 {
    if n == 0 {
        return 0;
    }
    let mut root = 0_u32;
    while root.saturating_mul(root) < n {
        root = root.saturating_add(1);
    }
    root
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::{Assets, Handle, Mesh3d, MeshMaterial3d, StandardMaterial, World};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AgentKey, Uuid};
    use sl_viewer_kit::face_material::{FaceMaterial, inert_face_material};
    use std::sync::Arc;

    use super::{
        CELL_METRES, CrowdCopySubmesh, CrowdSubmesh, GpuCrowd, crowd_fraction,
        follow_template_materials, grid_offset, isqrt_ceil,
    };

    /// A boxed test error.
    type TestError = Box<dyn core::error::Error>;

    /// A [`GpuCrowd`] armed for `target` copies with nothing captured yet — the
    /// state right after `SL_VIEWER_CROWD=target` at login, before the user clicks
    /// Spawn crowd. (Constructed directly rather than via `Default`, which reads
    /// the process env var.)
    fn armed(target: u32) -> GpuCrowd {
        GpuCrowd {
            target,
            template: None,
            submeshes: Vec::new(),
            copies: Vec::new(),
            spawn_requested: false,
            visible_parts: 0,
        }
    }

    /// The capture is gated on the user's click, never auto-triggered: a freshly
    /// armed crowd is awaiting the trigger with `spawn_requested` clear;
    /// `request_spawn` (the button press) sets it; and once a template is captured
    /// the crowd stops awaiting the trigger, so the button retires. A disabled
    /// crowd (`SL_VIEWER_CROWD` unset → target 0) is never awaiting a trigger.
    #[test]
    fn capture_is_gated_on_the_user_trigger() {
        let mut crowd = armed(5);
        assert!(crowd.enabled(), "target 5 is enabled");
        assert!(crowd.awaiting_trigger(), "armed and uncaptured → awaiting");
        assert!(
            !crowd.spawn_requested,
            "no timing heuristic auto-triggers it"
        );

        crowd.request_spawn();
        assert!(crowd.spawn_requested, "the button press arms the capture");

        // The capture (resolve_template on the requested frame) records a template.
        crowd.template = Some(AgentKey::from(Uuid::from_u128(1)));
        assert!(
            !crowd.awaiting_trigger(),
            "captured → no longer awaiting, so the Spawn crowd button retires",
        );

        assert!(
            !armed(0).awaiting_trigger(),
            "a disabled crowd never shows the button",
        );
    }

    /// A bake that lands after the capture swaps the handle the local avatar's
    /// part wears; every copy of that part, and the template later copies are
    /// spawned from, must follow it, while the copies of another part keep
    /// theirs. Once the source is gone its copies keep the last handle it wore.
    #[test]
    fn copies_follow_a_bake_that_lands_after_the_capture() -> Result<(), TestError> {
        let mut world = World::new();
        let mut materials = Assets::<FaceMaterial>::default();
        let mut material = || materials.add(inert_face_material(StandardMaterial::default()));
        let (unbaked, baked, other) = (material(), material(), material());

        let body = world.spawn(MeshMaterial3d(unbaked.clone())).id();
        let hair = world.spawn(MeshMaterial3d(other.clone())).id();
        let mut crowd = armed(2);
        for (source, worn) in [(body, &unbaked), (hair, &other)] {
            crowd.submeshes.push(CrowdSubmesh {
                source,
                mesh: Mesh3d::default(),
                material: MeshMaterial3d(worn.clone()),
                inverse_bindposes: Handle::default(),
                joint_count: 0,
                canonical: Arc::from(Vec::<u32>::new()),
            });
        }
        world.insert_resource(crowd);
        let mut copies = Vec::new();
        for _copy in 0..2_u8 {
            for (part, worn) in [&unbaked, &other].into_iter().enumerate() {
                copies.push(
                    world
                        .spawn((CrowdCopySubmesh(part), MeshMaterial3d(worn.clone())))
                        .id(),
                );
            }
        }
        let worn = |world: &World| -> Vec<Option<Handle<FaceMaterial>>> {
            copies
                .iter()
                .map(|copy| {
                    world
                        .get::<MeshMaterial3d<FaceMaterial>>(*copy)
                        .map(|material| material.0.clone())
                })
                .collect()
        };
        let follow = |world: &mut World| -> Result<(), TestError> {
            world
                .run_system_once(follow_template_materials)
                .map_err(|error| format!("following the template: {error}"))?;
            Ok(())
        };
        let textured = vec![
            Some(baked.clone()),
            Some(other.clone()),
            Some(baked.clone()),
            Some(other),
        ];

        world.entity_mut(body).insert(MeshMaterial3d(baked.clone()));
        follow(&mut world)?;
        assert_eq!(worn(&world), textured, "both body copies took the bake");
        assert_eq!(
            world
                .resource::<GpuCrowd>()
                .submeshes
                .first()
                .map(|submesh| submesh.material.0.clone()),
            Some(baked),
            "a copy spawned from now on starts on the bake",
        );

        let _despawned = world.despawn(body);
        follow(&mut world)?;
        assert_eq!(worn(&world), textured, "a gone source changes nothing");
        Ok(())
    }

    #[test]
    fn isqrt_ceil_is_the_ceiling_of_the_square_root() {
        assert_eq!(isqrt_ceil(0), 0);
        assert_eq!(isqrt_ceil(1), 1);
        assert_eq!(isqrt_ceil(4), 2);
        assert_eq!(isqrt_ceil(5), 3);
        assert_eq!(isqrt_ceil(100), 10);
        assert_eq!(isqrt_ceil(101), 11);
    }

    #[test]
    fn crowd_fraction_is_in_unit_range_and_deterministic() {
        for index in [0_u32, 1, 7, 99, 1000, 0x1_0001] {
            let value = crowd_fraction(index);
            assert!((0.0..1.0).contains(&value), "index {index} → {value}");
            assert!((crowd_fraction(index) - value).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn crowd_fractions_spread_across_the_unit_interval() {
        // The first 100 offsets, sorted, cover the interval with no large gap
        // (a low-discrepancy sequence), so the crowd is not phase-clustered.
        let mut values: Vec<f32> = (0..100_u32).map(crowd_fraction).collect();
        values.sort_by(f32::total_cmp);
        let max_gap = values
            .windows(2)
            .map(|pair| pair.get(1).copied().unwrap_or(0.0) - pair.first().copied().unwrap_or(0.0))
            .fold(0.0_f32, f32::max);
        assert!(max_gap < 0.1, "no phase-cluster gap > 0.1: {max_gap}");
        assert!(
            values.first().copied().unwrap_or(1.0) < 0.05,
            "covers the low end"
        );
        assert!(
            values.last().copied().unwrap_or(0.0) > 0.95,
            "covers the high end"
        );
    }

    #[test]
    fn grid_is_square_centred_and_flat() {
        // A 10×10 block: first cell is the top-left corner, and the block is
        // centred on the origin (corners symmetric about zero), flat on Y.
        let corner = grid_offset(0, 10);
        let far = grid_offset(99, 10);
        assert!(corner.y.abs() < f32::EPSILON, "flat on the ground plane");
        assert!(far.y.abs() < f32::EPSILON, "flat on the ground plane");
        assert!((corner.x + far.x).abs() < f32::EPSILON, "centred in X");
        assert!((corner.z + far.z).abs() < f32::EPSILON, "centred in Z");
        // Neighbouring columns are exactly one cell apart.
        let step = grid_offset(1, 10).x - grid_offset(0, 10).x;
        assert!((step - CELL_METRES).abs() < f32::EPSILON);
    }
}
