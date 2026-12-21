//! The gate's **receive half**: what a held restriction lets *in*.
//!
//! The send side asks the façade before the viewer writes a command; this half
//! asks it before the viewer shows something the grid sent. Chat and instant
//! messages arrive whether or not a restriction wants them, so every surface
//! that shows one — the chat overlay, the Nearby transcript, an IM tab, an
//! offer card, a permission card — asks here first, and they all get the one
//! answer [`sl_rlv::RlvActions`]' receive half gives.
//!
//! As on the send side, a viewer with nothing held answers at once without
//! building a world view: everything is shown, nothing is accepted on the
//! user's behalf, and the configured away timeout stands.
//!
//! Reference (Firestorm, read-only): `llviewermessage.cpp:2982-3020` (the
//! incoming-chat filter), `llimprocessing.cpp:1167` (a censored IM),
//! `:1972-2100` (teleport offers and requests), `llimview.cpp:5068` (group and
//! conference invitations), `llviewermessage.cpp:7573` and `rlvcommon.cpp:619`
//! (script permissions), `llappviewer.cpp:540` and `llagent.cpp:3265`
//! (`@allowidle`).

use std::borrow::Cow;

use sl_client_bevy::{AgentKey, ChatMessage, ChatSource, ChatType, ObjectKey, Uuid};
use sl_rlv::{RlvBehaviour, RlvObject, RlvScriptPermission};

/// The receive-side vocabulary, re-exported beside the send side's so a
/// receive path needs this seam and not the language crate behind it.
pub use sl_rlv::{
    ALLOWIDLE_AWAY_TIMEOUT_SECONDS, RlvImDecision, RlvIncomingChat, RlvPermissionVerdict,
    RlvSessionKind,
};

use super::{RlvGate, RlvNotice};
use crate::rlv::rlv_string;

/// `PERMISSION_TAKE_CONTROLS`, the bit [`RlvScriptPermission::TakeControls`]
/// is.
const TAKE_CONTROLS: i32 = sl_client_bevy::ScriptPermissions::TAKE_CONTROLS;

/// `PERMISSION_ATTACH`.
const ATTACH: i32 = sl_client_bevy::ScriptPermissions::ATTACH;

/// `PERMISSION_TELEPORT`.
const TELEPORT: i32 = sl_client_bevy::ScriptPermissions::TELEPORT;

/// The three permissions RLV has an opinion about, with their bits, in the
/// order the reference filters them (`RlvUtil::filterScriptQuestions` checks
/// attach before teleport, so a refused teleport's notice is the one kept).
const RLV_PERMISSIONS: [(RlvScriptPermission, i32); 3] = [
    (RlvScriptPermission::Attach, ATTACH),
    (RlvScriptPermission::Teleport, TELEPORT),
    (RlvScriptPermission::TakeControls, TAKE_CONTROLS),
];

/// Whether `name` is a Linden account — the one sender the reference never
/// censors, so that a restriction cannot cut the user off from support. Like
/// the reference's `LLMuteList::isLinden`, it tests the **last** name, so a
/// resident merely *called* "Linden Something" is not exempt.
#[must_use]
pub fn is_linden_name(name: &str) -> bool {
    name.rsplit(' ')
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("Linden"))
}

/// What becomes of a script's permission request once RLV has had its say —
/// [`RlvGate::script_permissions`]' answer, the reference's
/// `filterScriptQuestions` plus `@acceptpermission`.
///
/// The card, if one is shown, still lists everything the script asked for, as
/// the reference's does (its lines are built before the filter runs); what
/// changes is what a yes grants and whether the card is shown at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlvPermissionPlan {
    /// The permission bits a yes grants: everything asked but what RLV
    /// refused.
    pub grant: i32,
    /// Whether nothing is left to ask, so the request is answered yes at once
    /// and no card is shown. Only ever for a request that is neither a money
    /// caution nor an experience's, as in the reference.
    pub answered: bool,
    /// The notice a yes raises, naming the permission RLV refused — the
    /// reference keeps the last of the two it checks, so teleport wins over
    /// attach.
    pub refused: Option<RlvNotice>,
    /// Whether the answer is reported in nearby chat whatever it grants, as
    /// for a money caution: `@acceptpermission` is held and the object is
    /// somebody else's (the reference's `rlv_notify` payload flag).
    pub notify: bool,
}

impl RlvPermissionPlan {
    /// The plan of a request RLV does not touch: ask the user, and grant what
    /// they agree to.
    #[must_use]
    pub const fn unchanged(asked: i32) -> Self {
        Self {
            grant: asked,
            answered: false,
            refused: None,
            notify: false,
        }
    }
}

/// Which side of a script's permission request the plan is for — whether
/// anything can be granted without asking at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlvPermissionAsk {
    /// An ordinary request: what RLV grants is granted, and a request with
    /// nothing left to ask is answered at once.
    Ordinary,
    /// A request the user must see whatever RLV grants — a money caution, or
    /// one made under an experience. RLV still refuses what it refuses.
    MustAsk,
}

#[expect(
    clippy::multiple_inherent_impl,
    reason = "the receive half owns its `impl RlvGate` block, apart from the send half's"
)]
impl RlvGate<'_, '_> {
    /// What becomes of one line of incoming local chat
    /// (`llviewermessage.cpp:2982`): shown, replaced (the ellipsis, or what the
    /// chat filter left), or hidden. Every surface that shows nearby chat asks
    /// this one question, so the overlay and the transcript cannot disagree.
    #[must_use]
    pub fn incoming_chat(&self, message: &ChatMessage) -> RlvIncomingChat {
        if self.is_unrestricted() {
            return RlvIncomingChat::Show;
        }
        let kind = match message.chat_type {
            ChatType::Owner => sl_rlv::RlvChatKind::OwnerSay,
            ChatType::Direct => sl_rlv::RlvChatKind::Direct,
            ChatType::StartTyping | ChatType::StopTyping => sl_rlv::RlvChatKind::Typing,
            _said => sl_rlv::RlvChatKind::Nearby,
        };
        let own = self
            .view
            .identity
            .as_ref()
            .and_then(|identity| identity.agent_id);
        let (sender, source) = match message.source {
            ChatSource::Agent(agent) if Some(agent) == own => {
                (agent.uuid(), sl_rlv::RlvChatSource::OwnAgent)
            }
            ChatSource::Agent(agent) => (agent.uuid(), sl_rlv::RlvChatSource::Agent),
            ChatSource::Object(object) => (object.uuid(), self.object_chat_source(object)),
            // The viewer's and the region's own words, which no restriction
            // gags, and a source type nobody knows.
            ChatSource::System | ChatSource::Unknown { .. } => return RlvIncomingChat::Show,
        };
        self.ask(|rlv| rlv.incoming_chat(sender, source, kind, &message.message))
            .unwrap_or(RlvIncomingChat::Show)
    }

    /// [`incoming_chat`](Self::incoming_chat) as the line to show: `message`
    /// itself, a copy carrying what the filter left in its place, or `None`
    /// when nothing is to be shown.
    #[must_use]
    pub fn heard_chat<'message>(
        &self,
        message: &'message ChatMessage,
    ) -> Option<Cow<'message, ChatMessage>> {
        match self.incoming_chat(message) {
            RlvIncomingChat::Show => Some(Cow::Borrowed(message)),
            RlvIncomingChat::Replace(text) => Some(Cow::Owned(ChatMessage {
                message: text,
                ..message.clone()
            })),
            // Hidden — and a decision this gate does not know, which is not
            // one to guess at by showing what may be forbidden.
            _hide => None,
        }
    }

    /// Who an object speaking is, as the chat filter reads it: whether the
    /// agent owns it and whether it is worn. An object the mirror does not
    /// hold — not rezzed yet, or somebody else's HUD — is neither, as the
    /// reference's null `LLViewerObject*` is.
    fn object_chat_source(&self, object: ObjectKey) -> sl_rlv::RlvChatSource {
        self.view.object_by_key(object).map_or_else(
            sl_rlv::RlvChatSource::unknown_object,
            |object| sl_rlv::RlvChatSource::Object {
                owned_by_agent: object.is_owned_by_agent(),
                is_attachment: object.kind.is_attachment(),
            },
        )
    }

    /// Whether an IM from `sender` — an avatar, or a group by its id — may be
    /// read (`@recvim`, `@recvimfrom`, `RlvActions::canReceiveIM`). Also what
    /// stops the viewer's own canned replies from answering a sender whose
    /// words the user cannot read.
    #[must_use]
    pub fn allows_receive_im(&self, sender: Uuid) -> bool {
        self.allows(|rlv| rlv.can_receive_im(sender))
    }

    /// What becomes of one incoming one-to-one IM
    /// (`llimprocessing.cpp:1167`): shown, or censored with the
    /// [`blocked_recvim`](Self::blocked_recvim) text and the sender told
    /// [`blocked_recvim_remote`](Self::blocked_recvim_remote).
    ///
    /// An IM stored while the agent was away, and one from a Linden, are never
    /// censored.
    #[must_use]
    pub fn incoming_im(&self, sender: AgentKey, sender_name: &str, offline: bool) -> RlvImDecision {
        self.ask(|rlv| rlv.incoming_im(sender.uuid(), offline, is_linden_name(sender_name)))
            .unwrap_or(RlvImDecision::Show)
    }

    /// What becomes of an invitation to a group chat or a conference
    /// (`llimview.cpp:5068`): a group's is declined unless the group is
    /// excepted, a conference's is censored unless its inviter is.
    #[must_use]
    pub fn incoming_session_invite(
        &self,
        session: Uuid,
        sender: AgentKey,
        kind: RlvSessionKind,
    ) -> RlvImDecision {
        self.ask(|rlv| rlv.incoming_session_invite(session, sender.uuid(), kind))
            .unwrap_or(RlvImDecision::Show)
    }

    /// The text a censored incoming IM is shown with — the user's
    /// `blocked_recvim` string.
    #[must_use]
    pub fn blocked_recvim(&self) -> String {
        self.mirror_string(|mirror| &mirror.blocked_recvim, "blocked_recvim")
    }

    /// What the sender of a censored IM is told — the user's
    /// `blocked_recvim_remote` string.
    #[must_use]
    pub fn blocked_recvim_remote(&self) -> String {
        self.mirror_string(
            |mirror| &mirror.blocked_recvim_remote,
            "blocked_recvim_remote",
        )
    }

    /// What the sender of a refused teleport offer or request is told — the
    /// user's `blocked_tplurerequest_remote` string.
    #[must_use]
    pub fn blocked_tplurerequest_remote(&self) -> String {
        self.mirror_string(
            |mirror| &mirror.blocked_tplurerequest_remote,
            "blocked_tplurerequest_remote",
        )
    }

    /// One response string as the mirror last copied it, or its default.
    fn mirror_string(
        &self,
        field: impl FnOnce(&super::RlvViewerMirror) -> &String,
        key: &str,
    ) -> String {
        self.view
            .mirror
            .as_deref()
            .map_or_else(|| rlv_string(None, key), |mirror| field(mirror).clone())
    }

    /// Whether a teleport offer from `sender` is accepted without asking
    /// (`@accepttp`), over Do Not Disturb and the auto-reject modes alike.
    #[must_use]
    pub fn auto_accepts_teleport_offer(&self, sender: AgentKey) -> bool {
        self.ask(|rlv| rlv.auto_accept_teleport_offer(sender.uuid()))
            .unwrap_or(false)
    }

    /// Whether a teleport request from `requester` is answered with an offer
    /// without asking (`@accepttprequest`).
    #[must_use]
    pub fn auto_accepts_teleport_request(&self, requester: AgentKey) -> bool {
        self.ask(|rlv| rlv.auto_accept_teleport_request(requester.uuid()))
            .unwrap_or(false)
    }

    /// Whether a teleport offer from `sender` may be accepted at all
    /// (`@tplure`, `RlvActions::canAcceptTpOffer`). One that may not is
    /// refused before it reaches the user, and its sender told so.
    #[must_use]
    pub fn allows_teleport_offer(&self, sender: AgentKey) -> bool {
        self.allows(|rlv| rlv.can_accept_teleport_offer(sender.uuid()))
    }

    /// Whether a teleport request from `requester` may be answered at all
    /// (`@tprequest`, `RlvActions::canAcceptTpRequest`).
    #[must_use]
    pub fn allows_teleport_request(&self, requester: AgentKey) -> bool {
        self.allows(|rlv| rlv.can_accept_teleport_request(requester.uuid()))
    }

    /// Whether the words of a teleport offer or request from `sender` are
    /// hidden: when the user may not read `sender`'s IMs, or may not know
    /// where they are (`@showloc`), which an offer's text often gives away
    /// (`llimprocessing.cpp:2094`).
    #[must_use]
    pub fn hides_teleport_message(&self, sender: AgentKey) -> bool {
        self.hides_location() || !self.allows_receive_im(sender.uuid())
    }

    /// Whether the user may not know where they are (`@showloc`), so a
    /// region's name and a position in it are hidden wherever the viewer would
    /// otherwise print them.
    #[must_use]
    pub fn hides_location(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.state().has_behaviour(RlvBehaviour::Showloc))
    }

    /// What becomes of a script's permission request (`ScriptQuestion`) for the
    /// object `task`, asking for `asked`.
    ///
    /// RLV refuses `PERMISSION_ATTACH` while no new attachment may be worn and
    /// `PERMISSION_TELEPORT` under `@tploc`, because either would walk around
    /// the restriction. `@acceptpermission` then grants taking controls, and
    /// attaching for a rezzed object the agent owns, without asking — but only
    /// for an object the viewer can see, as the reference grants nothing for
    /// one it cannot. A refusal's notice names the object as `object_name`.
    #[must_use]
    pub fn script_permissions(
        &self,
        task: ObjectKey,
        object_name: &str,
        asked: i32,
        ask: RlvPermissionAsk,
    ) -> RlvPermissionPlan {
        let object = self.view.object_by_key(task);
        let Some((verdicts, notify)) = self.ask(|rlv| {
            // The reference finds the object or says nothing.
            let notify = object
                .as_ref()
                .is_some_and(|object| rlv.notify_script_permission(object));
            let verdicts = RLV_PERMISSIONS.map(|(permission, bit)| {
                let verdict = if asked & bit == 0 {
                    RlvPermissionVerdict::Ask
                } else if let Some(object) = &object {
                    rlv.script_permission(permission, object)
                } else {
                    // An object the viewer cannot see is never granted
                    // anything; only the refusals apply.
                    let stranger = RlvObject::world(task.uuid(), [0.0; 3]);
                    match rlv.script_permission(permission, &stranger) {
                        RlvPermissionVerdict::Refuse => RlvPermissionVerdict::Refuse,
                        _ask_or_grant => RlvPermissionVerdict::Ask,
                    }
                };
                (permission, bit, verdict)
            });
            (verdicts, notify)
        }) else {
            return RlvPermissionPlan::unchanged(asked);
        };
        let mut plan = RlvPermissionPlan::unchanged(asked);
        let mut questions = asked;
        for (permission, bit, verdict) in verdicts {
            match verdict {
                RlvPermissionVerdict::Refuse => {
                    plan.grant &= !bit;
                    questions &= !bit;
                    let object = object_name.to_owned();
                    plan.refused = Some(match permission {
                        RlvScriptPermission::Teleport => RlvNotice::PermissionTeleport { object },
                        _attach => RlvNotice::PermissionAttach { object },
                    });
                }
                RlvPermissionVerdict::Grant => questions &= !bit,
                _ask => {}
            }
        }
        plan.answered = ask == RlvPermissionAsk::Ordinary && questions == 0;
        // The reference flags it only while something is left after the
        // refusals.
        plan.notify = notify && plan.grant != 0;
        plan
    }

    /// How many seconds the agent may idle before it goes Away, given the
    /// configured `AFKTimeout` — half an hour under `@allowidle`, whatever
    /// the user set, as the reference's `idle_afk_check` enforces.
    #[must_use]
    pub fn away_timeout_seconds(&self, configured: u32) -> u32 {
        self.ask(|rlv| rlv.away_timeout_seconds(configured))
            .unwrap_or(configured)
    }

    /// Whether the away animation stopping clears Away
    /// (`LLAgent::onAnimStop`) — not under `@allowidle`, where whatever else
    /// animates the agent may have stopped it.
    #[must_use]
    pub fn clears_away_on_animation_stop(&self) -> bool {
        self.allows(|rlv| rlv.clears_away_on_animation_stop())
    }
}

#[cfg(test)]
mod tests;
