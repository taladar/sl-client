//! The requests on the world: finds and waits over a world locator, the
//! actions aimed through the viewer's own pick, a drag on the ground, a drag
//! of a transform handle and the rubber band.

use std::collections::BTreeSet;

use bevy::input::keyboard::Key;
use bevy::prelude::*;
use sl_automation_proto::{
    AutomationError, Deadline, DragAmount, GroundPoint, HeldModifiers, Locator, ResponseBody,
    SnapSide, WorldAction, WorldLocator, WorldNode, WorldWaitCondition,
};
use sl_client_bevy::Uuid;
use sl_viewer_ui_core::synthetic_input::{InputAction, InputActionId, InputStep};
use sl_viewer_world_api::{
    ManipulatorAmount, ManipulatorAxis, ManipulatorHandle, ManipulatorQuery, SelectionSet,
    SnapRegime,
};

use super::{Clock, Started, Step, Task, automation_error, enqueue, finished};
use crate::ground_aim::{GroundAim, GroundProgress, GroundTarget, ground_is_in_a_region};
use crate::manipulator_drag::{DragProgress, HeldKeys, ManipulatorDrag};
use crate::pursuit::{Intent, Progress, Pursuit};
use crate::world_aim::{
    AimProgress, DROP_REST_FRAMES, WorldAim, WorldIntent, WorldTarget, drop_gesture, gesture,
};
use crate::world_query::{WorldProgress, WorldQuery, WorldWant};
use crate::world_sweep::{SweepProgress, WorldSweep};

/// How many frames a rubber band waits, after its drag, for the selection to
/// be its targets before it reports what was selected instead.
const SWEEP_CONFIRM_FRAMES: u32 = 10;

/// Every in-world thing `locator` matches.
pub(super) fn find(locator: WorldLocator, deadline: Deadline) -> Started {
    running(WorldTask::Find(Box::new(
        WorldQuery::new(locator, WorldWant::All).with_deadline(deadline),
    )))
}

/// A wait until `locator`'s matches satisfy `condition`.
pub(super) fn wait(
    locator: WorldLocator,
    condition: WorldWaitCondition,
    deadline: Deadline,
) -> Started {
    running(WorldTask::Wait(Box::new(WorldWait {
        query: WorldQuery::new(locator.clone(), WorldWant::All).with_deadline(deadline),
        locator,
        condition,
        clock: Clock::new(deadline),
        last_observed: Vec::new(),
    })))
}

/// `action` on the one thing `locator` names.
pub(super) fn act(
    locator: WorldLocator,
    action: WorldAction,
    reveal: bool,
    deadline: Deadline,
) -> Started {
    let aim = |intent: WorldIntent| {
        let aim = WorldAim::new(locator.clone(), intent).with_deadline(deadline);
        if reveal { aim } else { aim.without_reveal() }
    };
    let source = drop_source(&action);
    let stage = match action {
        WorldAction::Click => ActStage::Aim(Box::new(aim(WorldIntent::Click))),
        WorldAction::DoubleClick => ActStage::Aim(Box::new(aim(WorldIntent::DoubleClick))),
        WorldAction::RightClick => ActStage::Aim(Box::new(aim(WorldIntent::RightClick))),
        WorldAction::Hover => ActStage::Aim(Box::new(aim(WorldIntent::Hover))),
        WorldAction::Select => ActStage::Aim(Box::new(aim(WorldIntent::Select))),
        WorldAction::ShiftSelect => ActStage::Aim(Box::new(aim(WorldIntent::ShiftSelect))),
        WorldAction::Place => ActStage::Aim(Box::new(aim(WorldIntent::Place))),
        WorldAction::DropFrom(source) => ActStage::Source {
            pursuit: Box::new(Pursuit::new(source, Intent::Click).with_deadline(deadline)),
        },
    };
    running(WorldTask::Act(Box::new(WorldAct {
        locator,
        source,
        reveal,
        deadline,
        stage,
        reaims: 0,
    })))
}

/// `action` on the point of the ground `ground` names.
pub(super) fn ground(
    ground: GroundPoint,
    action: WorldAction,
    reveal: bool,
    deadline: Deadline,
) -> Started {
    if !ground_is_in_a_region(&ground) {
        return Started::answered(Err(Box::new(AutomationError::InvalidRequest {
            reason: format!("{ground} is not in the region: x and y run from 0 to under 256"),
        })));
    }
    let aim = |intent: WorldIntent| {
        let aim = GroundAim::new(ground.clone(), intent).with_deadline(deadline);
        if reveal { aim } else { aim.without_reveal() }
    };
    let source = drop_source(&action);
    let stage = match action {
        WorldAction::Click => GroundStage::Aim(Box::new(aim(WorldIntent::Click))),
        WorldAction::DoubleClick => GroundStage::Aim(Box::new(aim(WorldIntent::DoubleClick))),
        WorldAction::RightClick => GroundStage::Aim(Box::new(aim(WorldIntent::RightClick))),
        WorldAction::Hover => GroundStage::Aim(Box::new(aim(WorldIntent::Hover))),
        WorldAction::Place => GroundStage::Aim(Box::new(aim(WorldIntent::Place))),
        WorldAction::DropFrom(source) => GroundStage::Source {
            pursuit: Box::new(Pursuit::new(source, Intent::Click).with_deadline(deadline)),
        },
        WorldAction::Select | WorldAction::ShiftSelect => {
            return Started::answered(Err(Box::new(AutomationError::InvalidRequest {
                reason: format!("{action} on {ground}: the ground has nothing to select"),
            })));
        }
    };
    running(WorldTask::Ground(Box::new(GroundAct {
        ground,
        source,
        reveal,
        deadline,
        stage,
    })))
}

/// A drag on the ground from `from` to `to`.
pub(super) fn ground_drag(
    from: GroundPoint,
    to: GroundPoint,
    reveal: bool,
    deadline: Deadline,
) -> Started {
    for end in [&from, &to] {
        if !ground_is_in_a_region(end) {
            return Started::answered(Err(Box::new(AutomationError::InvalidRequest {
                reason: format!("{end} is not in the region: x and y run from 0 to under 256"),
            })));
        }
    }
    if !from.region.eq_ignore_ascii_case(&to.region) {
        return Started::answered(Err(Box::new(AutomationError::InvalidRequest {
            reason: format!("a ground drag stays in one region: from {from} to {to}"),
        })));
    }
    // Framed together: a sphere around the midpoint that holds both ends.
    let centre = GroundPoint::new(
        from.region.clone(),
        f32::midpoint(from.x, to.x),
        f32::midpoint(from.y, to.y),
    );
    let radius = (to.x - from.x).hypot(to.y - from.y) / 2.0 + DRAG_FRAME_MARGIN;
    let aim = GroundAim::new(to.clone(), WorldIntent::Hover)
        .with_deadline(deadline)
        .framing(centre, radius);
    running(WorldTask::GroundDrag(Box::new(GroundDrag {
        from,
        to,
        deadline,
        stage: DragStage::AimEnd(Box::new(if reveal { aim } else { aim.without_reveal() })),
    })))
}

/// How far past the two ends of a ground drag the camera's framing reaches,
/// metres: room for a click to land on each.
const DRAG_FRAME_MARGIN: f32 = 2.0;

/// The UI node a drop drags from, for an action that is one.
fn drop_source(action: &WorldAction) -> Option<Locator> {
    match action {
        WorldAction::DropFrom(source) => Some(source.clone()),
        _ => None,
    }
}

/// The source of a drop, found again once its target is aimed at, just
/// before the press: whatever the aim did meanwhile — framing the target, or
/// a list narrowing to a search the test typed — may have moved the row, and a
/// press where it was lands on nothing, starts no drag, and is still played to
/// the end as if it had.
fn recheck(source: &Locator, deadline: Deadline) -> Box<Pursuit> {
    Box::new(Pursuit::new(source.clone(), Intent::Click).with_deadline(deadline))
}

/// A drag of the transform handle `handle` by `amount`.
pub(super) fn drag(
    handle: &str,
    amount: DragAmount,
    snap: SnapSide,
    modifiers: HeldModifiers,
    deadline: Deadline,
) -> Started {
    let Some(handle) = parse_handle(handle) else {
        return Started::answered(Err(Box::new(AutomationError::InvalidRequest {
            reason: format!(
                "{handle:?} is not a transform handle (translate-x, translate-plane-z, rotate-y, \
                 scale-face-x-pos, scale-corner-pnp, …)"
            ),
        })));
    };
    let query = ManipulatorQuery {
        handle,
        amount: match amount {
            DragAmount::Distance(metres) => ManipulatorAmount::Distance(metres),
            DragAmount::Offset(metres) => ManipulatorAmount::Offset(metres),
            DragAmount::Angle(radians) => ManipulatorAmount::Angle(radians),
            DragAmount::Factor(factor) => ManipulatorAmount::Factor(factor),
        },
        regime: match snap {
            SnapSide::Free => SnapRegime::Free,
            SnapSide::Grid => SnapRegime::Grid,
        },
    };
    running(WorldTask::Drag(Box::new(
        ManipulatorDrag::new(query, HeldKeys::from(modifiers)).with_deadline(deadline),
    )))
}

/// A rubber band that selects exactly the things `locator` names.
pub(super) fn sweep(locator: WorldLocator, deadline: Deadline) -> Started {
    running(WorldTask::Sweep(Box::new(Sweep {
        planning: WorldSweep::new(locator.clone()).with_deadline(deadline),
        locator,
        stage: SweepStage::Plan,
    })))
}

/// `task`, under way.
fn running(task: WorldTask) -> Started {
    Started::Running(Task::world(task))
}

/// The transform handle whose test address is `slug`.
fn parse_handle(slug: &str) -> Option<ManipulatorHandle> {
    let mut handles = Vec::new();
    for axis in [ManipulatorAxis::X, ManipulatorAxis::Y, ManipulatorAxis::Z] {
        handles.extend([
            ManipulatorHandle::Translate(axis),
            ManipulatorHandle::TranslatePlane(axis),
            ManipulatorHandle::Rotate(axis),
            ManipulatorHandle::StretchFace(axis, false),
            ManipulatorHandle::StretchFace(axis, true),
        ]);
    }
    for x in [false, true] {
        for y in [false, true] {
            for z in [false, true] {
                handles.push(ManipulatorHandle::StretchCorner([x, y, z]));
            }
        }
    }
    handles.into_iter().find(|handle| handle.slug() == slug)
}

/// A world request under way.
pub(super) enum WorldTask {
    /// Every match.
    Find(Box<WorldQuery>),
    /// A wait over the matches.
    Wait(Box<WorldWait>),
    /// An action on one thing.
    Act(Box<WorldAct>),
    /// An action on a point of the ground.
    Ground(Box<GroundAct>),
    /// A drag on the ground.
    GroundDrag(Box<GroundDrag>),
    /// A handle drag.
    Drag(Box<ManipulatorDrag>),
    /// A rubber band.
    Sweep(Box<Sweep>),
}

impl WorldTask {
    /// Whether it plays input.
    pub(super) const fn acts(&self) -> bool {
        matches!(
            self,
            Self::Act(_) | Self::Ground(_) | Self::GroundDrag(_) | Self::Drag(_) | Self::Sweep(_)
        )
    }

    /// Advance it by a frame.
    pub(super) fn poll(&mut self, world: &mut World) -> Step {
        match self {
            Self::Find(query) => match query.poll(world) {
                Ok(WorldProgress::Ready(nodes)) => Step::done(ResponseBody::FoundWorld { nodes }),
                Ok(WorldProgress::Waiting { .. }) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            Self::Wait(wait) => wait.poll(world),
            Self::Act(act) => act.poll(world),
            Self::Ground(act) => act.poll(world),
            Self::GroundDrag(drag) => drag.poll(world),
            Self::Drag(drag) => match drag.poll(world) {
                Ok(DragProgress::Done(predicted)) => Step::done(ResponseBody::Dragged {
                    predicted: match predicted {
                        ManipulatorAmount::Distance(metres) => DragAmount::Distance(metres),
                        ManipulatorAmount::Offset(metres) => DragAmount::Offset(metres),
                        ManipulatorAmount::Angle(radians) => DragAmount::Angle(radians),
                        ManipulatorAmount::Factor(factor) => DragAmount::Factor(factor),
                    },
                }),
                Ok(DragProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            Self::Sweep(sweep) => sweep.poll(world),
        }
    }
}

/// A wait over the things a world locator matches.
pub(super) struct WorldWait {
    /// The resolution, polled each frame.
    query: WorldQuery,
    /// The things.
    locator: WorldLocator,
    /// What they must come to satisfy.
    condition: WorldWaitCondition,
    /// Its deadline.
    clock: Clock,
    /// The matches in the last frame they could be told.
    last_observed: Vec<WorldNode>,
}

impl WorldWait {
    /// Advance it by a frame.
    fn poll(&mut self, world: &mut World) -> Step {
        self.clock.tick();
        match self.query.poll(world) {
            Ok(WorldProgress::Ready(nodes)) => {
                let holds = match self.condition {
                    WorldWaitCondition::Attached => !nodes.is_empty(),
                    WorldWaitCondition::Detached => nodes.is_empty(),
                };
                if holds {
                    return Step::done(ResponseBody::WorldSatisfied { nodes });
                }
                self.last_observed = nodes;
            }
            Ok(WorldProgress::Waiting { .. }) => {}
            Err(error) => return Step::fail(automation_error(error)),
        }
        match self.clock.expired() {
            Some((frames, millis)) => Step::fail(AutomationError::WorldTimedOut {
                locator: self.locator.clone(),
                failed_check: None,
                unresolved: Vec::new(),
                last_observed: core::mem::take(&mut self.last_observed),
                frames,
                millis,
            }),
            None => Step::Pending,
        }
    }
}

/// Where a world action stands.
enum ActStage {
    /// A drop waiting for the UI node it drags from.
    Source {
        /// The wait for it.
        pursuit: Box<Pursuit>,
    },
    /// Aiming at the thing.
    Aim(Box<WorldAim>),
    /// A drop aimed at the thing, finding its source again ([`recheck`]).
    Recheck(Box<Pursuit>, Box<WorldTarget>),
    /// Playing the gesture on the thing.
    Play(InputActionId, Box<WorldTarget>),
    /// Closing, with `Escape`, the pie a right click opened while its target
    /// moved on screen, before aiming again.
    Dismiss(InputActionId),
}

/// An action on the one thing a world locator names.
pub(super) struct WorldAct {
    /// The thing.
    locator: WorldLocator,
    /// For a drop, the UI node it drags from.
    source: Option<Locator>,
    /// Whether the camera may frame it.
    reveal: bool,
    /// The deadline each wait runs under.
    deadline: Deadline,
    /// Where it stands.
    stage: ActStage,
    /// How many right clicks were dismissed and aimed again.
    reaims: u32,
}

impl WorldAct {
    /// Advance it by a frame.
    fn poll(&mut self, world: &mut World) -> Step {
        match &mut self.stage {
            ActStage::Source { pursuit } => match pursuit.poll(world) {
                Ok(Progress::Ready(target)) => {
                    let aim =
                        WorldAim::new(self.locator.clone(), WorldIntent::DropFrom(target.aim))
                            .with_deadline(self.deadline);
                    self.stage = ActStage::Aim(Box::new(if self.reveal {
                        aim
                    } else {
                        aim.without_reveal()
                    }));
                    Step::Pending
                }
                Ok(Progress::Waiting(_check)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            ActStage::Aim(aim) => match aim.poll(world) {
                Ok(AimProgress::Ready(target)) => {
                    if let Some(source) = &self.source {
                        self.stage =
                            ActStage::Recheck(recheck(source, self.deadline), Box::new(target));
                        return Step::Pending;
                    }
                    match enqueue(world, target.input()) {
                        Ok(id) => {
                            self.stage = ActStage::Play(id, Box::new(target));
                            Step::Pending
                        }
                        Err(error) => Step::fail(error),
                    }
                }
                Ok(AimProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            ActStage::Recheck(pursuit, target) => match pursuit.poll(world) {
                Ok(Progress::Ready(found)) => {
                    match enqueue(world, gesture(WorldIntent::DropFrom(found.aim), target.aim)) {
                        Ok(id) => {
                            self.stage = ActStage::Play(id, target.clone());
                            Step::Pending
                        }
                        Err(error) => Step::fail(error),
                    }
                }
                Ok(Progress::Waiting(_check)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            ActStage::Play(id, target) => {
                if !finished(world, *id) {
                    return Step::Pending;
                }
                if target.intent() == WorldIntent::RightClick
                    && self.reaims < MAX_REAIMS
                    && !target.held(world)
                {
                    // The pie that opened may be another object's: close it
                    // and aim again.
                    self.reaims = self.reaims.saturating_add(1);
                    info!(
                        target = %target.node.full_id,
                        reaims = self.reaims,
                        "a right click's target moved on screen as it was played; closing the \
                         pie and aiming again"
                    );
                    let dismiss = InputAction::from_steps(vec![InputStep::Idle; DISMISS_AFTER])
                        .then(InputAction::tap(KeyCode::Escape, Key::Escape));
                    return match enqueue(world, dismiss) {
                        Ok(id) => {
                            self.stage = ActStage::Dismiss(id);
                            Step::Pending
                        }
                        Err(error) => Step::fail(error),
                    };
                }
                Step::done(ResponseBody::WorldDone {
                    node: target.node.clone(),
                    hit_point: target.hit_point,
                })
            }
            ActStage::Dismiss(id) => {
                if !finished(world, *id) {
                    return Step::Pending;
                }
                let aim = WorldAim::new(self.locator.clone(), WorldIntent::RightClick)
                    .with_deadline(self.deadline);
                self.stage = ActStage::Aim(Box::new(if self.reveal {
                    aim
                } else {
                    aim.without_reveal()
                }));
                Step::Pending
            }
        }
    }
}

/// How many times a right click whose target moved on screen while it was
/// played ([`WorldTarget::held`]) is dismissed and aimed again before the pie
/// it opened is taken as it is.
const MAX_REAIMS: u32 = 3;

/// The frames a dismissal rests before its `Escape`, so that the pie the right
/// click opens is there to close: the click's pick resolves a frame or two
/// after the press, and the pie opens on it and settles over two more. An
/// `Escape` before it left the pie open (seen on aditi), for the next aim to
/// work around.
const DISMISS_AFTER: usize = 8;

/// Where a ground action stands.
enum GroundStage {
    /// A drop waiting for the UI node it drags from.
    Source {
        /// The wait for it.
        pursuit: Box<Pursuit>,
    },
    /// Aiming at the point.
    Aim(Box<GroundAim>),
    /// A drop aimed at the point, finding its source again ([`recheck`]).
    Recheck(Box<Pursuit>, Box<GroundTarget>),
    /// Playing the gesture there.
    Play(InputActionId, Box<GroundTarget>),
}

/// An action on a point of the ground.
pub(super) struct GroundAct {
    /// The ground.
    ground: GroundPoint,
    /// For a drop, the UI node it drags from.
    source: Option<Locator>,
    /// Whether the camera may frame it.
    reveal: bool,
    /// The deadline each wait runs under.
    deadline: Deadline,
    /// Where it stands.
    stage: GroundStage,
}

impl GroundAct {
    /// Advance it by a frame.
    fn poll(&mut self, world: &mut World) -> Step {
        match &mut self.stage {
            GroundStage::Source { pursuit } => match pursuit.poll(world) {
                Ok(Progress::Ready(target)) => {
                    let aim =
                        GroundAim::new(self.ground.clone(), WorldIntent::DropFrom(target.aim))
                            .with_deadline(self.deadline);
                    self.stage = GroundStage::Aim(Box::new(if self.reveal {
                        aim
                    } else {
                        aim.without_reveal()
                    }));
                    Step::Pending
                }
                Ok(Progress::Waiting(_check)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            GroundStage::Aim(aim) => match aim.poll(world) {
                Ok(GroundProgress::Ready(target)) => {
                    if let Some(source) = &self.source {
                        self.stage =
                            GroundStage::Recheck(recheck(source, self.deadline), Box::new(target));
                        return Step::Pending;
                    }
                    match enqueue(world, target.input()) {
                        Ok(id) => {
                            debug!("ground gesture: {target:?}");
                            self.stage = GroundStage::Play(id, Box::new(target));
                            Step::Pending
                        }
                        Err(error) => Step::fail(error),
                    }
                }
                Ok(GroundProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            GroundStage::Recheck(pursuit, target) => match pursuit.poll(world) {
                Ok(Progress::Ready(found)) => {
                    match enqueue(world, gesture(WorldIntent::DropFrom(found.aim), target.aim)) {
                        Ok(id) => {
                            debug!("ground drop from {:?}: {target:?}", found.aim);
                            self.stage = GroundStage::Play(id, target.clone());
                            Step::Pending
                        }
                        Err(error) => Step::fail(error),
                    }
                }
                Ok(Progress::Waiting(_check)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            GroundStage::Play(id, target) => {
                if !finished(world, *id) {
                    return Step::Pending;
                }
                Step::done(ResponseBody::GroundDone {
                    hit_point: target.hit_point,
                })
            }
        }
    }
}

/// Where a ground drag stands.
enum DragStage {
    /// Aiming at the end, framing both ends if it must.
    AimEnd(Box<GroundAim>),
    /// Aiming at the start from the pose the end was aimed from.
    AimStart(Box<GroundAim>),
    /// Aiming at the end again, so both aims are of one camera pose.
    ConfirmEnd(Box<GroundAim>, Box<GroundTarget>),
    /// Playing the drag; where the press and the release land.
    Play(InputActionId, [f32; 3], [f32; 3]),
}

/// A drag on the ground, from one point to another of the same region.
pub(super) struct GroundDrag {
    /// Where it starts.
    from: GroundPoint,
    /// Where it is released.
    to: GroundPoint,
    /// The deadline each wait runs under.
    deadline: Deadline,
    /// Where it stands.
    stage: DragStage,
}

impl GroundDrag {
    /// An aim at `ground` that may not move the camera.
    fn steady_aim(&self, ground: &GroundPoint) -> Box<GroundAim> {
        Box::new(
            GroundAim::new(ground.clone(), WorldIntent::Hover)
                .with_deadline(self.deadline)
                .without_reveal(),
        )
    }

    /// Advance it by a frame.
    fn poll(&mut self, world: &mut World) -> Step {
        match &mut self.stage {
            DragStage::AimEnd(aim) => match aim.poll(world) {
                Ok(GroundProgress::Ready(_end)) => {
                    self.stage = DragStage::AimStart(self.steady_aim(&self.from));
                    Step::Pending
                }
                Ok(GroundProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            DragStage::AimStart(aim) => match aim.poll(world) {
                Ok(GroundProgress::Ready(start)) => {
                    self.stage = DragStage::ConfirmEnd(self.steady_aim(&self.to), Box::new(start));
                    Step::Pending
                }
                Ok(GroundProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            DragStage::ConfirmEnd(aim, start) => match aim.poll(world) {
                Ok(GroundProgress::Ready(end)) => {
                    match enqueue(world, drop_gesture(start.aim, end.aim, DROP_REST_FRAMES)) {
                        Ok(id) => {
                            debug!("ground drag: from {start:?} to {end:?}");
                            self.stage = DragStage::Play(id, start.hit_point, end.hit_point);
                            Step::Pending
                        }
                        Err(error) => Step::fail(error),
                    }
                }
                Ok(GroundProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            DragStage::Play(id, from, to) => {
                if !finished(world, *id) {
                    return Step::Pending;
                }
                Step::done(ResponseBody::GroundDragged {
                    from: *from,
                    to: *to,
                })
            }
        }
    }
}

/// Where a rubber band stands.
enum SweepStage {
    /// Planning the band.
    Plan,
    /// Drawing it; it selects these.
    Draw(InputActionId, Vec<WorldNode>),
    /// Waiting for the selection to be these, for this many frames so far.
    Confirm(Vec<WorldNode>, u32),
}

/// A rubber band over the things a world locator names.
pub(super) struct Sweep {
    /// The band's planning.
    planning: WorldSweep,
    /// The things.
    locator: WorldLocator,
    /// Where it stands.
    stage: SweepStage,
}

impl Sweep {
    /// Advance it by a frame.
    fn poll(&mut self, world: &mut World) -> Step {
        match &mut self.stage {
            SweepStage::Plan => match self.planning.poll(world) {
                Ok(SweepProgress::Ready(band)) => match enqueue(world, band.input()) {
                    Ok(id) => {
                        self.stage = SweepStage::Draw(id, band.nodes);
                        Step::Pending
                    }
                    Err(error) => Step::fail(error),
                },
                Ok(SweepProgress::Waiting(_stage)) => Step::Pending,
                Err(error) => Step::fail(automation_error(error)),
            },
            SweepStage::Draw(id, nodes) => {
                if finished(world, *id) {
                    self.stage = SweepStage::Confirm(core::mem::take(nodes), 0);
                }
                Step::Pending
            }
            SweepStage::Confirm(nodes, frames) => {
                let wanted: BTreeSet<Uuid> = nodes.iter().map(|node| node.full_id).collect();
                let got: BTreeSet<Uuid> = world
                    .get_resource::<SelectionSet>()
                    .map(|selection| selection.iter().map(|node| node.full.uuid()).collect())
                    .unwrap_or_default();
                if got == wanted {
                    return Step::done(ResponseBody::Swept {
                        nodes: core::mem::take(nodes),
                    });
                }
                *frames = frames.saturating_add(1);
                if *frames < SWEEP_CONFIRM_FRAMES {
                    return Step::Pending;
                }
                Step::fail(AutomationError::SweepInexact {
                    locator: self.locator.clone(),
                    missing: wanted.difference(&got).copied().collect(),
                    extra: got.difference(&wanted).copied().collect(),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_viewer_world_api::{ManipulatorAxis, ManipulatorHandle};

    use super::parse_handle;

    #[test]
    fn every_handle_is_found_by_its_test_address() {
        let axes = [ManipulatorAxis::X, ManipulatorAxis::Y, ManipulatorAxis::Z];
        let mut handles: Vec<ManipulatorHandle> = axes
            .iter()
            .flat_map(|axis| {
                [
                    ManipulatorHandle::Translate(*axis),
                    ManipulatorHandle::TranslatePlane(*axis),
                    ManipulatorHandle::Rotate(*axis),
                    ManipulatorHandle::StretchFace(*axis, false),
                    ManipulatorHandle::StretchFace(*axis, true),
                ]
            })
            .collect();
        handles.push(ManipulatorHandle::StretchCorner([true, false, true]));
        for handle in handles {
            assert_eq!(parse_handle(&handle.slug()), Some(handle));
        }
        assert_eq!(
            parse_handle("scale-corner-pnp"),
            Some(ManipulatorHandle::StretchCorner([true, false, true]))
        );
        assert_eq!(parse_handle("translate-w"), None);
    }
}
