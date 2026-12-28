//! Selecting, moving and turning avatars with the build tools: the
//! reference's `AllowSelectAvatar` debug switch (Advanced ▸ Avatar ▸
//! Character Tests ▸ Allow Select Avatar).
//!
//! With the switch on, a click of the select tool on an avatar selects it
//! (`crate::edit_selection`, the reference's `LLToolSelect` forcing the
//! selection past `canSelectObject`'s "can't select avatars"), and the move
//! and rotate manipulators and the Object tab's position and rotation fields
//! move and turn it (`crate::gizmos`, `crate::edit_tool`). Nothing of that
//! goes to the grid — no grid moves an avatar for an object update — so the
//! edited pose is this viewer's alone, held in
//! [`AvatarPoseOverrides`]
//! against the grid's updates for as long as the switch stays on, after the
//! avatar is deselected too (the reference's `mAvatarOverridesMap`). The
//! avatar layer draws the body there; this module holds the selected
//! avatar's object node, which the manipulator's pivot follows, in step.
//!
//! The own avatar is the exception on rotation, as in the reference's
//! `LLManipRotate::drag`: its facing is the heading the movement controls
//! hold, so turning it turns that heading (`gAgent.resetAxes`), which the grid
//! is told about like any other turn.
//!
//! The overrides end when the switch goes off (and the selected avatars are
//! deselected with it), when the avatar leaves, and — for a lone selected
//! avatar — when the view is reset (`Escape`, or an `@setcam` reset), the
//! reference's `LLAgentCamera::resetView` calling `resetObjectOverrides`.
//!
//! Reference (Firestorm, read-only): `llselectmgr` (`overrideObjectUpdates`,
//! `overrideAvatarUpdates`, `isMovableAvatarSelected`), `lltoolselect`,
//! `llmaniprotate`, `llagentcamera`, `app_settings/settings.xml`.

use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use sl_client_bevy::{AgentKey, Rotation, ScopedObjectId, SlIdentity, Vector};
use sl_settings::SettingValue;
use sl_viewer_settings::ViewerSettings;

use crate::gizmos::{EditTransformQuery, GizmoInteraction, write_back_motion};
use crate::objects::{ObjectCategory, ObjectSlMotion, SceneObject};
use crate::world_api::avatar_pose_override::{AvatarPoseOverrides, SETTING_ALLOW_SELECT_AVATAR};
use crate::world_api::{AvatarControls, AvatarState, CameraRequest, InputContext, ObjectState};
use crate::world_api::{EditToolState, SelectionSet};

/// Register `AllowSelectAvatar`: off, and not saved (the reference's
/// `Persist` 0), so a session never starts with avatars selectable.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_transient(
        SETTING_ALLOW_SELECT_AVATAR,
        SettingValue::Bool(false),
        "setting-desc-AllowSelectAvatar",
    );
}

/// Whether `AllowSelectAvatar` is on in `settings` (off without a store).
#[must_use]
pub fn avatars_selectable(settings: Option<&ViewerSettings>) -> bool {
    settings.is_some_and(|settings| {
        settings
            .store()
            .get_bool(SETTING_ALLOW_SELECT_AVATAR)
            .unwrap_or(false)
    })
}

/// A selected avatar moved or turned by a numeric field of the Object tab
/// (`crate::edit_tool`), in place of the `MultipleObjectUpdate` an object's
/// edit sends. The values are region-local, Second Life frame; `None` leaves
/// that part of the pose to the grid.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct AvatarPoseEdited {
    /// The avatar's object.
    pub scoped: ScopedObjectId,
    /// Where it was put.
    pub position: Option<Vector>,
    /// How it was turned.
    pub rotation: Option<Rotation>,
}

/// The plugin: the overrides, the edits that set them, and what ends them.
/// Added by [`crate::gizmos::EditGizmoPlugin`], whose drags it reads.
#[derive(Debug, Default)]
pub struct EditAvatarPlugin;

impl Plugin for EditAvatarPlugin {
    /// Register the overrides and their systems. The edits are taken after the
    /// drag that made them, the hold runs after the grid's updates of the
    /// frame, and the view reset looks at the selection before `Escape`
    /// empties it.
    fn build(&self, app: &mut App) {
        app.init_resource::<AvatarPoseOverrides>()
            .init_resource::<SelectionSet>()
            .add_message::<AvatarPoseEdited>()
            .add_message::<CameraRequest>()
            .add_systems(
                Update,
                (
                    release_avatars_when_disallowed,
                    reset_lone_avatar_on_view_reset
                        .before(crate::edit_selection::clear_selection_on_escape),
                    take_avatar_edits.after(crate::gizmos::drive_gizmo_interaction),
                    hold_avatar_nodes.after(crate::objects::update_objects),
                )
                    .chain(),
            );
    }
}

/// The agent an avatar object `scoped` is, when the object model has it.
fn agent_of(objects: &ObjectState, scoped: &ScopedObjectId) -> Option<AgentKey> {
    objects
        .full_key(scoped)
        .map(|full| AgentKey::from(full.uuid()))
}

/// The heading (yaw about the Second Life up axis, radians) a rotation faces,
/// as `AvatarMotion::yaw` reads it.
fn heading_of(rotation: &Rotation) -> f32 {
    let Rotation { x, y, z, s } = rotation;
    let siny_cosp = 2.0 * (s * z + x * y);
    let cosy_cosp = 1.0 - 2.0 * (y * y + z * z);
    siny_cosp.atan2(cosy_cosp)
}

/// Hold one edit of an avatar: its position, and its rotation — or, for the
/// own avatar, the heading the movement controls face (`gAgent.resetAxes`),
/// only when it changed so a drag does not resend an unchanged one.
fn hold_edit(
    edit: &AvatarPoseEdited,
    own: Option<AgentKey>,
    objects: &ObjectState,
    overrides: &mut AvatarPoseOverrides,
    controls: Option<&mut AvatarControls>,
) {
    let Some(agent) = agent_of(objects, &edit.scoped) else {
        return;
    };
    if let Some(position) = &edit.position {
        overrides.set_position(agent, edit.scoped, position.clone());
    }
    let Some(rotation) = &edit.rotation else {
        return;
    };
    if own == Some(agent) {
        let heading = heading_of(rotation);
        if let Some(controls) = controls
            && (controls.yaw - heading).abs() > HEADING_EPSILON
            && controls.forced_heading != Some(heading)
        {
            controls.forced_heading = Some(heading);
        }
    } else {
        overrides.set_rotation(agent, edit.scoped, rotation.clone());
    }
}

/// How far (radians) a dragged own-avatar heading must move from the held one
/// before it is passed on.
const HEADING_EPSILON: f32 = 1.0e-4;

/// Take this frame's avatar edits — the live manipulator drag's and the
/// numeric fields' — into the overrides. Ignored while the switch is off (the
/// selection then holds no avatar).
fn take_avatar_edits(
    settings: Option<Res<ViewerSettings>>,
    interaction: Res<GizmoInteraction>,
    mut edits: MessageReader<AvatarPoseEdited>,
    identity: Option<Res<SlIdentity>>,
    objects: Res<ObjectState>,
    mut overrides: ResMut<AvatarPoseOverrides>,
    mut controls: Option<ResMut<AvatarControls>>,
) {
    let typed: Vec<AvatarPoseEdited> = edits.read().cloned().collect();
    let (dragged, turns) = interaction.dragged_avatars();
    if (typed.is_empty() && dragged.is_empty()) || !avatars_selectable(settings.as_deref()) {
        return;
    }
    let own = identity.and_then(|identity| identity.agent_id);
    let dragged = dragged
        .iter()
        .map(|(scoped, position, rotation)| AvatarPoseEdited {
            scoped: *scoped,
            position: Some(position.clone()),
            rotation: turns.then(|| rotation.clone()),
        });
    for edit in typed.into_iter().chain(dragged) {
        hold_edit(
            &edit,
            own,
            &objects,
            &mut overrides,
            controls.as_deref_mut(),
        );
    }
}

/// Keep each held avatar's object node at its edited pose against the grid's
/// updates (the reference's `overrideObjectUpdates`), so the manipulator that
/// follows the node stays on the drawn body. Written only where it differs,
/// so an unchanged node is not marked changed every frame.
fn hold_avatar_nodes(
    overrides: Res<AvatarPoseOverrides>,
    objects: Res<ObjectState>,
    mut motions: Query<(&mut ObjectSlMotion, &SceneObject)>,
    mut transforms: EditTransformQuery,
) {
    for (_agent, held) in overrides.iter() {
        let Some(entity) = objects.entity_by_scoped(&held.scoped) else {
            continue;
        };
        let Ok((mut motion, scene)) = motions.get_mut(entity) else {
            continue;
        };
        let moved = held
            .position
            .as_ref()
            .is_some_and(|position| *position != motion.position);
        let turned = held
            .rotation
            .as_ref()
            .is_some_and(|rotation| *rotation != motion.rotation);
        if !moved && !turned {
            continue;
        }
        if let Some(position) = held.position.as_ref().filter(|_held| moved) {
            motion.position = position.clone();
        }
        if let Some(rotation) = held.rotation.as_ref().filter(|_held| turned) {
            motion.rotation = rotation.clone();
        }
        write_back_motion(&motion, scene, entity, None, &mut transforms);
    }
}

/// With the switch off, let every held avatar go and deselect the selected
/// ones (the reference's `overrideAvatarUpdates` resetting the map once
/// `mAllowSelectAvatar` is off), and drop the override of an avatar that has
/// left (`isDead`).
fn release_avatars_when_disallowed(
    settings: Option<Res<ViewerSettings>>,
    avatars: Option<Res<AvatarState>>,
    mut selection: ResMut<SelectionSet>,
    mut overrides: ResMut<AvatarPoseOverrides>,
    scenes: Query<&SceneObject>,
) {
    if !avatars_selectable(settings.as_deref()) {
        if !overrides.is_empty() {
            *overrides = AvatarPoseOverrides::default();
        }
        let selected_avatars: Vec<ScopedObjectId> = selection
            .iter()
            .filter(|node| {
                scenes
                    .get(node.entity)
                    .is_ok_and(|scene| scene.category == ObjectCategory::Avatar)
            })
            .map(|node| node.scoped)
            .collect();
        for scoped in selected_avatars {
            selection.remove(scoped);
        }
        return;
    }
    if overrides.is_empty() {
        return;
    }
    if let Some(avatars) = avatars {
        let gone = overrides
            .iter()
            .any(|(agent, _held)| avatars.body_root_of(agent).is_none());
        if gone {
            overrides.retain(|agent, _held| avatars.body_root_of(agent).is_some());
        }
    }
}

/// What tells a view reset (see [`reset_lone_avatar_on_view_reset`]), bundled
/// as one [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ViewReset<'w, 's> {
    /// The keyboard, for `Escape`.
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    /// Whether the world has the keyboard.
    context: Option<Res<'w, InputContext>>,
    /// Whether a UI node holds focus.
    focus: Option<Res<'w, InputFocus>>,
    /// The camera requests, for a [`CameraRequest::Reset`].
    requests: MessageReader<'w, 's, CameraRequest>,
    /// The build tool, which `Escape` must be pressed in to reach the
    /// selection.
    tool: Option<Res<'w, EditToolState>>,
}

impl ViewReset<'_, '_> {
    /// Whether the view is reset this frame: a [`CameraRequest::Reset`], or
    /// `Escape` in the world while the build tool is active.
    fn happened(&mut self) -> bool {
        let requested = self
            .requests
            .read()
            .any(|request| matches!(request, CameraRequest::Reset));
        let escaped = self.keyboard.just_pressed(KeyCode::Escape)
            && self
                .context
                .as_ref()
                .is_some_and(|context| context.is_world())
            && self
                .focus
                .as_ref()
                .is_none_or(|focus| focus.get().is_none())
            && self.tool.as_ref().is_some_and(|tool| tool.active);
        requested || escaped
    }
}

/// A view reset with one avatar selected lets that avatar go back to where the
/// grid has it: the reference's `LLAgentCamera::resetView`, which resets the
/// selection's overrides when it is a single avatar. The reset is `Escape` in
/// the world or a [`CameraRequest::Reset`].
fn reset_lone_avatar_on_view_reset(
    mut reset: ViewReset,
    selection: Res<SelectionSet>,
    objects: Res<ObjectState>,
    scenes: Query<&SceneObject>,
    mut overrides: ResMut<AvatarPoseOverrides>,
) {
    if !reset.happened() || overrides.is_empty() || selection.len() != 1 {
        return;
    }
    let Some(node) = selection.primary() else {
        return;
    };
    if scenes
        .get(node.entity)
        .is_ok_and(|scene| scene.category == ObjectCategory::Avatar)
        && let Some(agent) = agent_of(&objects, &node.scoped)
    {
        let _released = overrides.remove(agent);
    }
}

#[cfg(test)]
pub(crate) mod tests;
