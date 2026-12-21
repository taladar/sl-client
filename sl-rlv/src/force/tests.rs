//! The `=force` grammar and the force-wear planner.

use pretty_assertions::assert_eq;
use uuid::Uuid;

use super::{
    RlvAttachRequest, RlvForceAction, RlvForceWear, RlvGenericOption, RlvGroupChoice,
    RlvGroupThrottle, RlvHeightAdjust, RlvOutfitChange, RlvOutfitPlan, RlvOutfitPlanner,
    RlvTeleport, RlvTeleportTarget, RlvWearContext, pick_by_prefix, plan_outfit_action,
};
use crate::inventory::{RlvOutfitAction, RlvSharedInventory, RlvSharedSettings};
use crate::locks::{RlvFolderLockSource, RlvLocks, RlvWornAttachment};
use crate::query::{RlvAttachGroup, RlvAttachmentPoint, RlvPathTarget, RlvWearableSlot};
use crate::state::{RlvOutcome, RlvState};
use crate::test_fixture::{Inventory, ROOT};
use crate::worn::{RlvOutfit, RlvWornInventory};
use crate::{RlvCommand, parse_chat_line};

/// A boxed error so tests can use `?` instead of the disallowed `unwrap`.
type TestError = Box<dyn core::error::Error>;

/// The restricting object.
const COLLAR: Uuid = Uuid::from_u128(1);

/// Shorthand for a fixture id.
const fn id(value: u128) -> Uuid {
    Uuid::from_u128(value)
}

/// The one command of `line`.
fn command(line: &str) -> Result<RlvCommand, TestError> {
    commands(line)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no command in {line}").into())
}

/// Every command of `line`.
fn commands(line: &str) -> Result<Vec<RlvCommand>, TestError> {
    parse_chat_line(line)
        .ok_or_else(|| format!("not an RLV line: {line}"))?
        .into_iter()
        .map(|parsed| parsed.map_err(|error| format!("{error:?}").into()))
        .collect()
}

/// What `line` asks for.
fn parse(line: &str) -> Result<Result<Option<RlvForceAction>, RlvOutcome>, TestError> {
    Ok(RlvForceAction::parse(&command(line)?))
}

/// The point `name` spells.
fn point(name: &str) -> Result<RlvAttachmentPoint, TestError> {
    RlvAttachmentPoint::from_name(name).ok_or_else(|| format!("no point {name}").into())
}

#[test]
fn sitting_and_standing_parse_as_the_reference_reads_them() -> Result<(), TestError> {
    assert_eq!(parse("@unsit=force")?, Ok(Some(RlvForceAction::Unsit)));
    assert_eq!(parse("@unsit:x=force")?, Err(RlvOutcome::FailedOption));
    let target = "4d0b5e23-1c39-4d3a-8f2b-0e7c1d2a3b4c";
    assert_eq!(
        parse(&format!("@sit:{target}=force"))?,
        Ok(Some(RlvForceAction::Sit(Uuid::parse_str(target)?)))
    );
    assert_eq!(
        parse("@sit:00000000-0000-0000-0000-000000000000=force")?,
        Ok(Some(RlvForceAction::SitGround)),
        "a nil target sits on the ground"
    );
    assert_eq!(parse("@sit=force")?, Err(RlvOutcome::FailedOption));
    assert_eq!(
        parse("@sitground=force")?,
        Ok(Some(RlvForceAction::SitGround))
    );
    Ok(())
}

#[test]
fn tpto_takes_a_global_point_or_a_named_region() -> Result<(), TestError> {
    assert_eq!(
        parse("@tpto:256020/256040/30=force")?,
        Ok(Some(RlvForceAction::Teleport(RlvTeleport {
            target: RlvTeleportTarget::Global([256_020.0, 256_040.0, 30.0]),
            look_at: None,
        })))
    );
    let Ok(Some(RlvForceAction::Teleport(named))) = parse("@tpto:Some Region/128/64/22;0=force")?
    else {
        return Err("a named teleport did not parse".into());
    };
    assert_eq!(
        named.target,
        RlvTeleportTarget::Region {
            name: "some region".to_owned(),
            position: [128.0, 64.0, 22.0],
        }
    );
    assert_eq!(named.look_at, Some([1.0, 0.0, 0.0]));
    assert_eq!(
        parse("@tpto:region/1/2=force")?,
        Err(RlvOutcome::FailedOption)
    );
    assert_eq!(
        parse("@tpto:1/2/3;east=force")?,
        Err(RlvOutcome::FailedOption)
    );
    assert_eq!(parse("@tpto=force")?, Err(RlvOutcome::FailedOption));
    Ok(())
}

#[test]
fn fly_group_and_height_options() -> Result<(), TestError> {
    assert_eq!(parse("@fly=force")?, Ok(Some(RlvForceAction::Fly(true))));
    assert_eq!(
        parse("@fly:false=force")?,
        Ok(Some(RlvForceAction::Fly(false)))
    );
    assert_eq!(parse("@fly:0=force")?, Ok(Some(RlvForceAction::Fly(false))));
    assert_eq!(parse("@fly:2=force")?, Err(RlvOutcome::FailedOption));

    assert_eq!(
        parse("@setgroup:none=force")?,
        Ok(Some(RlvForceAction::SetGroup {
            group: RlvGroupChoice::None,
            role: None,
        }))
    );
    assert_eq!(
        parse("@setgroup:the club;officer=force")?,
        Ok(Some(RlvForceAction::SetGroup {
            group: RlvGroupChoice::Name("the club".to_owned()),
            role: Some("officer".to_owned()),
        }))
    );
    assert_eq!(
        parse("@setgroup:a;b;c=force")?,
        Err(RlvOutcome::FailedOption)
    );

    assert_eq!(
        parse("@adjustheight:25=force")?,
        Ok(Some(RlvForceAction::AdjustHeight(RlvHeightAdjust {
            pelvis_to_foot: 0.0,
            multiplier: 0.0,
            offset: 0.25,
        })))
    );
    let Ok(Some(RlvForceAction::AdjustHeight(scaled))) = parse("@adjustheight:1.1;0.5;0.1=force")?
    else {
        return Err("a scaled height did not parse".into());
    };
    assert!((scaled.hover_height(1.0) - 0.15).abs() < 1e-5);
    assert!((scaled.hover_height(-10.0) - 2.0).abs() < 1e-5, "clamped");
    assert_eq!(parse("@adjustheight=force")?, Err(RlvOutcome::FailedOption));
    Ok(())
}

#[test]
fn the_force_wear_keywords_map_to_action_scope_and_context() -> Result<(), TestError> {
    let wear = |line: &str| -> Result<RlvForceWear, TestError> {
        match parse(line)? {
            Ok(Some(RlvForceAction::Wear(wear))) => Ok(wear),
            other => Err(format!("{line}: {other:?}").into()),
        }
    };
    let folder = |action, subtree, path: &str| RlvForceWear {
        action,
        subtree,
        context: RlvWearContext::Folder,
        path: path.to_owned(),
    };
    assert_eq!(
        wear("@attach:a=force")?,
        folder(RlvOutfitAction::Replace, false, "a")
    );
    assert_eq!(
        wear("@attachall:a=force")?,
        folder(RlvOutfitAction::Replace, true, "a")
    );
    assert_eq!(
        wear("@attachover:a=force")?,
        folder(RlvOutfitAction::Add, false, "a")
    );
    assert_eq!(
        wear("@attachallover:a=force")?,
        folder(RlvOutfitAction::Add, true, "a")
    );
    assert_eq!(
        wear("@addoutfitallover:a=force")?,
        folder(RlvOutfitAction::Add, true, "a")
    );
    assert_eq!(
        wear("@attachalloverorreplace:a=force")?,
        folder(RlvOutfitAction::Replace, true, "a")
    );
    assert_eq!(
        wear("@detachall:a=force")?,
        folder(RlvOutfitAction::Remove, true, "a")
    );
    assert_eq!(
        wear("@attachthisover:skull=force")?,
        RlvForceWear {
            action: RlvOutfitAction::Add,
            subtree: false,
            context: RlvWearContext::Object(RlvPathTarget::Point(point("skull")?)),
            path: String::new(),
        }
    );
    assert_eq!(
        wear("@detachallthis=force")?,
        RlvForceWear {
            action: RlvOutfitAction::Remove,
            subtree: true,
            context: RlvWearContext::Object(RlvPathTarget::Issuer),
            path: String::new(),
        }
    );
    assert_eq!(
        parse("@attachthis:nowhere=force")?,
        Err(RlvOutcome::FailedOption)
    );
    assert_eq!(
        parse("@detach:skull=force")?,
        Ok(Some(RlvForceAction::Detach("skull".to_owned())))
    );
    assert_eq!(
        parse("@remoutfit=force")?,
        Ok(Some(RlvForceAction::RemoveOutfit(String::new())))
    );
    assert_eq!(parse("@setcam_fov:1=force")?, Ok(None), "not this module's");
    Ok(())
}

#[test]
fn a_generic_option_reads_slot_point_id_folder_then_group() -> Result<(), TestError> {
    let inventory = Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x11, id(0x10), "Arms")
        .folder(0x12, id(0x10), "Shirt things");
    let settings = RlvSharedSettings::default();
    let shared = RlvSharedInventory::new(&inventory, &settings);
    let read = |option: &str| RlvGenericOption::resolve(option, &shared);
    assert_eq!(read(""), RlvGenericOption::Empty);
    assert_eq!(
        read("shirt"),
        RlvGenericOption::Slot(RlvWearableSlot::from_name("shirt").ok_or("slot")?)
    );
    assert_eq!(read("skull"), RlvGenericOption::Point(point("skull")?));
    assert_eq!(
        read("arms"),
        RlvGenericOption::Folder(id(0x11)),
        "a folder beats a group"
    );
    assert_eq!(read("legs"), RlvGenericOption::Group(RlvAttachGroup::Legs));
    assert_eq!(read("whatever"), RlvGenericOption::Other);
    Ok(())
}

#[test]
fn names_match_exactly_first_then_the_last_prefix() {
    let groups = [
        (id(1), "Club".to_owned()),
        (id(2), "Club Officers".to_owned()),
        (id(3), "Club House".to_owned()),
    ];
    let pick = |name: &str| RlvGroupChoice::Name(name.to_owned()).pick(&groups);
    assert_eq!(pick("club"), Some(Some(id(1))));
    assert_eq!(
        pick("club "),
        Some(Some(id(3))),
        "the last partial match wins"
    );
    assert_eq!(pick("bar"), None);
    assert_eq!(
        RlvGroupChoice::Id(id(9)).pick(&groups),
        None,
        "not a member"
    );
    assert_eq!(RlvGroupChoice::None.pick(&groups), Some(None));
    assert_eq!(
        pick_by_prefix([(id(5), "Officer"), (id(6), "Owners")], "o"),
        Some(id(6))
    );
}

#[test]
fn the_group_throttle_allows_one_a_minute_and_one_more_for_the_lock_owner() {
    let mut throttle = RlvGroupThrottle::default();
    assert!(throttle.check(0.0, COLLAR, false));
    assert!(!throttle.check(10.0, COLLAR, false));
    assert!(
        throttle.check(20.0, COLLAR, true),
        "the lock owner's extra change"
    );
    assert!(!throttle.check(30.0, COLLAR, true), "only one");
    assert!(throttle.check(81.0, COLLAR, false));
}

/// A planner over the fixture, adding to `plan`.
fn planner_for<'plan>(
    locks: &'plan RlvLocks,
    inventory: &'plan Inventory,
    settings: &'plan RlvSharedSettings,
    plan: &'plan mut RlvOutfitPlan,
) -> RlvOutfitPlanner<'plan, Inventory, Inventory> {
    RlvOutfitPlanner::new(
        locks,
        inventory,
        RlvSharedInventory::new(inventory, settings),
        plan,
    )
}

/// The outfit the planner tests dress and strip.
///
/// ```text
/// #RLV
///   Latex (0x12)         Catsuit [undershirt] 0x20, Gloves (left hand) 0x21
///     +Extras (0x14)     Belt (pelvis) 0x23
///   Strip (0x16)         Collar nostrip (neck) 0x24, Shirt [shirt] 0x25
/// worn: Old shirt [undershirt] 0x30, Glove (left hand) 0x31 on root 0x91,
///       Collar on root 0x94, Shirt 0x25
/// ```
fn wardrobe() -> Inventory {
    Inventory::new()
        .folder(0x10, ROOT, "#RLV")
        .folder(0x12, id(0x10), "Latex")
        .folder(0x14, id(0x12), "+Extras")
        .folder(0x16, id(0x10), "Strip")
        .folder(0x18, ROOT, "Clothes")
        .clothing(0x20, id(0x12), "Catsuit", "undershirt")
        .object(0x21, id(0x12), "Gloves (left hand)")
        .object(0x23, id(0x14), "Belt (pelvis)")
        .object(0x24, id(0x16), "Collar nostrip (neck)")
        .clothing(0x25, id(0x16), "Shirt", "shirt")
        .clothing(0x30, id(0x18), "Old shirt", "undershirt")
        .object(0x31, id(0x18), "Glove (left hand)")
        .worn(0x30, "undershirt")
        .worn(0x25, "shirt")
        .attached(0x91, "left hand", 0x31)
        .attached(0x94, "neck", 0x24)
}

#[test]
fn wearing_a_folder_replaces_and_its_plus_folder_adds() -> Result<(), TestError> {
    let inventory = wardrobe();
    let settings = RlvSharedSettings::default();
    let locks = RlvState::new().locks();
    let mut plan = RlvOutfitPlan::default();
    let mut planner = planner_for(&locks, &inventory, &settings, &mut plan);
    planner.force_folder(id(0x12), RlvOutfitAction::Replace, true);
    let change = plan.finish();
    assert_eq!(
        change.take_off,
        vec![id(0x30)],
        "the catsuit replaces the old shirt"
    );
    assert_eq!(change.wear, vec![id(0x20)]);
    assert_eq!(
        change.attach,
        vec![
            RlvAttachRequest {
                item: id(0x21),
                point: Some(point("left hand")?),
                add: false,
            },
            RlvAttachRequest {
                item: id(0x23),
                point: Some(point("pelvis")?),
                add: true,
            },
        ]
    );
    assert!(change.detach.is_empty(), "the simulator replaces on attach");
    Ok(())
}

#[test]
fn stripping_a_folder_spares_nostrip_and_locked_items() -> Result<(), TestError> {
    let inventory = wardrobe();
    let settings = RlvSharedSettings::default();

    let free = RlvState::new().locks();
    let mut plan = RlvOutfitPlan::default();
    let mut planner = planner_for(&free, &inventory, &settings, &mut plan);
    planner.force_folder(id(0x16), RlvOutfitAction::Remove, false);
    let change = plan.finish();
    assert_eq!(change.take_off, vec![id(0x25)]);
    assert!(change.detach.is_empty(), "the collar is nostrip");

    let mut state = RlvState::new();
    for parsed in commands("@remoutfit:shirt=n")? {
        let _outcome = state.apply(COLLAR, &parsed);
    }
    let locked = state.locks();
    let mut plan = RlvOutfitPlan::default();
    let mut planner = planner_for(&locked, &inventory, &settings, &mut plan);
    planner.force_folder(id(0x16), RlvOutfitAction::Remove, false);
    assert!(plan.finish().is_empty(), "a locked shirt stays on");
    Ok(())
}

#[test]
fn a_detach_then_reattach_on_one_line_nets_out() -> Result<(), TestError> {
    let inventory = wardrobe()
        .folder(0x40, id(0x10), "Hands")
        .object(0x41, id(0x40), "Glove (left hand)")
        .attached(0x92, "left hand", 0x41);
    let settings = RlvSharedSettings::default();
    let locks = RlvState::new().locks();
    let mut plan = RlvOutfitPlan::default();
    let mut planner = planner_for(&locks, &inventory, &settings, &mut plan);
    planner.force_detach_point(point("left hand")?);
    planner.force_folder(id(0x40), RlvOutfitAction::Replace, false);
    let change = plan.finish();
    assert_eq!(
        change
            .detach
            .iter()
            .map(|worn| worn.root)
            .collect::<Vec<_>>(),
        vec![id(0x91)],
        "the re-worn glove is not detached"
    );
    assert_eq!(change.attach.len(), 1);
    Ok(())
}

#[test]
fn an_add_locked_folder_wears_nothing() -> Result<(), TestError> {
    let inventory = wardrobe().resolves(RlvFolderLockSource::SharedPath("latex".to_owned()), 0x12);
    let settings = RlvSharedSettings::default();
    let mut state = RlvState::new();
    for parsed in commands("@attachallthis:latex=n")? {
        let _outcome = state.apply(COLLAR, &parsed);
    }
    let locks = state.locks();
    let mut plan = RlvOutfitPlan::default();
    let mut planner = planner_for(&locks, &inventory, &settings, &mut plan);
    planner.force_folder(id(0x12), RlvOutfitAction::Replace, true);
    assert!(plan.finish().is_empty());
    Ok(())
}

/// The wardrobe's worn attachments and wearables as an [`RlvOutfit`].
fn wardrobe_outfit() -> Result<RlvOutfit, TestError> {
    let mut outfit = RlvOutfit::new();
    outfit.attach(RlvWornAttachment::new(
        id(0x91),
        point("left hand")?,
        Some(id(0x31)),
    ));
    outfit.attach(RlvWornAttachment::new(
        id(0x94),
        point("neck")?,
        Some(id(0x24)),
    ));
    let undershirt = RlvWearableSlot::from_name("undershirt").ok_or("no undershirt")?;
    let shirt = RlvWearableSlot::from_name("shirt").ok_or("no shirt")?;
    outfit.wear(undershirt, id(0x30));
    outfit.wear(shirt, id(0x25));
    Ok(outfit)
}

/// Plan every command of `line` from `issuer` against no locks, answering
/// each command's outcome and the change they add up to.
fn plan_line(
    line: &str,
    issuer: Uuid,
    outfit: &RlvOutfit,
) -> Result<(Vec<Option<RlvOutcome>>, RlvOutfitChange), TestError> {
    let inventory = wardrobe();
    let settings = RlvSharedSettings::default();
    let worn = RlvWornInventory::new(&inventory, outfit, &settings);
    let locks = RlvState::new().locks();
    let mut plan = RlvOutfitPlan::default();
    let mut outcomes = Vec::new();
    for parsed in commands(line)? {
        let action = RlvForceAction::parse(&parsed)
            .map_err(|outcome| format!("{outcome:?}"))?
            .ok_or("not a force action")?;
        outcomes.push(plan_outfit_action(
            &action, issuer, &locks, &worn, &mut plan,
        ));
    }
    Ok((outcomes, plan.finish()))
}

#[test]
fn the_outfit_commands_of_a_line_plan_one_change() -> Result<(), TestError> {
    let outfit = wardrobe_outfit()?;
    // A folder by path; then a detach of every point, which spares the
    // nostrip collar; then a strip of the shirt layer.
    let (outcomes, change) = plan_line(
        "@attach:latex=force,remattach=force,remoutfit:shirt=force",
        COLLAR,
        &outfit,
    )?;
    assert_eq!(outcomes, vec![Some(RlvOutcome::Success); 3]);
    assert_eq!(
        change
            .detach
            .iter()
            .map(|worn| worn.root)
            .collect::<Vec<_>>(),
        vec![id(0x91)]
    );
    assert_eq!(change.take_off, vec![id(0x30), id(0x25)]);
    assert_eq!(change.wear, vec![id(0x20)]);
    Ok(())
}

#[test]
fn a_folder_option_that_reads_as_a_slot_is_not_a_folder() -> Result<(), TestError> {
    let outfit = wardrobe_outfit()?;
    let (outcomes, change) =
        plan_line("@attach:shirt=force,remoutfit:neck=force", COLLAR, &outfit)?;
    assert_eq!(
        outcomes,
        vec![
            Some(RlvOutcome::FailedOption),
            Some(RlvOutcome::FailedOption)
        ]
    );
    assert!(change.is_empty());
    Ok(())
}

#[test]
fn attachthis_waits_for_an_issuer_not_yet_worn_and_detachme_ignores_nostrip()
-> Result<(), TestError> {
    let outfit = wardrobe_outfit()?;
    let (outcomes, _change) = plan_line("@attachthis=force", id(0x99), &outfit)?;
    assert_eq!(outcomes, vec![Some(RlvOutcome::SuccessDelayed)]);
    // The collar is nostrip, but it may take itself off.
    let (outcomes, change) = plan_line("@detachme=force", id(0x94), &outfit)?;
    assert_eq!(outcomes, vec![Some(RlvOutcome::Success)]);
    assert_eq!(
        change
            .detach
            .iter()
            .map(|worn| worn.root)
            .collect::<Vec<_>>(),
        vec![id(0x94)]
    );
    // Strip the issuer's own folder.
    let (_outcomes, change) = plan_line("@detachthis=force", id(0x94), &outfit)?;
    assert!(change.detach.is_empty(), "nostrip holds for detachthis");
    let (outcomes, _change) = plan_line(
        "@sit:00000000-0000-0000-0000-000000000005=force",
        COLLAR,
        &outfit,
    )?;
    assert_eq!(outcomes, vec![None], "a sit is not the outfit's");
    Ok(())
}
