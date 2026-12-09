//! Group chat and ad-hoc conferences: who is in a session, what a line, a
//! start, an answer and a departure bring whom, and what a session's history
//! holds — kept by the grid (a `ChatSessions` store on its `GridCore`),
//! acted on by a responder (`run_chat_session_responder`) on each session and
//! by the `ChatSessionRequest` capability
//! ([`CapsDispatch::ChatSession`](sl_proto::CapsDispatch::ChatSession)).
//!
//! What each live grid tells whom was measured by the `group-chat`
//! conformance case on aditi and the local OpenSim (2026-10-15, Second Life
//! again 2026-12-03, `book/src/gridspec/chat.md` § Group and conference
//! sessions), and every divergence is a field of [`ChatPolicy`]
//! ([`GroupsPolicy::chat`](crate::GroupsPolicy::chat)):
//!
//! | | Second Life | OpenSim |
//! | --- | --- | --- |
//! | a line | `from_group` clear, no region, place zero, estate 0, the time, the sender's name, the session's name as the bucket | `from_group` set, the sender's region, the place and name the viewer wrote, estate 1, the time, the group's name as the bucket where the viewer's was empty |
//! | a line without a bucket | refused, "generic" | passed on |
//! | a start | with voice; a roster of the group's members online that have not left the session, its owners moderators, to the starter on joining | without voice; the starter alone entered, at every start |
//! | a member not in the session | invited by each line until it answers | invited by the first line and entered in a roster, plainly sent every line after |
//! | a non-member | its start refused "unverified", its lines "generic" | taken, and its lines passed to every member |
//! | the founder, in the login it founded the group in | its start refused "unverified" until it logs in again | taken |
//! | a member that joined the group during its present login | taken, but left out of the rosters and not invited by a line until it opens the session itself | invited as any member |
//! | an accept of a session joined already | refused `500` | no capability |
//! | moderation | `mute update`: the moderated agent's lines refused | no capability |
//! | a leave, a decline, a logout | the agent is out: sent nothing more, not invited again, and a lone speaker told so | nothing changes, but a new session of the avatar forgets every session it was in |
//! | the history | the live session's lines over `fetch history`, forgotten once everybody has left; a conference's refused `403` | no capability |
//! | reading the history often | five reads of an agent's answered in about six minutes, and every read empty for five minutes after a sixth ([`HistoryReads`]) | no capability |
//! | a conference | started over `start conference` under an id the grid gives, named for its starter, its invitees invited by each line, told who invited them on accepting | none: a line comes back to its sender alone, as a group line under the id the viewer minted |
//!
//! Not modelled: voice in a session, and the roster pushes Second Life sends
//! others on some days and not on others (on a moderation, a start, a
//! decline, a leave or an invitation; held as anything by the census).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sl_proto::{
    ChatSessionAgentUpdate, ChatSessionAnswer, ChatSessionAsk, ChatSessionKind, Event, ImDialog,
    ImSessionId, InstantMessage, InviteChannel, ServerEvent, ServerHistoryMessage,
    SessionTransition,
};
use sl_types::key::{AgentKey, GroupKey};
use sl_types::map::RegionCoordinates;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::driver::SharedSim;
use crate::runtime::GridCore;
use crate::social::{tell, warn_on};

/// What Second Life tells a speaker nobody else is in the session to hear.
pub const LONE_SPEAKER_TEXT: &str = "You are the only participant in this IM session. Your message is not being broadcast at this time.";

/// What Second Life refuses a line with, and a start.
const REFUSED_LINE: &str = "generic";

/// What Second Life refuses a non-member's start with.
const REFUSED_START: &str = "unverified";

/// What Second Life refuses a conference's history with (`403`).
const NO_HISTORY: &str = "You cannot join chat";

/// The estate OpenSim states a session line and an invitation from.
const OPENSIM_ESTATE: u32 = 1;

/// How a session line is stated ([`ChatPolicy::lines`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLines {
    /// From the sender's own name, `from_group` clear, no region, place zero,
    /// estate 0, the time now, the session's name as the bucket: Second
    /// Life.
    Rewritten,
    /// From the name and place the viewer wrote, `from_group` set, the
    /// sender's region, estate 1, the time now, the viewer's bucket — the
    /// group's name where it was empty or one zero byte: OpenSim's groups
    /// module (`SendMessageToGroup`).
    GroupModule,
}

/// Whom a start enters in the roster it pushes ([`ChatPolicy::start_roster`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRoster {
    /// The group's members online, its owners moderators, pushed to the
    /// starter when it joins: Second Life.
    MembersOnJoining,
    /// The starter alone, at every start: OpenSim.
    Starter,
}

/// How a grid runs group chat and conferences
/// ([`GroupsPolicy::chat`](crate::GroupsPolicy::chat)).
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one measured divergence between the two grids"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatPolicy {
    /// How a line is stated.
    pub lines: SessionLines,
    /// Whether a session has voice: its start reply and the roster's voice
    /// flags.
    pub voice: bool,
    /// Whom a start enters in its roster.
    pub start_roster: StartRoster,
    /// Whether an invitation comes with a roster entering the invitee, and
    /// admits it, so that the next line is sent it plainly.
    pub invitation_admits: bool,
    /// Whether a line without a bucket is refused.
    pub refuses_empty_bucket: bool,
    /// Whether a group's session is its members' alone: a non-member's start
    /// and lines refused.
    pub members_only: bool,
    /// Whether a leave, a decline and a logout take the agent out of a
    /// session, and a speaker left alone in one is told so.
    pub leaving_ends_lines: bool,
    /// Whether there are ad-hoc conferences, and moderation and a history.
    pub conferences: bool,
    /// Whether a new session of an avatar forgets the sessions it was in
    /// (OpenSim's `ResetAgentGroupChatSessions`, at every new client).
    pub forgets_at_new_session: bool,
    /// Whether the founder of a group refuses its start while it is in the
    /// login it founded the group in: refused, as a non-member's is, until
    /// it logs in again. A member that joined during its login is taken.
    pub founder_waits_for_login: bool,
    /// Whether a member that joined the group during its present login is
    /// left out of the session's rosters and not invited by a line until it
    /// opens the session itself.
    pub fresh_members_unlisted: bool,
    /// Whether an accept of a session the agent has joined already is
    /// refused (`500`).
    pub second_accept_refused: bool,
    /// Whether an accept by an agent that left or declined the session, and
    /// was not invited to it again since, is refused (`404`) and leaves it
    /// out.
    pub left_accept_refused: bool,
    /// Whether a group's session that everybody has left forgets its
    /// history, so that it is opened again with none.
    pub deserted_forgets_history: bool,
    /// How often an agent may read a history before the reads come back
    /// empty; `None` for as often as it likes.
    pub history_reads: Option<HistoryReads>,
}

/// How often an agent may read a session's history: the reads of any one
/// session count together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryReads {
    /// How many reads answer within [`Self::window`].
    pub reads: usize,
    /// The window the reads are counted in, ending at the read.
    pub window: Duration,
    /// How long every read is answered empty once one more was asked for:
    /// counted from that read, and not lengthened by those it answers; a
    /// read after it is counted again, and refused again while
    /// [`Self::reads`] answered reads still lie within [`Self::window`].
    pub penalty: Duration,
}

impl HistoryReads {
    /// Second Life's, as four aditi probes put it (2026-12-09): five in any
    /// six minutes, and five minutes of empty answers after a sixth. Every
    /// read of the probes fits a window from 324 s to 371 s, and a penalty of
    /// 300 s; six minutes is the middle of that range.
    pub const SECOND_LIFE: Self = Self {
        reads: 5,
        window: Duration::from_secs(360),
        penalty: Duration::from_secs(300),
    };
}

/// An agent's reads of histories, as [`HistoryReads`] counts them.
#[derive(Debug, Default)]
struct ReadsOf {
    /// When each read that answered was made, oldest first.
    answered: VecDeque<Instant>,
    /// Until when every read is answered empty.
    empty_until: Option<Instant>,
}

impl ReadsOf {
    /// Whether a read at `now` is answered, counting it if it is.
    fn take(&mut self, limit: HistoryReads, now: Instant) -> bool {
        if self.empty_until.is_some_and(|until| now < until) {
            return false;
        }
        self.empty_until = None;
        while self
            .answered
            .front()
            .is_some_and(|at| now.saturating_duration_since(*at) >= limit.window)
        {
            self.answered.pop_front();
        }
        if self.answered.len() >= limit.reads {
            // An instant a penalty past the clock's end has no empty
            // answers to give; no clock reaches it.
            self.empty_until = now.checked_add(limit.penalty);
            return false;
        }
        self.answered.push_back(now);
        true
    }
}

impl ChatPolicy {
    /// Second Life's.
    #[must_use]
    pub const fn second_life() -> Self {
        Self {
            lines: SessionLines::Rewritten,
            voice: true,
            start_roster: StartRoster::MembersOnJoining,
            invitation_admits: false,
            refuses_empty_bucket: true,
            members_only: true,
            leaving_ends_lines: true,
            conferences: true,
            forgets_at_new_session: false,
            founder_waits_for_login: true,
            fresh_members_unlisted: true,
            second_accept_refused: true,
            left_accept_refused: true,
            deserted_forgets_history: true,
            history_reads: Some(HistoryReads::SECOND_LIFE),
        }
    }

    /// OpenSim's.
    #[must_use]
    pub const fn opensim() -> Self {
        Self {
            lines: SessionLines::GroupModule,
            voice: false,
            start_roster: StartRoster::Starter,
            invitation_admits: true,
            refuses_empty_bucket: false,
            members_only: false,
            leaving_ends_lines: false,
            conferences: false,
            forgets_at_new_session: true,
            founder_waits_for_login: false,
            fresh_members_unlisted: false,
            second_accept_refused: false,
            left_accept_refused: false,
            deserted_forgets_history: false,
            history_reads: None,
        }
    }
}

/// Where an agent stands in a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// In it.
    Joined,
    /// Invited by the agent named, and not yet answered.
    Invited(AgentKey),
    /// Out of it, by a leave or a decline: sent nothing, and not invited by a
    /// line.
    Left,
}

/// One session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Session {
    /// The group whose session it is; `None` for a conference.
    group: Option<GroupKey>,
    /// Its name: the group's, or the conference's.
    name: String,
    /// Where each agent stands.
    standing: BTreeMap<AgentKey, Standing>,
    /// Whose text a moderator took away.
    muted: BTreeSet<AgentKey>,
    /// The lines passed on, oldest first.
    history: Vec<ServerHistoryMessage>,
}

impl Session {
    /// Whether `agent` is in the session or invited to it.
    fn takes_part(&self, agent: AgentKey) -> bool {
        matches!(
            self.standing.get(&agent),
            Some(Standing::Joined | Standing::Invited(_))
        )
    }

    /// Whether `agent` is in the session.
    fn has_joined(&self, agent: AgentKey) -> bool {
        self.standing.get(&agent) == Some(&Standing::Joined)
    }

    /// The session's name as a bucket: its bytes and a terminator.
    fn name_bucket(&self) -> Vec<u8> {
        let mut bucket = self.name.clone().into_bytes();
        bucket.push(0);
        bucket
    }
}

/// A group as a session needs it: its id, name and members, each with
/// whether it holds the Owners role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupInfo {
    /// The group.
    pub(crate) id: GroupKey,
    /// Its name.
    pub(crate) name: String,
    /// Its members, and whether each owns it.
    pub(crate) members: BTreeMap<AgentKey, bool>,
    /// The members that joined it during their present login.
    pub(crate) joined_this_login: BTreeSet<AgentKey>,
    /// Its founder, where it founded the group during its present login.
    pub(crate) founded_this_login: Option<AgentKey>,
}

impl GroupInfo {
    /// Whether `agent` is a member.
    fn has(&self, agent: AgentKey) -> bool {
        self.members.contains_key(&agent)
    }

    /// Whether `agent` owns the group, which makes it a moderator.
    fn owned_by(&self, agent: AgentKey) -> bool {
        self.members.get(&agent).copied().unwrap_or(false)
    }
}

/// Who says a line, and what the viewer wrote of itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Speaker {
    /// The agent.
    pub(crate) agent: AgentKey,
    /// Its legacy name.
    pub(crate) name: String,
    /// The name the viewer wrote.
    pub(crate) written_name: String,
    /// Its region's id.
    pub(crate) region_id: Uuid,
    /// The place the viewer wrote.
    pub(crate) written_position: RegionCoordinates,
}

/// What the grid tells one avatar.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Told {
    /// A line, or a notice the grid says itself, over UDP.
    Line(Box<InstantMessage>),
    /// An invitation carrying a line (`ChatterBoxInvitation`).
    Invitation(Box<Event>),
    /// A roster (`ChatterBoxSessionAgentListUpdates`) of the session.
    Roster(Uuid, Vec<ChatSessionAgentUpdate>),
    /// A start reply (`ChatterBoxSessionStartReply`).
    Started(Box<Event>),
    /// A line refused (`ChatterBoxSessionEventReply`).
    Refused(Uuid),
}

/// One avatar, and what it is told.
pub(crate) type Telling = (AgentKey, Told);

/// The world a decision is taken in: the policy, the time, who is online.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scene<'a> {
    /// How the grid runs sessions.
    pub(crate) policy: ChatPolicy,
    /// The grid's UNIX seconds.
    pub(crate) stamp: u32,
    /// The avatars logged in.
    pub(crate) online: &'a BTreeSet<AgentKey>,
    /// The name the grid signs what it says itself with.
    pub(crate) signature: &'a str,
}

/// The origin, the place a line the grid states from nowhere is.
const fn nowhere() -> RegionCoordinates {
    RegionCoordinates::new(0.0, 0.0, 0.0)
}

/// The grid's sessions, by id: a group's is the group's id.
#[derive(Debug, Default)]
pub(crate) struct ChatSessions {
    /// Every session.
    sessions: HashMap<Uuid, Session>,
    /// Each agent's reads of histories.
    history_reads: HashMap<AgentKey, ReadsOf>,
}

impl ChatSessions {
    /// The session of `group`, opened where there is none.
    fn group_session(&mut self, group: &GroupInfo) -> &mut Session {
        self.sessions
            .entry(group.id.uuid())
            .or_insert_with(|| Session {
                group: Some(group.id),
                name: group.name.clone(),
                standing: BTreeMap::new(),
                muted: BTreeSet::new(),
                history: Vec::new(),
            })
    }

    /// The roster of `session_id` as Second Life states it: every member of
    /// the group online, or everybody in the conference or invited to it,
    /// each entered, with voice where the session has it, a group's owners
    /// moderators, and whether its text is taken away for each who joined
    /// and moderates nothing. OpenSim enters the agent alone
    /// ([`Self::entry_alone`]).
    fn roster(
        &self,
        scene: Scene<'_>,
        session_id: Uuid,
        group: Option<&GroupInfo>,
    ) -> Vec<ChatSessionAgentUpdate> {
        let Some(session) = self.sessions.get(&session_id) else {
            return Vec::new();
        };
        let listed: Vec<AgentKey> = match group {
            Some(group) => group
                .members
                .keys()
                .copied()
                .filter(|agent| {
                    scene.online.contains(agent)
                        && session.standing.get(agent) != Some(&Standing::Left)
                        && !Self::unlisted(scene, session, group, *agent)
                })
                .collect(),
            None => session
                .standing
                .keys()
                .copied()
                .filter(|agent| session.takes_part(*agent) && scene.online.contains(agent))
                .collect(),
        };
        listed
            .into_iter()
            .map(|agent| {
                let moderator = group.is_some_and(|group| group.owned_by(agent));
                ChatSessionAgentUpdate {
                    agent,
                    transition: Some(SessionTransition::Enter),
                    can_voice_chat: Some(scene.policy.voice),
                    is_moderator: Some(moderator),
                    text_muted: (session.has_joined(agent) && !moderator)
                        .then(|| session.muted.contains(&agent)),
                    voice_muted: None,
                    legacy: false,
                }
            })
            .collect()
    }

    /// Whether `agent`, a member of `group`, is left out of `session`: one
    /// that joined during its present login and has not joined the session,
    /// where the grid leaves such a member out.
    fn unlisted(scene: Scene<'_>, session: &Session, group: &GroupInfo, agent: AgentKey) -> bool {
        scene.policy.fresh_members_unlisted
            && group.joined_this_login.contains(&agent)
            && !session.takes_part(agent)
    }

    /// The one entry OpenSim's roster has: `agent` entered, without voice,
    /// no moderator, its text its own.
    fn entry_alone(scene: Scene<'_>, agent: AgentKey) -> Vec<ChatSessionAgentUpdate> {
        vec![ChatSessionAgentUpdate {
            agent,
            transition: Some(SessionTransition::Enter),
            can_voice_chat: Some(scene.policy.voice),
            is_moderator: Some(false),
            text_muted: Some(false),
            voice_muted: None,
            legacy: false,
        }]
    }

    /// `who` opens the session of `group_id` (`IM_SESSION_GROUP_START`);
    /// `group` is the group, where there is one.
    pub(crate) fn start_group(
        &mut self,
        scene: Scene<'_>,
        who: AgentKey,
        group_id: GroupKey,
        group: Option<&GroupInfo>,
    ) -> Vec<Telling> {
        let session_id = ImSessionId::from(group_id.uuid());
        let refused = || {
            vec![(
                who,
                Told::Started(Box::new(Event::ChatSessionStarted {
                    temp_session_id: session_id,
                    session_id,
                    success: false,
                    session_name: String::new(),
                    voice_enabled: false,
                    error: REFUSED_START.to_owned(),
                })),
            )]
        };
        let Some(group) = group else {
            // OpenSim answers a start of no group with nothing at all.
            return if scene.policy.members_only {
                refused()
            } else {
                Vec::new()
            };
        };
        if scene.policy.members_only && !group.has(who) {
            return refused();
        }
        if scene.policy.founder_waits_for_login && group.founded_this_login == Some(who) {
            return refused();
        }
        let session = self.group_session(group);
        let joining = !session.has_joined(who);
        session.standing.insert(who, Standing::Joined);
        let name = session.name.clone();
        let mut told = Vec::new();
        match scene.policy.start_roster {
            StartRoster::MembersOnJoining if joining => told.push((
                who,
                Told::Roster(
                    group_id.uuid(),
                    self.roster(scene, group_id.uuid(), Some(group)),
                ),
            )),
            StartRoster::MembersOnJoining => {}
            StartRoster::Starter => told.push((
                who,
                Told::Roster(group_id.uuid(), Self::entry_alone(scene, who)),
            )),
        }
        told.push((
            who,
            Told::Started(Box::new(Event::ChatSessionStarted {
                temp_session_id: session_id,
                session_id,
                success: true,
                session_name: name,
                voice_enabled: scene.policy.voice,
                error: String::new(),
            })),
        ));
        told
    }

    /// `speaker` says `text` into `session_id` with `bucket`; `group` is the
    /// group of that id, where there is one.
    pub(crate) fn line(
        &mut self,
        scene: Scene<'_>,
        speaker: &Speaker,
        session_id: Uuid,
        (text, bucket): (&str, &[u8]),
        group: Option<&GroupInfo>,
    ) -> Vec<Telling> {
        let policy = scene.policy;
        let who = speaker.agent;
        let refused = vec![(who, Told::Refused(session_id))];
        if policy.refuses_empty_bucket && bucket.is_empty() {
            return refused;
        }
        if policy.members_only && group.is_some_and(|group| !group.has(who)) {
            return refused;
        }
        let session = match group {
            Some(group) => self.group_session(group),
            None => match self.sessions.get_mut(&session_id) {
                Some(session) if !policy.members_only || session.takes_part(who) => session,
                Some(_) => return refused,
                // OpenSim takes any id for a group's and sends the line back
                // to its sender alone; Second Life knows no such session.
                None if policy.conferences => return refused,
                None => self.sessions.entry(session_id).or_insert_with(|| Session {
                    group: None,
                    name: String::new(),
                    standing: BTreeMap::new(),
                    muted: BTreeSet::new(),
                    history: Vec::new(),
                }),
            },
        };
        if session.muted.contains(&who) {
            return refused;
        }
        session.standing.insert(who, Standing::Joined);
        if policy.conferences {
            session.history.push(ServerHistoryMessage {
                sender: who,
                sender_name: speaker.name.clone(),
                text: crate::messages::cut(text),
                timestamp: Some(scene.stamp),
            });
        }
        let line_to = |session: &Session, to: AgentKey| {
            Told::Line(Box::new(Self::stated_line(
                scene, speaker, session, session_id, to, text, bucket,
            )))
        };
        let mut told = vec![(who, line_to(session, who))];
        // A group's members (an outsider OpenSim let in hears nothing), or
        // everybody a conference has invited; a line into a session that is
        // neither comes back to its sender alone.
        let mut audience: BTreeSet<AgentKey> = match group {
            Some(group) => group.members.keys().copied().collect(),
            None if policy.conferences => session.standing.keys().copied().collect(),
            None => BTreeSet::new(),
        };
        audience.remove(&who);
        let mut heard_by_anybody = false;
        for to in audience {
            if !scene.online.contains(&to) {
                continue;
            }
            if group.is_some_and(|group| Self::unlisted(scene, session, group, to)) {
                continue;
            }
            match session.standing.get(&to).copied() {
                Some(Standing::Joined) => {
                    told.push((to, line_to(session, to)));
                    heard_by_anybody = true;
                }
                Some(Standing::Left) => {}
                standing @ (Some(Standing::Invited(_)) | None) => {
                    let invitation = Self::invitation(scene, speaker, session, session_id, text);
                    told.push((to, Told::Invitation(Box::new(invitation))));
                    if policy.invitation_admits {
                        session.standing.insert(to, Standing::Joined);
                        told.push((to, Told::Roster(session_id, Self::entry_alone(scene, to))));
                    } else if standing.is_none() {
                        session.standing.insert(to, Standing::Invited(who));
                    }
                    heard_by_anybody = true;
                }
            }
        }
        if policy.leaving_ends_lines && !heard_by_anybody {
            told.push((
                who,
                Told::Line(Box::new(Self::notice(
                    scene,
                    session,
                    session_id,
                    who,
                    LONE_SPEAKER_TEXT,
                ))),
            ));
        }
        told
    }

    /// A line of `speaker`'s into `session` as the grid passes it on to `to`.
    fn stated_line(
        scene: Scene<'_>,
        speaker: &Speaker,
        session: &Session,
        session_id: Uuid,
        to: AgentKey,
        text: &str,
        bucket: &[u8],
    ) -> InstantMessage {
        let line = InstantMessage {
            from_agent_id: speaker.agent,
            from_agent_name: speaker.name.clone(),
            to_agent_id: to,
            dialog: ImDialog::SessionSend,
            from_group: false,
            region_id: None,
            position: nowhere(),
            offline: false,
            timestamp: Some(scene.stamp),
            id: session_id,
            parent_estate_id: 0,
            message: crate::messages::cut(text),
            binary_bucket: session.name_bucket(),
        };
        match scene.policy.lines {
            SessionLines::Rewritten => line,
            SessionLines::GroupModule => InstantMessage {
                from_agent_name: speaker.written_name.clone(),
                from_group: true,
                region_id: Some(speaker.region_id),
                position: speaker.written_position,
                parent_estate_id: OPENSIM_ESTATE,
                binary_bucket: if (bucket.is_empty() || bucket == [0]) && session.group.is_some() {
                    session.name_bucket()
                } else {
                    bucket.to_vec()
                },
                ..line
            },
        }
    }

    /// The invitation a line of `speaker`'s into `session` is to a member
    /// that has not joined.
    fn invitation(
        scene: Scene<'_>,
        speaker: &Speaker,
        session: &Session,
        session_id: Uuid,
        text: &str,
    ) -> Event {
        let (from_name, position, estate) = match scene.policy.lines {
            SessionLines::Rewritten => (speaker.name.clone(), nowhere(), 0),
            SessionLines::GroupModule => (
                speaker.written_name.clone(),
                speaker.written_position,
                OPENSIM_ESTATE,
            ),
        };
        Event::ConferenceInvited {
            session_id,
            from_agent_id: speaker.agent,
            from_name,
            dialog: ImDialog::SessionSend,
            session: session.group.map_or_else(
                || ChatSessionKind::Conference {
                    id: ImSessionId::from(session_id),
                },
                |group_id| ChatSessionKind::Group { group_id },
            ),
            session_name: session.name.clone(),
            message: crate::messages::cut(text),
            channel: InviteChannel::Text,
            region_id: Uuid::nil(),
            position,
            parent_estate_id: estate,
            timestamp: Some(scene.stamp),
            binary_bucket: session.name_bucket(),
        }
    }

    /// What the grid says itself to `to` in `session`: from no id, under its
    /// signature, the time now, the session's name as the bucket.
    fn notice(
        scene: Scene<'_>,
        session: &Session,
        session_id: Uuid,
        to: AgentKey,
        text: &str,
    ) -> InstantMessage {
        InstantMessage {
            from_agent_id: AgentKey::from(Uuid::nil()),
            from_agent_name: scene.signature.to_owned(),
            to_agent_id: to,
            dialog: ImDialog::SessionSend,
            from_group: false,
            region_id: None,
            position: nowhere(),
            offline: false,
            timestamp: Some(scene.stamp),
            id: session_id,
            parent_estate_id: 0,
            message: text.to_owned(),
            binary_bucket: session.name_bucket(),
        }
    }

    /// `who` leaves `session_id` (`IM_SESSION_LEAVE`), or declines it. On a
    /// grid where leaving ends the lines it is out; elsewhere nothing
    /// changes.
    pub(crate) fn leave(&mut self, policy: ChatPolicy, who: AgentKey, session_id: Uuid) {
        if !policy.leaving_ends_lines {
            return;
        }
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.standing.insert(who, Standing::Left);
        }
        self.drop_deserted(policy);
    }

    /// Drops every conference nobody is in any more, and on a grid where a
    /// deserted session forgets its history, the history of every group's
    /// session nobody is in.
    fn drop_deserted(&mut self, policy: ChatPolicy) {
        let joined = |session: &Session| {
            session
                .standing
                .values()
                .any(|standing| *standing == Standing::Joined)
        };
        self.sessions
            .retain(|_id, session| session.group.is_some() || joined(session));
        if policy.deserted_forgets_history {
            for session in self.sessions.values_mut() {
                if !joined(session) {
                    session.history.clear();
                }
            }
        }
    }

    /// `agent` is no longer logged in: on a grid where leaving ends the lines
    /// it is out of every session, and invited by a line again once it is
    /// back.
    pub(crate) fn went_away(&mut self, policy: ChatPolicy, agent: AgentKey) {
        if !policy.leaving_ends_lines {
            return;
        }
        for session in self.sessions.values_mut() {
            session.standing.remove(&agent);
        }
        self.drop_deserted(policy);
    }

    /// A new session of `agent`'s began: on a grid that forgets at a new
    /// session, it is in none.
    pub(crate) fn new_session(&mut self, policy: ChatPolicy, agent: AgentKey) {
        if !policy.forgets_at_new_session {
            return;
        }
        for session in self.sessions.values_mut() {
            session.standing.remove(&agent);
        }
    }

    /// `who` accepts its invitation to `session_id`; `group` is the group of
    /// that id, where there is one. One that joins is sent the roster, and to
    /// a conference told who invited it.
    pub(crate) fn accept(
        &mut self,
        scene: Scene<'_>,
        who: AgentKey,
        session_id: Uuid,
        group: Option<&GroupInfo>,
    ) -> Vec<Telling> {
        let session = match group {
            Some(group) if !scene.policy.members_only || group.has(who) => {
                self.group_session(group)
            }
            Some(_) => return Vec::new(),
            None => match self.sessions.get_mut(&session_id) {
                Some(session) => session,
                None => return Vec::new(),
            },
        };
        let before = session.standing.insert(who, Standing::Joined);
        if before == Some(Standing::Joined) {
            return Vec::new();
        }
        let mut told = Vec::new();
        if session.group.is_none()
            && let Some(Standing::Invited(inviter)) = before
        {
            let text = format!(
                "You were invited to this conversation by secondlife:///app/agent/{}/about",
                inviter.uuid()
            );
            told.push((
                who,
                Told::Line(Box::new(Self::notice(
                    scene, session, session_id, who, &text,
                ))),
            ));
        }
        told.push((
            who,
            Told::Roster(session_id, self.roster(scene, session_id, group)),
        ));
        told
    }

    /// `who` invites `invitees` into `session_id`: each that is not in it is
    /// invited, and told nothing until a line or its answer.
    pub(crate) fn invite(&mut self, who: AgentKey, session_id: Uuid, invitees: &[AgentKey]) {
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return;
        };
        if !session.has_joined(who) {
            return;
        }
        for invitee in invitees {
            if !session.has_joined(*invitee) {
                session.standing.insert(*invitee, Standing::Invited(who));
            }
        }
    }

    /// `who`, called `name`, starts a conference with `invitees` under the
    /// temporary id `temp`, which the grid gives the id `real`: a start reply
    /// moving the one onto the other, named for the starter, with voice where
    /// sessions have it, and a roster.
    pub(crate) fn start_conference(
        &mut self,
        scene: Scene<'_>,
        (who, name): (AgentKey, &str),
        (temp, real): (Uuid, Uuid),
        invitees: &[AgentKey],
    ) -> Vec<Telling> {
        let mut standing: BTreeMap<AgentKey, Standing> = invitees
            .iter()
            .filter(|invitee| **invitee != who)
            .map(|invitee| (*invitee, Standing::Invited(who)))
            .collect();
        standing.insert(who, Standing::Joined);
        let session = Session {
            group: None,
            name: format!("{name} Conference"),
            standing,
            muted: BTreeSet::new(),
            history: Vec::new(),
        };
        let session_name = session.name.clone();
        self.sessions.insert(real, session);
        vec![
            (
                who,
                Told::Started(Box::new(Event::ChatSessionStarted {
                    temp_session_id: ImSessionId::from(temp),
                    session_id: ImSessionId::from(real),
                    success: true,
                    session_name,
                    voice_enabled: scene.policy.voice,
                    error: String::new(),
                })),
            ),
            (who, Told::Roster(real, self.roster(scene, real, None))),
        ]
    }

    /// Opens the conference `session_id` called `name`, `host` in it and
    /// `invitees` invited by it, telling nobody.
    pub(crate) fn open_conference(
        &mut self,
        session_id: Uuid,
        name: &str,
        host: AgentKey,
        invitees: &[AgentKey],
    ) {
        let mut standing: BTreeMap<AgentKey, Standing> = invitees
            .iter()
            .map(|invitee| (*invitee, Standing::Invited(host)))
            .collect();
        standing.insert(host, Standing::Joined);
        self.sessions.insert(
            session_id,
            Session {
                group: None,
                name: name.to_owned(),
                standing,
                muted: BTreeSet::new(),
                history: Vec::new(),
            },
        );
    }

    /// Whether `agent` is in the session `session_id`.
    pub(crate) fn has_joined(&self, session_id: Uuid, agent: AgentKey) -> bool {
        self.sessions
            .get(&session_id)
            .is_some_and(|session| session.has_joined(agent))
    }

    /// How the grid refuses `who`'s accept of `session_id`, where it does:
    /// `500` to one already in the session, `404` to one that left it and
    /// was not invited again, each where `policy` refuses it.
    pub(crate) fn accept_refusal(
        &self,
        policy: ChatPolicy,
        who: AgentKey,
        session_id: Uuid,
    ) -> Option<ChatSessionAnswer> {
        match self
            .sessions
            .get(&session_id)
            .and_then(|session| session.standing.get(&who))
        {
            Some(Standing::Joined) if policy.second_accept_refused => {
                Some(ChatSessionAnswer::Refused {
                    status: 500,
                    text: "Internal Server Error",
                })
            }
            Some(Standing::Left) if policy.left_accept_refused => {
                Some(ChatSessionAnswer::Refused {
                    status: 404,
                    text: "Not Found",
                })
            }
            _ => None,
        }
    }

    /// The history of `session_id`, read by `who` at `now`: a group's lines
    /// of its live session, to a member, and none to one that has read too
    /// often by `limit`; a conference's is refused, as is a group's to an
    /// outsider.
    pub(crate) fn history(
        &mut self,
        who: AgentKey,
        session_id: Uuid,
        group: Option<&GroupInfo>,
        (limit, now): (Option<HistoryReads>, Instant),
    ) -> ChatSessionAnswer {
        let refused = ChatSessionAnswer::Refused {
            status: 403,
            text: NO_HISTORY,
        };
        match group {
            Some(group) if group.has(who) => {
                let answered = limit.is_none_or(|limit| {
                    self.history_reads.entry(who).or_default().take(limit, now)
                });
                ChatSessionAnswer::History(if answered {
                    self.sessions
                        .get(&session_id)
                        .map(|session| session.history.clone())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                })
            }
            _ => refused,
        }
    }

    /// `who` takes `agent`'s text away in `group`'s session, or gives it
    /// back: a group's owner moderates; nobody else may, and there is no
    /// moderating a conference.
    pub(crate) fn mute(
        &mut self,
        who: AgentKey,
        agent: AgentKey,
        text: Option<bool>,
        group: Option<&GroupInfo>,
    ) -> ChatSessionAnswer {
        let Some(group) = group.filter(|group| group.owned_by(who)) else {
            return ChatSessionAnswer::Refused {
                status: 403,
                text: NO_HISTORY,
            };
        };
        let session = self.group_session(group);
        match text {
            Some(true) => {
                session.muted.insert(agent);
            }
            Some(false) => {
                session.muted.remove(&agent);
            }
            None => {}
        }
        ChatSessionAnswer::Done
    }
}

/// The group of `id`, as a session needs it, where the grid has one.
fn group_info(core: &GridCore, id: Uuid) -> Option<GroupInfo> {
    core.groups.lock().chat_members(GroupKey::from(id))
}

/// The avatars logged in among `agents`.
async fn online_of(
    core: &GridCore,
    agents: impl IntoIterator<Item = AgentKey>,
) -> BTreeSet<AgentKey> {
    let mut online = BTreeSet::new();
    for agent in agents {
        if core.root_session_of(agent).await.is_some() {
            online.insert(agent);
        }
    }
    online
}

/// Everybody a decision about `session_id` may concern: its group's members
/// and everybody who stands in it.
fn concerned(core: &GridCore, session_id: Uuid, group: Option<&GroupInfo>) -> Vec<AgentKey> {
    let mut agents: BTreeSet<AgentKey> = group
        .map(|group| group.members.keys().copied().collect())
        .unwrap_or_default();
    if let Some(session) = core.chat_sessions.lock().sessions.get(&session_id) {
        agents.extend(session.standing.keys().copied());
    }
    agents.into_iter().collect()
}

/// Tells each avatar of `told` what it is told, at its root session.
async fn deliver(core: &GridCore, told: Vec<Telling>) {
    for (to, what) in told {
        let _here = tell(core, to, |state, now| match what {
            Told::Line(line) => {
                warn_on(state.sim.send_instant_message(&line, now), "a session line");
            }
            Told::Invitation(invitation) => state.sim.enqueue_chatterbox_invitation(&invitation),
            Told::Roster(session_id, updates) => state
                .sim
                .enqueue_chatterbox_agent_list_updates(session_id, &updates),
            Told::Started(reply) => state.sim.enqueue_chatterbox_session_start_reply(&reply),
            Told::Refused(session_id) => state.sim.enqueue_chatterbox_session_event_reply(
                session_id,
                false,
                "message",
                REFUSED_LINE,
            ),
        })
        .await;
    }
}

/// Runs `decide` against the grid's sessions in a scene of `session_id`, and
/// delivers what it decided.
async fn decide_and_tell(
    core: &GridCore,
    session_id: Uuid,
    with: Option<&[AgentKey]>,
    decide: impl FnOnce(&mut ChatSessions, Scene<'_>, Option<&GroupInfo>) -> Vec<Telling>,
) {
    let group = group_info(core, session_id);
    let mut agents = concerned(core, session_id, group.as_ref());
    agents.extend(with.unwrap_or_default());
    let online = online_of(core, agents).await;
    let scene = Scene {
        policy: core.groups_policy.chat,
        stamp: core.wall.unix_seconds_u32(),
        online: &online,
        signature: core.im_policy.signature,
    };
    let told = decide(&mut core.chat_sessions.lock(), scene, group.as_ref());
    deliver(core, told).await;
}

/// The agent of `shared`'s session and its legacy name.
async fn identity_of(shared: &SharedSim) -> (AgentKey, String) {
    let avatar = shared.state.lock().await.avatar.clone();
    (
        avatar.agent_id,
        format!("{} {}", avatar.first_name, avatar.last_name),
    )
}

/// Answers a `ChatSessionRequest` about a group or conference session, which
/// the grid keeps.
pub(crate) async fn answer(
    core: &GridCore,
    shared: &SharedSim,
    ask: ChatSessionAsk,
) -> ChatSessionAnswer {
    let (who, name) = identity_of(shared).await;
    let policy = core.groups_policy.chat;
    match ask {
        ChatSessionAsk::Accept { session_id } => {
            let refusal = core
                .chat_sessions
                .lock()
                .accept_refusal(policy, who, session_id.get());
            if let Some(refusal) = refusal {
                return refusal;
            }
            decide_and_tell(
                core,
                session_id.get(),
                Some(&[who]),
                |sessions, scene, group| sessions.accept(scene, who, session_id.get(), group),
            )
            .await;
            ChatSessionAnswer::Done
        }
        ChatSessionAsk::Decline { session_id } => {
            core.chat_sessions
                .lock()
                .leave(policy, who, session_id.get());
            ChatSessionAnswer::Done
        }
        ChatSessionAsk::Invite {
            session_id,
            invitees,
        } => {
            core.chat_sessions
                .lock()
                .invite(who, session_id.get(), &invitees);
            ChatSessionAnswer::Done
        }
        ChatSessionAsk::StartConference {
            session_id,
            invitees,
        } => {
            if policy.conferences {
                start_conference(core, (who, &name), session_id.get(), &invitees).await;
            }
            ChatSessionAnswer::Done
        }
        ChatSessionAsk::FetchHistory { session_id } => {
            let group = group_info(core, session_id.get());
            core.chat_sessions.lock().history(
                who,
                session_id.get(),
                group.as_ref(),
                (policy.history_reads, (core.clock)()),
            )
        }
        ChatSessionAsk::MuteUpdate {
            session_id,
            agent,
            text,
            voice: _,
        } => {
            let group = group_info(core, session_id.get());
            core.chat_sessions
                .lock()
                .mute(who, agent, text, group.as_ref())
        }
        _ => ChatSessionAnswer::Refused {
            status: 400,
            text: "",
        },
    }
}

/// `who` starts a conference with `invitees` under the temporary id `temp`.
async fn start_conference(
    core: &GridCore,
    who: (AgentKey, &str),
    temp: Uuid,
    invitees: &[AgentKey],
) {
    let real = core.minter.uuid();
    let mut with = invitees.to_vec();
    with.push(who.0);
    decide_and_tell(core, real, Some(&with), |sessions, scene, _group| {
        sessions.start_conference(scene, who, (temp, real), invitees)
    })
    .await;
}

/// The per-session responder for group chat and conferences: acts on what
/// its client does in a session, until the session closes or the grid shuts
/// down. A session that closes leaving its avatar no other root session takes
/// the avatar out of its sessions, where the grid does.
pub(crate) async fn run_chat_session_responder(core: Arc<GridCore>, shared: SharedSim) {
    let agent = shared.state.lock().await.avatar.agent_id;
    let policy = core.groups_policy.chat;
    core.chat_sessions.lock().new_session(policy, agent);
    let mut events = shared.subscribe_events();
    let mut closed_rx = shared.closed_tx.subscribe();
    let mut shutdown_rx = shared.shutdown_rx.clone();
    loop {
        if *closed_rx.borrow_and_update() || *shutdown_rx.borrow_and_update() {
            break;
        }
        let received = tokio::select! {
            received = events.recv() => received,
            changed = closed_rx.changed() => {
                if changed.is_err() || *closed_rx.borrow() {
                    break;
                }
                continue;
            }
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return;
                }
                continue;
            }
        };
        match received {
            Ok(event) => act(&core, &shared, agent, event).await,
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                tracing::warn!("chat session responder missed {missed} events");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
    if *shutdown_rx.borrow() || core.root_session_of(agent).await.is_some() {
        return;
    }
    core.chat_sessions.lock().went_away(policy, agent);
}

/// Acts on one thing the client did.
async fn act(core: &GridCore, shared: &SharedSim, agent: AgentKey, event: ServerEvent) {
    let policy = core.groups_policy.chat;
    match event {
        ServerEvent::GroupSessionStartRequested { group_id } => {
            decide_and_tell(
                core,
                group_id.uuid(),
                Some(&[agent]),
                |sessions, scene, group| sessions.start_group(scene, agent, group_id, group),
            )
            .await;
        }
        ServerEvent::ConferenceStartRequested {
            session_id,
            invitees,
            message: _,
        } if policy.conferences => {
            let (_, name) = identity_of(shared).await;
            start_conference(core, (agent, &name), session_id.get(), &invitees).await;
        }
        ServerEvent::SessionMessageSent {
            session_id,
            message,
            from_name,
            position,
            binary_bucket,
        } => {
            let speaker = {
                let state = shared.state.lock().await;
                Speaker {
                    agent,
                    name: format!("{} {}", state.avatar.first_name, state.avatar.last_name),
                    written_name: from_name,
                    region_id: state.identity.region_id,
                    written_position: position,
                }
            };
            decide_and_tell(
                core,
                session_id.get(),
                Some(&[agent]),
                |sessions, scene, group| {
                    sessions.line(
                        scene,
                        &speaker,
                        session_id.get(),
                        (&message, &binary_bucket),
                        group,
                    )
                },
            )
            .await;
        }
        ServerEvent::SessionLeaveRequested { session_id } => {
            core.chat_sessions
                .lock()
                .leave(policy, agent, session_id.get());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
