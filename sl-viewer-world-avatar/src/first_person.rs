//! What of the **own** avatar is drawn while the camera looks out of its eyes
//! (`viewer-mouselook-own-head-visible-from-inside`).
//!
//! The mouselook camera sits inside the head, so anything drawn there is seen
//! from the inside: the skull, the hair, a hat, a mesh head. The reference never
//! draws them in that view, and what it does instead depends on the
//! `FirstPersonAvatarVisible` setting ([`FirstPersonAvatarVisible`]):
//!
//! - **Body shown** — [`OwnAvatarView::Headless`]. The base head, hair and
//!   eyelashes are skipped when the view is drawn but still drawn into the
//!   shadow map (`LLVOAvatar::renderSkinned` gates them on
//!   `LLAgent::needsRenderHead() || LLPipeline::sShadowRender`), so the avatar's
//!   shadow keeps its head. The eyeballs are skipped in every pass
//!   (`renderRigid` has no shadow exception). An object worn on a point whose
//!   `visible_in_first_person` is off — the head points — is removed from every
//!   pass, shadows included (`LLVOAvatarSelf::updateAttachmentVisibility` zeroes
//!   its drawable type).
//! - **Body hidden** — [`OwnAvatarView::Hidden`]. Nothing of the avatar is drawn
//!   (`LLAgent::needsRenderAvatar`); `derender::hide_suppressed_avatars`, the one
//!   writer of an avatar anchor's visibility, hides the whole subtree.
//!
//! How each of those is expressed here follows from who else is writing what:
//!
//! - A base part's `Visibility` belongs to `apply_avatar_part_visibility` (bakes,
//!   alpha layers, the skirt), and a rigged submesh's to the bake-on-mesh and PBR
//!   face passes, so neither is touched. They are moved onto other **render
//!   layers** instead, with a leaf [`Propagate`] overriding the body root's: a
//!   head part onto [`dynamic_shadow_only_render_layers`] (the sun sees it, the
//!   main camera does not), an eyeball or a rigged submesh worn on a head point
//!   onto [`dynamic_probe_only_render_layers`] (neither does).
//! - A **rigid** attachment hangs off its point's node, and nothing else writes
//!   that node's `Visibility`, so the node is hidden. A layer would not reach
//!   through: the attachment's own object entity carries a `Propagate` of its
//!   own.
//!
//! Every override is recorded with a [`FirstPersonLayers`] marker and taken
//! back off when the view no longer wants it, so a part is only ever re-layered
//! by the system that layered it.
//!
//! Reference (Firestorm, read-only): `llagent.cpp` (`needsRenderAvatar`,
//! `needsRenderHead`), `llvoavatar.cpp` (`renderSkinned`, `renderTransparent`,
//! `renderRigid`), `llvoavatarself.cpp` (`updateAttachmentVisibility`),
//! `avatar_lad.xml` (`visible_in_first_person`).

use std::collections::HashMap;

use bevy::app::Propagate;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use sl_client_bevy::SlIdentity;

use crate::avatars::{AttachmentPointNode, AvatarBodyPart};
use sl_viewer_kit::avatar_assets::BodyRegion;
use sl_viewer_kit::probe_layers::{
    dynamic_probe_only_render_layers, dynamic_shadow_only_render_layers,
};
use sl_viewer_world_api::{
    AvatarPickTarget, AvatarState, CameraMode, FirstPersonAvatarVisible, ObjectState,
};
use sl_viewer_world_objects::objects::WornPickTarget;

/// How much of the own avatar the current camera mode and RLV draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnAvatarView {
    /// Everything: any mode but mouselook, with no RLV restriction on it.
    Whole,
    /// Everything but the head and what is worn on it — mouselook with the
    /// body shown, or `@showselfhead`.
    Headless(HeadlessBy),
    /// Nothing: mouselook with the body hidden, or `@showself`
    /// (`LLAgent::needsRenderAvatar`).
    Hidden,
}

/// What took the own avatar's head away, which decides which worn objects go
/// with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadlessBy {
    /// Mouselook: an object worn on a point not visible in first person.
    FirstPerson,
    /// RLV's `@showselfhead`: an object worn on a head point
    /// (`LLVOAvatarSelf::updateAttachmentVisibility`'s `RLV_ATTACHGROUP_HEAD`).
    Rlv,
    /// Both at once: either kind.
    Both,
}

/// What RLV hides of the own avatar (`@showself`, `@showselfhead`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RlvSelfView {
    /// Nothing.
    #[default]
    Shown,
    /// The head and what is worn on it.
    Headless,
    /// The whole avatar.
    Hidden,
}

impl RlvSelfView {
    /// What the RLV display rules hide, from a resource a host may leave out.
    #[must_use]
    pub fn of(rules: Option<&sl_viewer_world_api::rlv::RlvDisplayRules>) -> Self {
        match rules {
            Some(rules) if !rules.can_show_self() => Self::Hidden,
            Some(rules) if !rules.can_show_self_head() => Self::Headless,
            _ => Self::Shown,
        }
    }
}

impl OwnAvatarView {
    /// The view for camera `mode` under the `FirstPersonAvatarVisible` setting
    /// and what RLV hides.
    #[must_use]
    pub const fn of(
        mode: CameraMode,
        body_visible: FirstPersonAvatarVisible,
        rlv: RlvSelfView,
    ) -> Self {
        match (mode, body_visible.0, rlv) {
            (_, _, RlvSelfView::Hidden) | (CameraMode::Mouselook, false, _) => Self::Hidden,
            (CameraMode::Mouselook, true, RlvSelfView::Shown) => {
                Self::Headless(HeadlessBy::FirstPerson)
            }
            (CameraMode::Mouselook, true, RlvSelfView::Headless) => {
                Self::Headless(HeadlessBy::Both)
            }
            (CameraMode::ThirdPerson | CameraMode::Flycam, _, RlvSelfView::Headless) => {
                Self::Headless(HeadlessBy::Rlv)
            }
            (CameraMode::ThirdPerson | CameraMode::Flycam, _, RlvSelfView::Shown) => Self::Whole,
        }
    }

    /// The view the world is in right now, from resources a host may leave out:
    /// no camera mode is third person, no setting is the default, and no RLV
    /// rules hide nothing.
    #[must_use]
    pub fn current(
        mode: Option<&CameraMode>,
        body_visible: Option<&FirstPersonAvatarVisible>,
        rlv: Option<&sl_viewer_world_api::rlv::RlvDisplayRules>,
    ) -> Self {
        Self::of(
            mode.copied().unwrap_or_default(),
            body_visible.copied().unwrap_or_default(),
            RlvSelfView::of(rlv),
        )
    }

    /// The layers a base part of `region` is moved onto in this view, or `None`
    /// to leave it on the body root's.
    #[must_use]
    pub const fn base_part_layers(self, region: BodyRegion) -> Option<FirstPersonLayers> {
        // `@showselfhead` takes the head out of the view the same way
        // (`needsRenderHead`), the shadow pass keeping it.
        match (self, region) {
            (Self::Headless(_), BodyRegion::Head | BodyRegion::Hair) => {
                Some(FirstPersonLayers::ShadowOnly)
            }
            (Self::Headless(_), BodyRegion::Eyes) => Some(FirstPersonLayers::ProbeOnly),
            (Self::Headless(_), BodyRegion::Upper | BodyRegion::Lower | BodyRegion::Skirt)
            | (Self::Whole | Self::Hidden, _) => None,
        }
    }

    /// Whether this view removes an object worn on a point whose
    /// `visible_in_first_person` is `visible_in_first_person` and which is
    /// (`on_head`) or is not on the head.
    #[must_use]
    pub const fn hides_worn_on(self, visible_in_first_person: bool, on_head: bool) -> bool {
        match self {
            Self::Headless(HeadlessBy::FirstPerson) => !visible_in_first_person,
            Self::Headless(HeadlessBy::Rlv) => on_head,
            Self::Headless(HeadlessBy::Both) => !visible_in_first_person || on_head,
            Self::Whole | Self::Hidden => false,
        }
    }
}

/// The render layers this module put on an own-avatar part or submesh, beside
/// the [`Propagate`] that carries them — the marker that says the override is
/// this module's to take back.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstPersonLayers {
    /// Casts the sun's shadow, not drawn in the main view.
    ShadowOnly,
    /// Neither drawn in the main view nor shadowed.
    ProbeOnly,
}

impl FirstPersonLayers {
    /// The render layers this override stands for.
    #[must_use]
    pub fn render_layers(self) -> RenderLayers {
        match self {
            Self::ShadowOnly => dynamic_shadow_only_render_layers(),
            Self::ProbeOnly => dynamic_probe_only_render_layers(),
        }
    }
}

/// What the first-person view is decided by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the camera mode, the
/// show-my-body preference and our own agent id.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct FirstPersonGate<'w> {
    /// The camera mode, absent before the camera exists.
    mode: Option<Res<'w, CameraMode>>,
    /// Whether our own body shows in first person.
    body_visible: Option<Res<'w, FirstPersonAvatarVisible>>,
    /// Our own agent, whose body and attachments are affected.
    identity: Option<Res<'w, SlIdentity>>,
    /// What RLV's `@showself` and `@showselfhead` hide.
    rlv: Option<Res<'w, sl_viewer_world_api::rlv::RlvDisplayRules>>,
}

/// The entities the first-person view hides and reveals, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[expect(
    missing_debug_implementations,
    reason = "`Commands` does not implement Debug; a hand-written impl could only print the \
              field names"
)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct FirstPersonTargets<'w, 's> {
    /// The base body parts, whose render layers are switched.
    parts: Query<
        'w,
        's,
        (
            Entity,
            &'static AvatarBodyPart,
            Option<&'static FirstPersonLayers>,
        ),
    >,
    /// The worn rigged submeshes, likewise.
    submeshes: Query<
        'w,
        's,
        (
            Entity,
            &'static AvatarPickTarget,
            &'static WornPickTarget,
            Option<&'static FirstPersonLayers>,
        ),
    >,
    /// The attachment-point nodes, hidden wholesale.
    nodes: Query<'w, 's, (&'static AttachmentPointNode, &'static mut Visibility)>,
    /// What writes the switched layers.
    commands: Commands<'w, 's>,
}

/// Apply [`OwnAvatarView::Headless`] to the own avatar, and take it back off in
/// any other view — see the [module documentation](self) for which lever each
/// piece is moved with and why.
///
/// A poll rather than a change-driven pass: a part is rebuilt, an attachment
/// worn or a mesh head re-rezzed while the camera stays in mouselook, and each
/// of those arrives as a fresh entity with no override on it.
pub(crate) fn apply_first_person_view(
    gate: FirstPersonGate,
    avatars: Res<AvatarState>,
    objects: Res<ObjectState>,
    mut targets: FirstPersonTargets,
) {
    let view = OwnAvatarView::current(
        gate.mode.as_deref(),
        gate.body_visible.as_deref(),
        gate.rlv.as_deref(),
    );
    let own = gate
        .identity
        .as_deref()
        .and_then(|identity| identity.agent_id);

    for (entity, part, current) in &targets.parts {
        let wanted = if Some(part.agent()) == own {
            view.base_part_layers(part.region())
        } else {
            None
        };
        reconcile_layers(&mut targets.commands, entity, current, wanted);
    }

    // The own body's points, each with its first-person flag, so a rigged
    // submesh can be judged by the point its object is worn on.
    let mut point_visible: HashMap<u8, bool> = HashMap::new();
    if let Some(own) = own {
        for (point, node) in avatars.attachment_nodes_of(own) {
            let Ok((marker, mut visibility)) = targets.nodes.get_mut(node) else {
                continue;
            };
            point_visible.insert(point, marker.visible_in_first_person);
            let wanted = if view.hides_worn_on(marker.visible_in_first_person, is_head_point(point))
            {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            visibility.set_if_neq(wanted);
        }
    }

    for (entity, wearer, worn, current) in &targets.submeshes {
        let hidden = Some(wearer.agent) == own
            && objects
                .attachment_point_of(worn.scoped)
                .and_then(|point| {
                    point_visible
                        .get(&point)
                        .map(|visible| view.hides_worn_on(*visible, is_head_point(point)))
                })
                .unwrap_or(false);
        let wanted = hidden.then_some(FirstPersonLayers::ProbeOnly);
        reconcile_layers(&mut targets.commands, entity, current, wanted);
    }
}

/// Whether attachment point `point` is on the head, the group `@showselfhead`
/// hides.
fn is_head_point(point: u8) -> bool {
    sl_viewer_world_api::rlv::RlvAttachmentPoint::from_index(point)
        .is_some_and(|point| point.group() == sl_viewer_world_api::rlv::RlvAttachGroup::Head)
}

/// Move `entity` onto the `wanted` override, or off the one it `current`ly has.
/// Taking an override off removes the [`Propagate`] with it, which puts the
/// entity back on the layers its parent propagates.
fn reconcile_layers(
    commands: &mut Commands,
    entity: Entity,
    current: Option<&FirstPersonLayers>,
    wanted: Option<FirstPersonLayers>,
) {
    match (current.copied(), wanted) {
        (Some(current), Some(wanted)) if current == wanted => {}
        (_, Some(wanted)) => {
            commands
                .entity(entity)
                .insert((Propagate(wanted.render_layers()), wanted));
        }
        (Some(_current), None) => {
            commands
                .entity(entity)
                .remove::<(Propagate<RenderLayers>, FirstPersonLayers)>();
        }
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{FirstPersonLayers, HeadlessBy, OwnAvatarView, RlvSelfView};
    use sl_viewer_kit::avatar_assets::BodyRegion;
    use sl_viewer_world_api::{CameraMode, FirstPersonAvatarVisible};

    /// Only mouselook changes what is drawn, and the setting decides between
    /// losing the head and losing everything.
    #[test]
    fn the_view_follows_the_mode_and_the_setting() {
        for body_visible in [true, false] {
            let setting = FirstPersonAvatarVisible(body_visible);
            assert_eq!(
                OwnAvatarView::of(CameraMode::ThirdPerson, setting, RlvSelfView::Shown),
                OwnAvatarView::Whole
            );
            assert_eq!(
                OwnAvatarView::of(CameraMode::Flycam, setting, RlvSelfView::Shown),
                OwnAvatarView::Whole
            );
        }
        assert_eq!(
            OwnAvatarView::of(
                CameraMode::Mouselook,
                FirstPersonAvatarVisible(true),
                RlvSelfView::Shown
            ),
            OwnAvatarView::Headless(HeadlessBy::FirstPerson)
        );
        assert_eq!(
            OwnAvatarView::of(
                CameraMode::Mouselook,
                FirstPersonAvatarVisible(false),
                RlvSelfView::Shown
            ),
            OwnAvatarView::Hidden
        );
        // A host with none of the resources draws the whole avatar.
        assert_eq!(
            OwnAvatarView::current(None, None, None),
            OwnAvatarView::Whole
        );
    }

    /// `@showself` hides the avatar in every mode; `@showselfhead` takes its
    /// head in every mode, on top of what mouselook takes.
    #[test]
    fn rlv_hides_the_self_or_its_head_in_every_mode() {
        let shown = FirstPersonAvatarVisible(true);
        for mode in [
            CameraMode::ThirdPerson,
            CameraMode::Flycam,
            CameraMode::Mouselook,
        ] {
            assert_eq!(
                OwnAvatarView::of(mode, shown, RlvSelfView::Hidden),
                OwnAvatarView::Hidden
            );
        }
        assert_eq!(
            OwnAvatarView::of(CameraMode::ThirdPerson, shown, RlvSelfView::Headless),
            OwnAvatarView::Headless(HeadlessBy::Rlv)
        );
        assert_eq!(
            OwnAvatarView::of(CameraMode::Mouselook, shown, RlvSelfView::Headless),
            OwnAvatarView::Headless(HeadlessBy::Both)
        );
        // Under @showselfhead alone, what goes is what is on the head — a hat
        // visible in first person included, a watch not.
        let rlv = OwnAvatarView::Headless(HeadlessBy::Rlv);
        assert!(rlv.hides_worn_on(true, true));
        assert!(!rlv.hides_worn_on(false, false));
        let both = OwnAvatarView::Headless(HeadlessBy::Both);
        assert!(both.hides_worn_on(true, true));
        assert!(both.hides_worn_on(false, false));
        assert!(!both.hides_worn_on(true, false));
        assert!(super::is_head_point(2), "the skull");
        assert!(!super::is_head_point(5), "the left hand");
    }

    /// With the body shown in mouselook, the head and hair keep their shadow,
    /// the eyeballs lose theirs too, and the body below the neck is untouched.
    #[test]
    fn a_headless_view_layers_exactly_the_head_parts() {
        let view = OwnAvatarView::Headless(HeadlessBy::FirstPerson);
        let layered: Vec<(BodyRegion, Option<FirstPersonLayers>)> = [
            BodyRegion::Head,
            BodyRegion::Hair,
            BodyRegion::Eyes,
            BodyRegion::Upper,
            BodyRegion::Lower,
            BodyRegion::Skirt,
        ]
        .into_iter()
        .map(|region| (region, view.base_part_layers(region)))
        .collect();
        assert_eq!(
            layered,
            vec![
                (BodyRegion::Head, Some(FirstPersonLayers::ShadowOnly)),
                (BodyRegion::Hair, Some(FirstPersonLayers::ShadowOnly)),
                (BodyRegion::Eyes, Some(FirstPersonLayers::ProbeOnly)),
                (BodyRegion::Upper, None),
                (BodyRegion::Lower, None),
                (BodyRegion::Skirt, None),
            ]
        );
        for other in [OwnAvatarView::Whole, OwnAvatarView::Hidden] {
            assert_eq!(other.base_part_layers(BodyRegion::Head), None, "{other:?}");
        }
    }

    /// Only a headless view removes worn objects, and only those on a point
    /// that is not visible in first person. A hidden view removes everything
    /// through the anchor instead, so it needs nothing per point.
    #[test]
    fn only_a_headless_view_removes_what_is_worn_on_the_head() {
        let headless = OwnAvatarView::Headless(HeadlessBy::FirstPerson);
        assert!(headless.hides_worn_on(false, false));
        assert!(!headless.hides_worn_on(true, true));
        assert!(!OwnAvatarView::Whole.hides_worn_on(false, true));
        assert!(!OwnAvatarView::Hidden.hides_worn_on(false, true));
    }
}
