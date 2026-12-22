//! The **blocked-object list**'s feed: which attachments an unapproved
//! experience put on the agent.
//!
//! `sl-rlv` holds the list and refuses the commands
//! ([`RlvBlockedObjects`](sl_rlv::RlvBlockedObjects)); this module fills it
//! from what the region says, in the reference's three steps:
//!
//! 1. an `ExperienceEvent` reporting **Attach** names the experience and the
//!    object's *name* — nothing else in the protocol says an experience
//!    attached something;
//! 2. the experience's rating comes from `GetExperienceInfo`, and if the
//!    user's settings do not allow it ([`rlv_experience_policy`]) the name goes
//!    on the list and the attachment report is asked for;
//! 3. the `AttachmentResources` report names the object's id, matched by name
//!    against the temporary attachments, and whatever the object said before
//!    then is `@clear`ed.
//!
//! An entry the report never names is dropped after five minutes, and a
//! blocked attachment that comes off is unblocked by the intake's expiry pass,
//! which already watches objects come and go.
//!
//! Reference (Firestorm, read-only): `RlvHandler::onExperienceEvent`,
//! `onExperienceAttach` and `getAttachmentResourcesCoro` (`rlvhandler.cpp`).

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use sl_client_bevy::{
    Command, ExperienceEventPermission, ExperienceKey, ObjectKey, SlCommand, SlEvent,
    SlSessionEvent,
};
use sl_proto::AttachmentResourcesReport;
use sl_rlv::{RlvExperiencePolicy, RlvState};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_world_api::ObjectState;
use sl_viewer_world_api::rlv::{
    RlvConsoleKind, RlvSession, is_temp_attachment, rlv_experience_policy, rlv_is_enabled,
};
use uuid::Uuid;

/// What the feed keeps between frames.
#[derive(Resource, Debug, Default)]
pub struct RlvExperienceAttachWatch {
    /// Attach reports waiting for their experience's rating, as
    /// `(experience, object name)`, oldest first.
    waiting: Vec<(ExperienceKey, String)>,
    /// The ratings learned, by experience (`sim_access` codes).
    maturities: HashMap<ExperienceKey, i32>,
    /// The experiences asked about and not yet answered.
    asked: HashSet<ExperienceKey>,
}

impl RlvExperienceAttachWatch {
    /// Note that `experience` attached the object named `name`.
    pub fn note_attach(&mut self, experience: ExperienceKey, name: impl Into<String>) {
        self.waiting.push((experience, name.into()));
    }

    /// Note that `experience` is rated `maturity`.
    pub fn note_maturity(&mut self, experience: ExperienceKey, maturity: i32) {
        self.maturities.insert(experience, maturity);
        self.asked.remove(&experience);
    }

    /// Decide every waiting report whose experience's rating is known: one the
    /// policy refuses puts its object's name on `state`'s blocked list as of
    /// `now`. Answers the experiences still to be asked about, each once, and
    /// whether anything was blocked — which is when the attachment report is
    /// owed.
    pub fn settle(
        &mut self,
        state: &mut RlvState,
        policy: &RlvExperiencePolicy,
        now: f64,
    ) -> (Vec<ExperienceKey>, bool) {
        let mut blocked = false;
        let mut ask = Vec::new();
        let Self {
            waiting,
            maturities,
            asked,
        } = self;
        waiting.retain(|(experience, name)| match maturities.get(experience) {
            Some(&maturity) => {
                if !policy.is_allowed(experience.uuid(), maturity) {
                    info!(
                        "rlv: blocking {name:?}, attached by experience {experience} \
                         (rated {maturity}), which may not use RLV"
                    );
                    state
                        .blocked_objects_mut()
                        .add_unresolved(name.clone(), now);
                    blocked = true;
                }
                false
            }
            None => {
                if asked.insert(*experience) {
                    ask.push(*experience);
                }
                true
            }
        });
        (ask, blocked)
    }
}

/// Every scripted attachment `report` lists, as `(id, name)`, in its order.
fn report_attachments(report: &AttachmentResourcesReport) -> impl Iterator<Item = (Uuid, &str)> {
    report
        .attachments
        .iter()
        .flat_map(|location| location.objects.iter())
        .map(|object| (object.id, object.name.as_str()))
}

/// What the viewer knows of the object `id`: `None` when it has not streamed
/// it, otherwise whether it is a temporary attachment.
fn streamed_temp_attachment(objects: Option<&ObjectState>, id: Uuid) -> Option<bool> {
    let objects = objects?;
    let key = ObjectKey::from(id);
    objects
        .objects()
        .values()
        .any(|tracked| tracked.full_key == key)
        .then(|| is_temp_attachment(objects, key))
}

/// Name the blocked object an attachment report matches and `@clear` it.
///
/// Answers whether the state changed.
pub fn resolve_blocked_object(
    session: &mut RlvSession,
    report: &AttachmentResourcesReport,
    objects: Option<&ObjectState>,
) -> bool {
    if !session.state().blocked_objects().has_unresolved() {
        return false;
    }
    let Some(object) = session
        .state_mut()
        .blocked_objects_mut()
        .resolve(report_attachments(report), |id| {
            streamed_temp_attachment(objects, id)
        })
    else {
        return false;
    };
    info!("rlv: clearing restrictions from blocked object {object}");
    session.state_mut().clear(object, None);
    session.log(
        RlvConsoleKind::Info,
        format!("{object}: blocked, attached by an experience that may not use RLV"),
    );
    session.bump();
    true
}

/// Feed the blocked-object list from the experience reports, the experience
/// ratings and the attachment report, and drop the entries that waited too
/// long.
pub(crate) fn watch_experience_attachments(
    time: Res<Time>,
    settings: Option<Res<ViewerSettings>>,
    objects: Option<Res<ObjectState>>,
    mut events: MessageReader<SlEvent>,
    mut watch: ResMut<RlvExperienceAttachWatch>,
    mut session: ResMut<RlvSession>,
    mut commands: MessageWriter<SlCommand>,
) {
    let enabled = rlv_is_enabled(settings.as_deref());
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::ExperienceEvent(report)
                if enabled && report.permission == Some(ExperienceEventPermission::Attach) =>
            {
                watch.note_attach(report.experience_id, report.object_name.clone());
            }
            SlSessionEvent::ExperienceInfo(infos) => {
                for info in infos {
                    watch.note_maturity(info.public_id, info.maturity);
                }
            }
            SlSessionEvent::AttachmentResources(report) if enabled => {
                resolve_blocked_object(&mut session, report, objects.as_deref());
            }
            _ => {}
        }
    }
    if !enabled {
        return;
    }
    let now = time.elapsed_secs_f64();
    let policy = rlv_experience_policy(settings.as_deref());
    let (ask, blocked) = watch.settle(session.state_mut(), &policy, now);
    if !ask.is_empty() {
        commands.write(SlCommand(Command::RequestExperienceInfo {
            experience_ids: ask,
        }));
    }
    if blocked {
        session.bump();
        commands.write(SlCommand(Command::RequestAttachmentResources));
    }
    if session.state().blocked_objects().has_unresolved() {
        session.state_mut().blocked_objects_mut().expire(now);
    }
}

#[cfg(test)]
mod tests;
