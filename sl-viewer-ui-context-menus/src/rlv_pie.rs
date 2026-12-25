//! What a worn object's RLV restrictions leave of an **object's pie**.
//!
//! The object pie and the attachment pies ask the send-side gate
//! ([`RlvGate`]) once per slice family when they open — touch, sit, stand,
//! edit, build, wear, delete, buy — and turn each answer into the condition key
//! that lights the slice. The same answers are asked again when a slice is
//! picked, because a restriction can arrive while the pie is open: the slice
//! was lit when it was drawn, and the command it would send is forbidden now.
//! One function ([`PieVerdicts::of`]) answers both, so a greyed slice and a
//! refused action cannot disagree.
//!
//! Reference (Firestorm, read-only): `llviewermenu.cpp` — `enable_object_touch`
//! (`canTouch`), `enable_sit_object` / `enable_object_sit` (`canSit`,
//! `canStand`), `enable_object_edit` (`canEdit`), `object_is_wearable` and
//! `LLObjectAttachToAvatar` (`@rez`: attaching from the world is a take),
//! `enable_object_delete` / `rlvCanDeleteOrReturn`, `enable_buy_object`
//! (`canBuyObject`); `lltoolmgr.cpp` `LLToolMgr::canEdit` (`canBuild`).

use sl_client_bevy::{SlAgentParcel, Vector};

use crate::objects::ObjectRayHit;
use crate::world_api::rlv_gate::{RlvGate, RlvObject};
use crate::world_api::{ObjectPickSummary, ObjectState};

/// The RLV answer for each family of an object pie's slices.
///
/// Every field is `true` when nothing is held, so a pie with RLV off is exactly
/// the pie the object's own flags make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one yes/no per slice family, each a different reference predicate"
)]
pub struct PieVerdicts {
    /// Touch (`canTouch` at the pick).
    pub touch: bool,
    /// Sit Here (`canSit` at the pick).
    pub sit: bool,
    /// Stand Up (`canStand`).
    pub stand: bool,
    /// Edit (`canEdit` of the object).
    pub edit: bool,
    /// Create, which opens the build tools (`canBuild`).
    pub build: bool,
    /// Wear and the Attach points: attaching from the world takes the object
    /// out of it, which `@rez` forbids.
    pub wear: bool,
    /// Delete and Return (`rlvCanDeleteOrReturn`).
    pub delete: bool,
    /// Buy (`canBuyObject`).
    pub buy: bool,
    /// Drop an attachment onto the ground: it lands in the world, which
    /// `@rez` forbids (`llviewermenu.cpp:9514`).
    pub drop: bool,
    /// Sit on the ground (`canGroundSit`).
    pub ground_sit: bool,
}

impl PieVerdicts {
    /// What the gate says about the object `hit` picked.
    #[must_use]
    pub fn of(
        gate: &RlvGate<'_, '_>,
        hit: &ObjectRayHit,
        state: &ObjectState,
        parcel: Option<&SlAgentParcel>,
    ) -> Self {
        Self::of_pick(
            gate,
            &hit.summary,
            Some(&hit.surface.position),
            state,
            parcel,
        )
    }

    /// What the gate says about the object `summary` resolves, picked at
    /// `point` in the prim's own frame — or at its centre, for a pick that
    /// carries no surface.
    #[must_use]
    pub fn of_pick(
        gate: &RlvGate<'_, '_>,
        summary: &ObjectPickSummary,
        point: Option<&Vector>,
        state: &ObjectState,
        parcel: Option<&SlAgentParcel>,
    ) -> Self {
        if gate.is_unrestricted() {
            return Self::UNRESTRICTED;
        }
        let object = gate.object(summary.picked_scoped);
        let offset = point.map_or([0.0; 3], |point| {
            gate.pick_offset_in_object(summary.picked_scoped, point)
        });
        let editable =
            state.agent_owns(&summary.root_scoped) || state.agent_can_modify(&summary.root_scoped);
        // Whether the agent sits on this linkset, which `@unsit` keeps in the
        // world.
        let seated_on_it = parcel
            .and_then(|parcel| parcel.seated_on)
            .and_then(|seat| gate.object_by_key(seat))
            .is_some_and(|seat| seat.root == summary.root_full.uuid());
        let on_object = |ask: &dyn Fn(&RlvObject) -> bool| object.as_ref().is_some_and(ask);
        Self {
            touch: on_object(&|object| gate.allows(|rlv| rlv.can_touch(object, offset))),
            sit: on_object(&|object| gate.allows(|rlv| rlv.can_sit(object, offset))),
            stand: gate.allows(|rlv| rlv.can_stand()),
            edit: on_object(&|object| gate.allows(|rlv| rlv.can_edit_object(object))),
            build: gate.allows(|rlv| rlv.can_build()),
            wear: gate.allows(|rlv| rlv.can_rez()),
            delete: on_object(&|object| {
                gate.allows(|rlv| rlv.can_delete_or_return(object, editable, seated_on_it))
            }),
            buy: gate.allows(|rlv| rlv.can_buy_object()),
            drop: gate.allows(|rlv| rlv.can_rez()),
            ground_sit: gate.allows(|rlv| rlv.can_ground_sit()),
        }
    }

    /// Nothing held: every family allowed.
    pub const UNRESTRICTED: Self = Self {
        touch: true,
        sit: true,
        stand: true,
        edit: true,
        build: true,
        wear: true,
        delete: true,
        buy: true,
        drop: true,
        ground_sit: true,
    };

    /// Whether the slice whose action string is `action` may act. An action
    /// no restriction reaches (Mute, Derender, Open, Take) is always allowed;
    /// `attach_point` says whether `action` names an attachment point, which
    /// is a wear.
    #[must_use]
    pub fn allows(&self, action: &str, attach_point: bool) -> bool {
        match action {
            "touch" => self.touch,
            "sit-here" => self.sit,
            "stand" => self.stand,
            "edit" => self.edit,
            "build" => self.build,
            "wear" => self.wear,
            "delete" | "return" => self.delete,
            // Paying an object is buying from it (`RlvActions::canPayObject`).
            "buy" | "pay" => self.buy,
            "drop" => self.drop,
            "sit-ground" => self.ground_sit,
            _point if attach_point => self.wear,
            _other => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PieVerdicts;
    use pretty_assertions::assert_eq;

    /// A verdict set with exactly the named family refused.
    fn refusing(family: &str) -> PieVerdicts {
        let mut verdicts = PieVerdicts::UNRESTRICTED;
        match family {
            "touch" => verdicts.touch = false,
            "sit" => verdicts.sit = false,
            "stand" => verdicts.stand = false,
            "edit" => verdicts.edit = false,
            "build" => verdicts.build = false,
            "wear" => verdicts.wear = false,
            "delete" => verdicts.delete = false,
            "drop" => verdicts.drop = false,
            "ground-sit" => verdicts.ground_sit = false,
            _buy => verdicts.buy = false,
        }
        verdicts
    }

    /// Each refused family takes exactly its own slices, and an attachment
    /// point counts as a wear.
    #[test]
    fn each_family_takes_its_own_slices() {
        let cases: &[(&str, &[&str])] = &[
            ("touch", &["touch"]),
            ("sit", &["sit-here"]),
            ("stand", &["stand"]),
            ("edit", &["edit"]),
            ("build", &["build"]),
            ("wear", &["wear"]),
            ("delete", &["delete", "return"]),
            ("buy", &["buy"]),
            ("drop", &["drop"]),
            ("ground-sit", &["sit-ground"]),
        ];
        let all = [
            "touch",
            "sit-here",
            "sit-ground",
            "stand",
            "edit",
            "build",
            "wear",
            "delete",
            "return",
            "buy",
            "drop",
            "take",
            "mute",
            "open",
            "detach",
        ];
        for &(family, slices) in cases {
            let verdicts = refusing(family);
            for action in all {
                assert_eq!(
                    verdicts.allows(action, false),
                    !slices.contains(&action),
                    "{family} refused, {action}"
                );
            }
            assert_eq!(verdicts.allows("attach-skull", true), family != "wear");
        }
    }
}
