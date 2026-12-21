//! Deciding forced actions against the restrictions held at that point of the
//! line.

use pretty_assertions::assert_eq;
use sl_rlv::{
    RlvActionSource, RlvAgentFacts, RlvCameraFocus, RlvCameraModeRequest, RlvCameraView,
    RlvCurrentCommand, RlvFocusTarget, RlvGroupThrottle, RlvItemKind, RlvObject, RlvOutfit,
    RlvSharedSettings, RlvState, RlvWearableSlot, RlvWornInventory,
};
use sl_viewer_world_api::rlv::{RlvEnvironmentSlot, RlvExtFacts, ViewerRlvExt};
use sl_viewer_world_api::rlv_inventory::{RlvInventoryItem, RlvInventoryMirror};
use uuid::Uuid;

use super::{RlvForceWorld, RlvWorldAction};
use crate::intake::{OwnerSayRun, apply_owner_say};

/// A boxed error so tests can use `?`.
type TestError = Box<dyn core::error::Error>;

/// The agent.
const AGENT: Uuid = Uuid::from_u128(0xa);
/// The object saying the lines.
const COLLAR: Uuid = Uuid::from_u128(1);
/// Another restricting object.
const CUFFS: Uuid = Uuid::from_u128(2);
/// A chair in the world.
const CHAIR: Uuid = Uuid::from_u128(3);
/// A group the agent is in.
const BUILDERS: Uuid = Uuid::from_u128(4);
/// Another.
const BUILDERS_GUILD: Uuid = Uuid::from_u128(5);
/// The inventory root.
const ROOT: Uuid = Uuid::from_u128(0x100);
/// The shared root, `#RLV`.
const SHARED: Uuid = Uuid::from_u128(0x101);
/// `#RLV/Latex`.
const LATEX: Uuid = Uuid::from_u128(0x102);
/// The worn shirt, in `Latex`.
const SHIRT: Uuid = Uuid::from_u128(0x103);

/// A world to decide in.
struct TestWorld {
    /// The inventory.
    inventory: RlvInventoryMirror,
    /// What is worn.
    outfit: RlvOutfit,
    /// How shared folders are read.
    shared: RlvSharedSettings,
    /// Whether the agent sits.
    sitting: bool,
    /// Whether it flies.
    flying: bool,
    /// The objects in the world.
    objects: Vec<RlvObject>,
    /// The agent's groups.
    groups: Vec<(Uuid, String)>,
    /// Whether the region allows a hover height.
    hover_enabled: bool,
    /// The session clock.
    now: f64,
    /// The `@setgroup` throttle.
    throttle: RlvGroupThrottle,
    /// The RLV camera view.
    camera: RlvCameraView,
}

impl TestWorld {
    /// A standing agent wearing a shirt from `#RLV/Latex`, a chair nearby, and
    /// two groups.
    fn new() -> Result<Self, TestError> {
        let shirt_slot = RlvWearableSlot::from_name("shirt").ok_or("no shirt slot")?;
        let mut inventory = RlvInventoryMirror::new(ROOT);
        inventory.add_folder(SHARED, ROOT, "#RLV", false);
        inventory.add_folder(LATEX, SHARED, "Latex", false);
        inventory.add_item(
            RlvInventoryItem::new(SHIRT, LATEX, "Shirt", RlvItemKind::Clothing).on_slot(shirt_slot),
        );
        inventory.wear(shirt_slot, SHIRT);
        let outfit = inventory.outfit().clone();
        Ok(Self {
            inventory,
            outfit,
            shared: RlvSharedSettings::default(),
            sitting: false,
            flying: false,
            objects: vec![RlvObject::world(CHAIR, [10.0, 10.0, 20.0])],
            groups: vec![
                (BUILDERS, "Builders".to_owned()),
                (BUILDERS_GUILD, "Builders Guild".to_owned()),
            ],
            hover_enabled: true,
            now: 100.0,
            throttle: RlvGroupThrottle::default(),
            camera: RlvCameraView::new(),
        })
    }
}

/// The test world asked on behalf of a command.
struct Asking<'a> {
    /// The world.
    world: &'a TestWorld,
    /// The command.
    current: RlvCurrentCommand,
}

impl RlvActionSource for Asking<'_> {
    fn agent_position(&self) -> [f64; 3] {
        [0.0; 3]
    }

    fn avatar_position(&self, _avatar: Uuid) -> Option<[f64; 3]> {
        None
    }

    fn object_root(&self, object: Uuid) -> Uuid {
        object
    }

    fn is_sitting(&self) -> bool {
        self.world.sitting
    }

    fn has_open_session(&self, _id: Uuid) -> bool {
        false
    }

    fn current_command(&self) -> Option<RlvCurrentCommand> {
        Some(self.current)
    }
}

impl RlvForceWorld for TestWorld {
    type Inventory = RlvInventoryMirror;

    fn ask<T>(&self, current: RlvCurrentCommand, ask: impl FnOnce(&dyn RlvActionSource) -> T) -> T {
        ask(&Asking {
            world: self,
            current,
        })
    }

    fn object(&self, id: Uuid) -> Option<RlvObject> {
        self.objects.iter().find(|object| object.id == id).copied()
    }

    fn is_flying(&self) -> bool {
        self.flying
    }

    fn groups(&self) -> Vec<(Uuid, String)> {
        self.groups.clone()
    }

    fn pelvis_to_foot(&self) -> Option<f32> {
        Some(1.0)
    }

    fn hover_height_enabled(&self) -> bool {
        self.hover_enabled
    }

    fn now(&self) -> f64 {
        self.now
    }

    fn group_throttle(&mut self) -> &mut RlvGroupThrottle {
        &mut self.throttle
    }

    fn worn(&self) -> Option<RlvWornInventory<'_, Self::Inventory>> {
        Some(RlvWornInventory::new(
            &self.inventory,
            &self.outfit,
            &self.shared,
        ))
    }

    fn agent_facts(&self) -> RlvAgentFacts {
        RlvAgentFacts::of(AGENT)
    }

    fn camera_view(&mut self) -> Option<&mut RlvCameraView> {
        Some(&mut self.camera)
    }
}

/// Say `line` as `issuer` in `world`.
fn say(state: &mut RlvState, issuer: Uuid, line: &str, world: &mut TestWorld) -> OwnerSayRun {
    let mut ext = ViewerRlvExt {
        settings: None,
        facts: RlvExtFacts::default(),
    };
    let mut env = RlvEnvironmentSlot::default();
    apply_owner_say(state, issuer, AGENT, line, false, &mut ext, &mut env, world)
}

/// The echo's lines, for asserting outcomes by their words.
fn echo(run: &OwnerSayRun) -> Vec<String> {
    run.echo.iter().map(|(_kind, text)| text.clone()).collect()
}

#[test]
fn unsit_stands_only_a_seated_agent_another_object_does_not_hold() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(&mut state, COLLAR, "@unsit=force", &mut world);
    assert!(run.forced.actions.is_empty(), "standing already");

    world.sitting = true;
    let run = say(&mut state, COLLAR, "@unsit=force", &mut world);
    assert_eq!(run.forced.actions, vec![RlvWorldAction::Stand]);

    // The collar's own `@unsit=n` does not stop its own command; the cuffs'
    // does.
    let run = say(&mut state, COLLAR, "@unsit=n,unsit=force", &mut world);
    assert_eq!(run.forced.actions, vec![RlvWorldAction::Stand]);
    let run = say(&mut state, CUFFS, "@unsit=force", &mut world);
    assert!(run.forced.actions.is_empty());
    Ok(())
}

#[test]
fn a_forced_sit_needs_a_known_volume_and_no_sit_restriction() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        &format!("@sit:{CHAIR}=force"),
        &mut world,
    );
    assert_eq!(run.forced.actions, vec![RlvWorldAction::Sit(CHAIR)]);

    let nowhere = Uuid::from_u128(0x99);
    let run = say(
        &mut state,
        COLLAR,
        &format!("@sit:{nowhere}=force"),
        &mut world,
    );
    assert!(run.forced.actions.is_empty());
    assert!(echo(&run).iter().any(|line| line.contains("bad option")));

    // `@sittp` from the collar does not stop the collar's own sit across the
    // region; `@sit` from the cuffs does.
    let run = say(
        &mut state,
        COLLAR,
        &format!("@sittp=n,sit:{CHAIR}=force"),
        &mut world,
    );
    assert_eq!(run.forced.actions, vec![RlvWorldAction::Sit(CHAIR)]);
    let _held = say(&mut state, CUFFS, "@sit=n", &mut world);
    let run = say(
        &mut state,
        COLLAR,
        &format!("@sit:{CHAIR}=force"),
        &mut world,
    );
    assert!(run.forced.actions.is_empty());
    assert!(echo(&run).iter().any(|line| line.contains("already held")));
    Ok(())
}

#[test]
fn flying_is_forced_unless_another_object_forbids_it() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(&mut state, COLLAR, "@fly=n,fly=force", &mut world);
    assert_eq!(run.forced.actions, vec![RlvWorldAction::Fly(true)]);
    let run = say(&mut state, CUFFS, "@fly:true=force", &mut world);
    assert!(run.forced.actions.is_empty(), "the collar forbids it");
    world.flying = true;
    let run = say(&mut state, CUFFS, "@fly:false=force", &mut world);
    assert_eq!(run.forced.actions, vec![RlvWorldAction::Fly(false)]);
    Ok(())
}

#[test]
fn setgroup_picks_by_name_and_changes_once_a_minute() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        "@setgroup:builders;officer=force",
        &mut world,
    );
    assert_eq!(
        run.forced.actions,
        vec![RlvWorldAction::SetGroup {
            group: Some(BUILDERS),
            role: Some("officer".to_owned()),
        }]
    );
    world.now += 10.0;
    let run = say(&mut state, COLLAR, "@setgroup:none=force", &mut world);
    assert!(run.forced.actions.is_empty());
    assert!(echo(&run).iter().any(|line| line.contains("throttled")));
    world.now += 60.0;
    let run = say(
        &mut state,
        COLLAR,
        "@setgroup:nosuchgroup=force",
        &mut world,
    );
    assert!(echo(&run).iter().any(|line| line.contains("bad option")));
    Ok(())
}

#[test]
fn height_is_adjusted_only_where_the_region_allows_it() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        "@adjustheight:1.25;1;0.1=force",
        &mut world,
    );
    let Some(RlvWorldAction::HoverHeight(height)) = run.forced.actions.first().cloned() else {
        return Err(format!("no height: {:?}", run.forced.actions).into());
    };
    assert!((height - 0.35).abs() < 1e-5, "{height}");
    world.hover_enabled = false;
    let run = say(&mut state, COLLAR, "@adjustheight:10=force", &mut world);
    assert!(run.forced.actions.is_empty());
    assert!(echo(&run).iter().any(|line| line.contains("turned off")));
    Ok(())
}

#[test]
fn a_strip_before_its_lock_happens_and_one_after_does_not() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        "@remoutfit:shirt=force,remoutfit:shirt=n",
        &mut world,
    );
    assert_eq!(run.forced.outfit.clone().finish().take_off, vec![SHIRT]);

    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        "@remoutfit:shirt=n,remoutfit:shirt=force",
        &mut world,
    );
    assert!(run.forced.outfit.is_empty(), "the lock spares the shirt");
    Ok(())
}

#[test]
fn inventory_queries_are_answered_from_the_outfit() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        "@getinv=2222,getpath:shirt=2223",
        &mut world,
    );
    let replies: Vec<(i32, String)> = run
        .replies
        .iter()
        .map(|reply| (reply.channel, reply.message.clone()))
        .collect();
    assert_eq!(
        replies,
        vec![(2222, "Latex".to_owned()), (2223, "Latex".to_owned())]
    );
    Ok(())
}

#[test]
fn an_attachthis_from_an_object_not_yet_worn_waits_for_it() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(&mut state, COLLAR, "@attachthis=force", &mut world);
    assert_eq!(run.forced.delayed, vec!["@attachthis=force".to_owned()]);
    Ok(())
}

#[test]
fn the_camera_force_family_asks_the_camera_and_its_locks() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(&mut state, COLLAR, "@setcam_fov:1=force", &mut world);
    assert_eq!(
        run.forced.actions,
        vec![RlvWorldAction::CameraFov {
            radians: 1.0,
            clamped: false
        }]
    );
    let run = say(
        &mut state,
        COLLAR,
        "@setcam_mode:mouselook=force",
        &mut world,
    );
    assert_eq!(
        run.forced.actions,
        vec![RlvWorldAction::CameraMode(RlvCameraModeRequest::Mouselook)]
    );

    // The cuffs take the camera: only they may set the field of view now.
    let _held = say(&mut state, CUFFS, "@setcam=n", &mut world);
    let run = say(&mut state, COLLAR, "@setcam_fov:1=force", &mut world);
    assert!(run.forced.actions.is_empty());
    let run = say(&mut state, CUFFS, "@setcam_fov:1=force", &mut world);
    assert_eq!(run.forced.actions.len(), 1);

    // So the collar may not pin an offset either; the cuffs may.
    let _run = say(
        &mut state,
        COLLAR,
        "@setcam_eyeoffset:-4/0/2=force",
        &mut world,
    );
    assert_eq!(world.camera.eye_offset(), None);
    let _run = say(
        &mut state,
        CUFFS,
        "@setcam_eyeoffset:-4/0/2=force",
        &mut world,
    );
    assert_eq!(world.camera.eye_offset(), Some([-4.0, 0.0, 2.0]));
    Ok(())
}

#[test]
fn a_forced_focus_needs_something_in_view() -> Result<(), TestError> {
    let mut world = TestWorld::new()?;
    let mut state = RlvState::new();
    let run = say(
        &mut state,
        COLLAR,
        &format!("@setcam_focus:{CHAIR};3=force"),
        &mut world,
    );
    assert_eq!(
        run.forced.actions,
        vec![RlvWorldAction::CameraFocus(RlvCameraFocus {
            target: RlvFocusTarget::Object(CHAIR),
            distance: Some(3.0),
            direction: None,
        })]
    );
    let nowhere = Uuid::from_u128(0x99);
    let run = say(
        &mut state,
        COLLAR,
        &format!("@setcam_focus:{nowhere}=force"),
        &mut world,
    );
    assert!(run.forced.actions.is_empty());
    assert!(echo(&run).iter().any(|line| line.contains("bad option")));
    Ok(())
}
