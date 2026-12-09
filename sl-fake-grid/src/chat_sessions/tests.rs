//! What each grid tells whom in a group's session and a conference.

use super::*;
use pretty_assertions::assert_eq;

/// A test's outcome.
type TestResult = Result<(), Box<dyn std::error::Error>>;

/// The group's owner.
const OWNER: u128 = 0xA;
/// A member.
const MEMBER: u128 = 0xB;
/// An outsider.
const OUTSIDER: u128 = 0xC;
/// The group.
const GROUP: u128 = 0x6;

/// The agent `id`.
fn agent(id: u128) -> AgentKey {
    AgentKey::from(Uuid::from_u128(id))
}

/// The group: an owner and a member.
fn group() -> GroupInfo {
    GroupInfo {
        id: GroupKey::from(Uuid::from_u128(GROUP)),
        name: "Census".to_owned(),
        members: [(agent(OWNER), true), (agent(MEMBER), false)]
            .into_iter()
            .collect(),
        joined_this_login: BTreeSet::new(),
        founded_this_login: None,
    }
}

/// `who` as a speaker.
fn speaker(who: u128) -> Speaker {
    Speaker {
        agent: agent(who),
        name: format!("Agent{who:X} Tester"),
        written_name: format!("Written{who:X}"),
        region_id: Uuid::from_u128(0xEE),
        written_position: RegionCoordinates::new(1.0, 2.0, 3.0),
    }
}

/// Everybody online.
fn everybody() -> BTreeSet<AgentKey> {
    [agent(OWNER), agent(MEMBER), agent(OUTSIDER)]
        .into_iter()
        .collect()
}

/// A scene of `policy` with everybody online.
fn scene(policy: ChatPolicy, online: &BTreeSet<AgentKey>) -> Scene<'_> {
    Scene {
        policy,
        stamp: 1000,
        online,
        signature: "Second Life",
    }
}

/// What kind each telling is, for `to`.
fn kinds(told: &[Telling], to: u128) -> Vec<&'static str> {
    told.iter()
        .filter(|(whom, _)| *whom == agent(to))
        .map(|(_, what)| match what {
            Told::Line(_) => "line",
            Told::Invitation(_) => "invitation",
            Told::Roster(..) => "roster",
            Told::Started(_) => "started",
            Told::Refused(_) => "refused",
        })
        .collect()
}

/// The lines told `to`.
fn lines(told: &[Telling], to: u128) -> Vec<&InstantMessage> {
    told.iter()
        .filter(|(whom, _)| *whom == agent(to))
        .filter_map(|(_, what)| match what {
            Told::Line(line) => Some(&**line),
            _ => None,
        })
        .collect()
}

/// The `n`th of `lines`.
fn nth<'a>(lines: &[&'a InstantMessage], n: usize) -> Result<&'a InstantMessage, String> {
    lines
        .get(n)
        .copied()
        .ok_or_else(|| format!("no line {n} in {lines:?}"))
}

/// Second Life invites a member by every line until it answers, sends a
/// joined member the line rewritten, and refuses an outsider.
#[test]
fn second_life_invites_until_answered() -> TestResult {
    let online = everybody();
    let scene = scene(ChatPolicy::second_life(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let started = sessions.start_group(scene, agent(OWNER), group.id, Some(&group));
    assert_eq!(kinds(&started, OWNER), ["roster", "started"]);
    let line = sessions.line(scene, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    assert_eq!(kinds(&line, OWNER), ["line"]);
    assert_eq!(kinds(&line, MEMBER), ["invitation"]);
    let stated = nth(&lines(&line, OWNER), 0)?;
    assert!(!stated.from_group);
    assert_eq!(stated.region_id, None);
    assert_eq!(stated.parent_estate_id, 0);
    assert_eq!(stated.from_agent_name, "AgentA Tester");
    assert_eq!(stated.binary_bucket, b"Census\0");
    let again = sessions.line(scene, &speaker(OWNER), id, ("two", &[0]), Some(&group));
    assert_eq!(kinds(&again, MEMBER), ["invitation"]);
    let accepted = sessions.accept(scene, agent(MEMBER), id, Some(&group));
    assert_eq!(kinds(&accepted, MEMBER), ["roster"]);
    let third = sessions.line(scene, &speaker(OWNER), id, ("three", &[0]), Some(&group));
    assert_eq!(kinds(&third, MEMBER), ["line"]);
    let outsider = sessions.line(scene, &speaker(OUTSIDER), id, ("x", &[0]), Some(&group));
    assert_eq!(kinds(&outsider, OUTSIDER), ["refused"]);
    let refused = sessions.start_group(scene, agent(OUTSIDER), group.id, Some(&group));
    let Some((_, Told::Started(reply))) = refused.first() else {
        return Err(format!("a refused start, got {refused:?}").into());
    };
    assert!(matches!(
        &**reply,
        Event::ChatSessionStarted { success: false, error, .. } if error == "unverified"
    ));
    let empty = sessions.line(scene, &speaker(OWNER), id, ("y", &[]), Some(&group));
    assert_eq!(kinds(&empty, OWNER), ["refused"]);
    let ChatSessionAnswer::History(history) =
        sessions.history(agent(MEMBER), id, Some(&group), unlimited())
    else {
        return Err("a member reads the history".into());
    };
    assert_eq!(
        history
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["one", "two", "three"]
    );
    Ok(())
}

/// On Second Life a speaker whose session has nobody else in it is told so,
/// and one who left is sent nothing more.
#[test]
fn second_life_leave_ends_lines() -> TestResult {
    let online = everybody();
    let scene = scene(ChatPolicy::second_life(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    sessions.start_group(scene, agent(OWNER), group.id, Some(&group));
    sessions.leave(scene.policy, agent(MEMBER), id);
    let line = sessions.line(scene, &speaker(OWNER), id, ("alone", &[0]), Some(&group));
    assert!(kinds(&line, MEMBER).is_empty());
    let told = lines(&line, OWNER);
    assert_eq!(told.len(), 2);
    assert_eq!(nth(&told, 1)?.message, LONE_SPEAKER_TEXT);
    assert_eq!(nth(&told, 1)?.from_agent_id, AgentKey::from(Uuid::nil()));
    Ok(())
}

/// A moderator's mute refuses the muted member's lines on Second Life.
#[test]
fn second_life_mute_refuses_lines() -> TestResult {
    let online = everybody();
    let scene = scene(ChatPolicy::second_life(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let refused = sessions.mute(agent(MEMBER), agent(OWNER), Some(true), Some(&group));
    assert!(matches!(
        refused,
        ChatSessionAnswer::Refused { status: 403, .. }
    ));
    let done = sessions.mute(agent(OWNER), agent(MEMBER), Some(true), Some(&group));
    assert_eq!(done, ChatSessionAnswer::Done);
    let line = sessions.line(scene, &speaker(MEMBER), id, ("hush", &[0]), Some(&group));
    assert_eq!(kinds(&line, MEMBER), ["refused"]);
    Ok(())
}

/// A Second Life conference is named for its starter, invites by each line,
/// tells an acceptor who invited it, and refuses its history.
#[test]
fn second_life_conference() -> TestResult {
    let online = everybody();
    let scene = scene(ChatPolicy::second_life(), &online);
    let mut sessions = ChatSessions::default();
    let (temp, real) = (Uuid::from_u128(0x71), Uuid::from_u128(0x72));
    let started = sessions.start_conference(
        scene,
        (agent(OWNER), "AgentA Tester"),
        (temp, real),
        &[agent(MEMBER)],
    );
    assert_eq!(kinds(&started, OWNER), ["started", "roster"]);
    let line = sessions.line(scene, &speaker(OWNER), real, ("hi", &[0]), None);
    assert_eq!(kinds(&line, MEMBER), ["invitation"]);
    assert_eq!(
        nth(&lines(&line, OWNER), 0)?.binary_bucket,
        b"AgentA Tester Conference\0"
    );
    let accepted = sessions.accept(scene, agent(MEMBER), real, None);
    assert_eq!(kinds(&accepted, MEMBER), ["line", "roster"]);
    assert!(
        nth(&lines(&accepted, MEMBER), 0)?
            .message
            .ends_with(&format!("/app/agent/{}/about", Uuid::from_u128(OWNER)))
    );
    let outsider = sessions.line(scene, &speaker(OUTSIDER), real, ("x", &[0]), None);
    assert_eq!(kinds(&outsider, OUTSIDER), ["refused"]);
    assert!(matches!(
        sessions.history(agent(OWNER), real, None, unlimited()),
        ChatSessionAnswer::Refused { status: 403, .. }
    ));
    Ok(())
}

/// OpenSim enters the starter alone, invites a member once with a roster
/// entering it, then sends it lines as its groups module states them; an
/// outsider's line reaches the members.
#[test]
fn opensim_group_module() -> TestResult {
    let online = everybody();
    let scene = scene(ChatPolicy::opensim(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let started = sessions.start_group(scene, agent(OWNER), group.id, Some(&group));
    assert_eq!(kinds(&started, OWNER), ["roster", "started"]);
    let line = sessions.line(scene, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    assert_eq!(kinds(&line, MEMBER), ["invitation", "roster"]);
    let stated = nth(&lines(&line, OWNER), 0)?;
    assert!(stated.from_group);
    assert_eq!(stated.region_id, Some(Uuid::from_u128(0xEE)));
    assert_eq!(stated.parent_estate_id, 1);
    assert_eq!(stated.from_agent_name, "WrittenA");
    assert_eq!(stated.binary_bucket, b"Census\0");
    let again = sessions.line(scene, &speaker(OWNER), id, ("two", b"kept"), Some(&group));
    assert_eq!(kinds(&again, MEMBER), ["line"]);
    assert_eq!(nth(&lines(&again, MEMBER), 0)?.binary_bucket, b"kept");
    let outsider = sessions.line(scene, &speaker(OUTSIDER), id, ("x", &[]), Some(&group));
    assert_eq!(kinds(&outsider, OUTSIDER), ["line"]);
    assert_eq!(kinds(&outsider, OWNER), ["line"]);
    // The outsider it let in is no member: it is not sent the members' lines.
    let members = sessions.line(scene, &speaker(OWNER), id, ("in", &[0]), Some(&group));
    assert!(kinds(&members, OUTSIDER).is_empty());
    sessions.leave(scene.policy, agent(MEMBER), id);
    let after = sessions.line(scene, &speaker(OWNER), id, ("three", &[0]), Some(&group));
    assert_eq!(kinds(&after, MEMBER), ["line"]);
    sessions.new_session(scene.policy, agent(MEMBER));
    let fresh = sessions.line(scene, &speaker(OWNER), id, ("four", &[0]), Some(&group));
    assert_eq!(kinds(&fresh, MEMBER), ["invitation", "roster"]);
    Ok(())
}

/// OpenSim has no conferences: a line into an id that is no group's comes
/// back to its sender alone.
#[test]
fn opensim_line_into_nothing_comes_back() -> TestResult {
    let online = everybody();
    let scene = scene(ChatPolicy::opensim(), &online);
    let mut sessions = ChatSessions::default();
    let id = Uuid::from_u128(0x99);
    let line = sessions.line(scene, &speaker(OWNER), id, ("lost", &[0]), None);
    assert_eq!(line.len(), 1);
    let answer = sessions.line(scene, &speaker(MEMBER), id, ("back", &[0]), None);
    assert_eq!(kinds(&answer, OWNER), Vec::<&str>::new());
    let stated = nth(&lines(&line, OWNER), 0)?;
    assert!(stated.from_group);
    assert_eq!(stated.binary_bucket, [0]);
    Ok(())
}

/// Whether `told` is a start reply taken, or refused and why.
fn start_answer(told: &[Telling]) -> Result<Result<(), String>, String> {
    match told.iter().find_map(|(_, what)| match what {
        Told::Started(reply) => Some(&**reply),
        _ => None,
    }) {
        Some(Event::ChatSessionStarted { success: true, .. }) => Ok(Ok(())),
        Some(Event::ChatSessionStarted { error, .. }) => Ok(Err(error.clone())),
        _ => Err(format!("no start reply in {told:?}")),
    }
}

/// Second Life refuses the start of a founder still in the login it founded
/// the group in "unverified", as an outsider's, and takes a member's that
/// joined during its login; OpenSim takes both.
#[test]
fn a_founder_in_its_founding_login_is_refused_on_second_life_alone() -> TestResult {
    let online = everybody();
    let mut group = group();
    group.founded_this_login = Some(agent(OWNER));
    let sl = scene(ChatPolicy::second_life(), &online);
    let mut sessions = ChatSessions::default();
    let founder = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    assert_eq!(start_answer(&founder)?, Err("unverified".to_owned()));
    let member = sessions.start_group(sl, agent(MEMBER), group.id, Some(&group));
    assert_eq!(start_answer(&member)?, Ok(()));
    let opensim = scene(ChatPolicy::opensim(), &online);
    let mut sessions = ChatSessions::default();
    let founder = sessions.start_group(opensim, agent(OWNER), group.id, Some(&group));
    assert_eq!(start_answer(&founder)?, Ok(()));
    Ok(())
}

/// The agents a roster enters.
fn entered(told: &[Telling], to: u128) -> Vec<AgentKey> {
    told.iter()
        .filter(|(whom, _)| *whom == agent(to))
        .filter_map(|(_, what)| match what {
            Told::Roster(_, updates) => Some(updates.iter().map(|update| update.agent)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Second Life leaves a member that joined during its login out of the
/// rosters and the invitations until it opens the session, and then sends it
/// every line; OpenSim invites it by the first line.
#[test]
fn a_member_joined_this_login_is_unlisted_until_it_opens_the_session() -> TestResult {
    let online = everybody();
    let sl = scene(ChatPolicy::second_life(), &online);
    let mut group = group();
    group.members.insert(agent(OUTSIDER), false);
    group.joined_this_login.insert(agent(OUTSIDER));
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let started = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    assert_eq!(entered(&started, OWNER), [agent(OWNER), agent(MEMBER)]);
    let line = sessions.line(sl, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    assert_eq!(kinds(&line, OUTSIDER), Vec::<&str>::new());
    assert_eq!(kinds(&line, MEMBER), ["invitation"]);
    let opened = sessions.start_group(sl, agent(OUTSIDER), group.id, Some(&group));
    assert_eq!(start_answer(&opened)?, Ok(()));
    assert_eq!(
        entered(&opened, OUTSIDER),
        [agent(OWNER), agent(MEMBER), agent(OUTSIDER)]
    );
    let after = sessions.line(sl, &speaker(OWNER), id, ("two", &[0]), Some(&group));
    assert_eq!(kinds(&after, OUTSIDER), ["line"]);
    let opensim = scene(ChatPolicy::opensim(), &online);
    let mut sessions = ChatSessions::default();
    let _started = sessions.start_group(opensim, agent(OWNER), group.id, Some(&group));
    let line = sessions.line(opensim, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    assert_eq!(kinds(&line, OUTSIDER), ["invitation", "roster"]);
    Ok(())
}

/// Second Life leaves a member that left the session out of the roster, and
/// a group's session that everybody left forgets its history.
#[test]
fn a_deserted_session_forgets_its_history_on_second_life() -> TestResult {
    let online = everybody();
    let sl = scene(ChatPolicy::second_life(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let _started = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    let _line = sessions.line(sl, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    let _accepted = sessions.accept(sl, agent(MEMBER), id, Some(&group));
    sessions.leave(sl.policy, agent(MEMBER), id);
    let history_lines = |sessions: &mut ChatSessions| match sessions.history(
        agent(OWNER),
        id,
        Some(&group),
        unlimited(),
    ) {
        ChatSessionAnswer::History(history) => Ok(history.len()),
        other => Err(format!("a member reads the history, got {other:?}")),
    };
    assert_eq!(history_lines(&mut sessions)?, 1);
    sessions.leave(sl.policy, agent(OWNER), id);
    assert_eq!(history_lines(&mut sessions)?, 0);
    let reopened = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    assert_eq!(entered(&reopened, OWNER), [agent(OWNER)]);
    Ok(())
}

/// Second Life refuses an accept `500` to a member in the session and `404`
/// to one that left it, alive or opened again, and takes it from one invited;
/// OpenSim refuses none.
#[test]
fn second_life_takes_an_accept_only_from_one_invited() -> TestResult {
    let online = everybody();
    let sl = scene(ChatPolicy::second_life(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let _started = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    let _line = sessions.line(sl, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    assert_eq!(
        sessions.accept_refusal(sl.policy, agent(MEMBER), id),
        None,
        "an invited member's accept"
    );
    let _accepted = sessions.accept(sl, agent(MEMBER), id, Some(&group));
    assert_eq!(
        sessions.accept_refusal(sl.policy, agent(MEMBER), id),
        Some(ChatSessionAnswer::Refused {
            status: 500,
            text: "Internal Server Error",
        })
    );
    let not_found = Some(ChatSessionAnswer::Refused {
        status: 404,
        text: "Not Found",
    });
    sessions.leave(sl.policy, agent(MEMBER), id);
    assert_eq!(
        sessions.accept_refusal(sl.policy, agent(MEMBER), id),
        not_found,
        "the session goes on with the owner in it"
    );
    sessions.leave(sl.policy, agent(OWNER), id);
    let _reopened = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    let line = sessions.line(sl, &speaker(OWNER), id, ("two", &[0]), Some(&group));
    assert!(kinds(&line, MEMBER).is_empty());
    assert_eq!(
        sessions.accept_refusal(sl.policy, agent(MEMBER), id),
        not_found,
        "the session opened again"
    );
    assert_eq!(
        sessions.accept_refusal(ChatPolicy::opensim(), agent(MEMBER), id),
        None
    );
    Ok(())
}

/// A read of a history with no limit on how often, now.
fn unlimited() -> (Option<HistoryReads>, Instant) {
    (None, Instant::now())
}

/// Second Life answers an agent five reads of the history in any six
/// minutes; a sixth is answered empty, as is every read for five minutes
/// after it, whatever the session; another agent reads on.
#[test]
fn second_life_answers_five_history_reads_in_six_minutes() -> TestResult {
    let online = everybody();
    let sl = scene(ChatPolicy::second_life(), &online);
    let group = group();
    let id = group.id.uuid();
    let mut sessions = ChatSessions::default();
    let _started = sessions.start_group(sl, agent(OWNER), group.id, Some(&group));
    let _line = sessions.line(sl, &speaker(OWNER), id, ("one", &[0]), Some(&group));
    let start = Instant::now();
    let read = |sessions: &mut ChatSessions, who: u128, secs: u64| {
        let at = start
            .checked_add(Duration::from_secs(secs))
            .ok_or_else(|| format!("no instant {secs} s on"))?;
        match sessions.history(agent(who), id, Some(&group), (sl.policy.history_reads, at)) {
            ChatSessionAnswer::History(history) => Ok(history.len()),
            other => Err(format!("a member reads the history, got {other:?}")),
        }
    };
    // Two now and three at five minutes; the oldest two have left the window
    // at six, so two more are answered there, and a sixth is not.
    for secs in [0, 0, 300, 300, 300, 360, 360] {
        assert_eq!(read(&mut sessions, OWNER, secs)?, 1, "a read at {secs} s");
    }
    assert_eq!(read(&mut sessions, OWNER, 361)?, 0);
    assert_eq!(read(&mut sessions, MEMBER, 361)?, 1);
    // The reads answered empty do not lengthen the five minutes.
    for secs in [400, 500, 660] {
        assert_eq!(read(&mut sessions, OWNER, secs)?, 0, "a read at {secs} s");
    }
    // After them a read is counted again: the two at six minutes are still
    // in the window, so three more are answered, and then none.
    for _read in 0..3 {
        assert_eq!(read(&mut sessions, OWNER, 661)?, 1);
    }
    assert_eq!(read(&mut sessions, OWNER, 661)?, 0);
    // OpenSim has no limit (nor a capability for it).
    assert_eq!(ChatPolicy::opensim().history_reads, None);
    Ok(())
}
