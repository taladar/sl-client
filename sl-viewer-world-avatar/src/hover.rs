//! The account **hover height**: the offset a resident sets to raise or lower
//! their avatar, taken from the grid and added to where the body is drawn.
//!
//! It is distinct from the shape's `Hover` visual param, which is part of the
//! resolved root drop. The two add, as in the reference
//! (`LLVOAvatar::updateRootPositionAndRotation`).
//!
//! An avatar's offset is the `AppearanceHover` block of its appearance, and an
//! appearance without the block means zero, as from a region that does not
//! support hover height.
//!
//! # Our own avatar
//!
//! Our own offset is the per-avatar setting [`SETTING_HOVER_HEIGHT`], and the
//! block of our own appearance is ignored, as in the reference: OpenSim tells
//! us a change we made only on the next arrival, and Second Life forgets the
//! value between logins. So the viewer keeps it, draws it at once, and sends it
//! once a login and after each change (`drive_own_hover`). The
//! `AgentPreferences` a grid states on arrival are never read back: Second
//! Life's `AgentStateUpdate` says zero every time, also where a teleport has
//! kept a raised avatar raised (aditi, 2026-12-01).
//!
//! Everything that sets the height writes the setting: the Hover Height window,
//! Quick Preferences, the chat command line, and RLV's `@adjustheight` through
//! [`SetHoverHeight`]. While a slider bound to it is dragged the avatar moves
//! along, and the grid hears only where the drag ended.
//!
//! In a region that does not support hover height our avatar stands at zero;
//! the setting is kept for the next region that does.
//!
//! Reference (Firestorm, read-only): `LLVOAvatarSelf::setHoverIfRegionEnabled`,
//! `setHoverOffset` and `sendHoverHeight` (`llvoavatarself.cpp`).

use bevy::prelude::*;
use bevy::ui_widgets::SliderDragState;
use sl_client_bevy::{
    AgentPreferences, AvatarAppearance, Command, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_settings::SettingValue;
use sl_viewer_settings::keys::hover_height::{
    MAX_HOVER_HEIGHT, MIN_HOVER_HEIGHT, SETTING_HOVER_AFFECTS_CAMERA, SETTING_HOVER_HEIGHT,
};
use sl_viewer_settings::{AccountContext, ViewerSettings};
use sl_viewer_ui_widgets::settings_binding::SettingBinding;
use sl_viewer_world_api::{AvatarState, HoverHeightSupport, SetHoverHeight};

use crate::avatars::{PlantedAnchors, replant_body};

/// The settings section of the hover height.
const HOVER_SECTION: &[&str] = &["avatar", "hover"];

/// Declare the hover-height settings — the viewer binary's `REGISTRARS` entry.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        HOVER_SECTION,
        SETTING_HOVER_HEIGHT,
        SettingValue::F32(0.0),
        "setting-desc-AvatarHoverOffsetZ",
    );
    settings.register_in(
        HOVER_SECTION,
        SETTING_HOVER_AFFECTS_CAMERA,
        SettingValue::Bool(false),
        "setting-desc-HoverHeightAffectsCamera",
    );
}

/// `metres` within the range a hover height may have; zero for no number.
const fn held_to_range(metres: f32) -> f32 {
    if metres.is_finite() {
        metres.clamp(MIN_HOVER_HEIGHT, MAX_HOVER_HEIGHT)
    } else {
        0.0
    }
}

/// Learn from each region's `SimulatorFeatures` whether it supports hover
/// height; one that does not say does not.
pub(crate) fn track_hover_support(
    mut events: MessageReader<SlEvent>,
    mut support: ResMut<HoverHeightSupport>,
) {
    for event in events.read() {
        if let SlSessionEvent::SimulatorFeatures(features) = &event.0 {
            let _changed = support.set_if_neq(HoverHeightSupport(Some(
                features.avatar_hover_height_enabled.unwrap_or(false),
            )));
        }
    }
}

/// Store the hover height a [`SetHoverHeight`] asks for.
pub(crate) fn take_hover_requests(
    mut requests: MessageReader<SetHoverHeight>,
    settings: Option<ResMut<ViewerSettings>>,
) {
    let Some(&SetHoverHeight(metres)) = requests.read().last() else {
        return;
    };
    if let Some(mut settings) = settings {
        settings.set_account(
            SETTING_HOVER_HEIGHT,
            SettingValue::F32(held_to_range(metres)),
        );
    }
}

/// What our own hover height follows from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct OwnHover<'w, 's> {
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The stored height.
    settings: Option<Res<'w, ViewerSettings>>,
    /// Where the avatar's settings are kept, if anywhere.
    account: Option<Res<'w, AccountContext>>,
    /// Whether the region supports one.
    support: Res<'w, HoverHeightSupport>,
    /// The bound sliders, for one being dragged.
    sliders: Query<'w, 's, (&'static SettingBinding, &'static SliderDragState)>,
}

impl OwnHover<'_, '_> {
    /// The height our avatar has here, or `None` while the region has not said
    /// whether it supports one or the avatar's settings are not loaded.
    fn target(&self) -> Option<f32> {
        if !self.support.0? {
            return Some(0.0);
        }
        let settings = self.settings.as_deref()?;
        // With nowhere to keep them, there are none to wait for.
        let kept = self
            .account
            .as_deref()
            .is_none_or(|account| account.accounts_base.is_some());
        if kept && !settings.account_loaded() {
            return None;
        }
        let stored = settings.store().get_f32(SETTING_HOVER_HEIGHT).ok()?;
        Some(held_to_range(stored))
    }

    /// Whether a slider of the hover height is being dragged.
    fn dragged(&self) -> bool {
        self.sliders
            .iter()
            .any(|(binding, drag)| drag.dragging && binding.name() == SETTING_HOVER_HEIGHT)
    }
}

/// Stand our own avatar at the stored hover height, and send the grid a height
/// it does not have yet: the first one of the login whatever it is, since the
/// grid may remember another, then each change, except while a slider is still
/// being dragged. A region without support is told only of a height taken back.
pub(crate) fn drive_own_hover(
    own: OwnHover,
    mut state: ResMut<AvatarState>,
    mut anchors: PlantedAnchors,
    mut sent: Local<Option<f32>>,
    mut commands: MessageWriter<SlCommand>,
) {
    let Some((agent, target)) = own.identity.agent_id.zip(own.target()) else {
        return;
    };
    if (state.hover_offset(agent) - target).abs() > f32::EPSILON {
        let lift = state.set_hover_offset(agent, target);
        replant_body(&state, &mut anchors, agent, lift);
    }
    let known = match *sent {
        None => !own.support.enabled(),
        Some(sent) => (sent - target).abs() <= f32::EPSILON,
    };
    if known || own.dragged() {
        return;
    }
    debug!("sending our hover height: {target} m");
    commands.write(SlCommand(Command::SetAgentPreferences(Box::new(
        AgentPreferences {
            hover_height: Some(f64::from(target)),
            ..AgentPreferences::default()
        },
    ))));
    *sent = Some(target);
}

/// The offset an appearance states, in metres up, or `None` for an appearance
/// with no visual params, which is discarded whole.
fn appearance_offset(appearance: &AvatarAppearance) -> Option<f32> {
    appearance.has_visual_params().then(|| {
        appearance
            .hover_height
            .as_ref()
            .map(|hover| hover.z)
            .filter(|metres| metres.is_finite())
            .unwrap_or(0.0)
    })
}

/// Take every other avatar's hover offset from its appearance and re-plant the
/// bodies it moves. Nothing is written while an offset is unchanged. Our own is
/// `drive_own_hover`'s.
pub(crate) fn ingest_hover_offsets(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    mut state: ResMut<AvatarState>,
    mut anchors: PlantedAnchors,
) {
    for event in events.read() {
        let SlSessionEvent::AvatarAppearance(appearance) = &event.0 else {
            continue;
        };
        let agent = appearance.avatar_id;
        if identity.agent_id == Some(agent) {
            continue;
        }
        let Some(offset) = appearance_offset(appearance) else {
            continue;
        };
        if (state.hover_offset(agent) - offset).abs() <= f32::EPSILON {
            continue;
        }
        let lift = state.set_hover_offset(agent, offset);
        debug!("hover offset of {agent}: {offset} m");
        replant_body(&state, &mut anchors, agent, lift);
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use bevy::ui_widgets::SliderDragState;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, AvatarAppearance, Command, SimulatorFeatures, SlCommand, SlEvent, SlIdentity,
        SlSessionEvent, TextureEntry, Uuid, Vector,
    };
    use sl_settings::SettingValue;
    use sl_viewer_settings::ViewerSettings;
    use sl_viewer_settings::keys::hover_height::SETTING_HOVER_HEIGHT;
    use sl_viewer_ui_widgets::settings_binding::SettingBinding;
    use sl_viewer_world_api::{
        AvatarAnchor, AvatarEntities, AvatarInterp, AvatarMotion, AvatarState, HoverHeightSupport,
        SetHoverHeight,
    };

    use super::{
        drive_own_hover, ingest_hover_offsets, register_settings, take_hover_requests,
        track_hover_support,
    };

    /// One of the two avatars, our own where a test logs one in.
    const BYSTANDER: u128 = 7;
    /// The avatar whose appearance arrives.
    const OTHER: u128 = 8;

    /// The agent key of one of the two test avatars.
    fn agent(id: u128) -> AgentKey {
        AgentKey::from(Uuid::from_u128(id))
    }

    /// An app running the ingest, with both avatars spawned at the origin and
    /// dead-reckoned. Returns the two anchors, the bystander's first.
    fn app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_message::<SlEvent>();
        app.init_resource::<AvatarState>();
        app.init_resource::<SlIdentity>();
        app.add_systems(Update, ingest_hover_offsets);
        let [bystander, other] = [BYSTANDER, OTHER].map(|id| {
            let object =
                sl_viewer_world_objects::objects::fixture_object(sl_client_bevy::pcode::AVATAR);
            let motion = AvatarMotion::from_object(&object, true);
            let interp = AvatarInterp::seeded(&motion, 0.0, Vec3::ZERO);
            let world = app.world_mut();
            let anchor = world
                .spawn((Transform::default(), AvatarAnchor, interp))
                .id();
            let label = world.spawn_empty().id();
            let _previous = world
                .resource_mut::<AvatarState>()
                .objects
                .insert(agent(id), AvatarEntities { anchor, label });
            anchor
        });
        (app, bystander, other)
    }

    /// Deliver `event` and run a frame.
    fn deliver(app: &mut App, event: SlSessionEvent) {
        let _written = app.world_mut().write_message(SlEvent(event));
        app.update();
    }

    /// An appearance of avatar `id` with `params` visual params and the
    /// `AppearanceHover` block `hover`.
    fn appearance(id: u128, params: usize, hover: Option<f32>) -> SlSessionEvent {
        SlSessionEvent::AvatarAppearance(Box::new(AvatarAppearance {
            avatar_id: agent(id),
            is_trial: false,
            texture_entry: TextureEntry { faces: Vec::new() },
            visual_params: vec![128; params],
            appearance_version: None,
            cof_version: None,
            appearance_flags: None,
            hover_height: hover.map(|z| Vector { x: 0.0, y: 0.0, z }),
            attachments: Vec::new(),
        }))
    }

    /// How high the anchor stands, after checking the dead-reckoner's
    /// interpolation agrees, as it writes the anchor from that every frame.
    fn height(app: &App, anchor: Entity) -> Option<f32> {
        let transform = app.world().get::<Transform>(anchor)?;
        let interp = app.world().get::<AvatarInterp>(anchor)?;
        assert_eq!(interp.rendered_translation, transform.translation);
        assert_eq!(interp.target_translation, transform.translation);
        Some(transform.translation.y)
    }

    /// An avatar stands at the height its appearance states, and back at zero
    /// when a later appearance states none. One with no visual params, or one
    /// of another avatar, changes nothing.
    #[test]
    fn an_avatar_follows_its_appearance() {
        let (mut app, bystander, other) = app();
        deliver(&mut app, appearance(OTHER, 218, Some(0.5)));
        assert_eq!(height(&app, other), Some(0.5));
        assert_eq!(height(&app, bystander), Some(0.0));
        deliver(&mut app, appearance(OTHER, 0, None));
        assert_eq!(height(&app, other), Some(0.5));
        deliver(&mut app, appearance(OTHER, 218, None));
        assert_eq!(height(&app, other), Some(0.0));
    }

    /// [`app`] with the bystander as our own avatar, its settings loaded and
    /// the systems that drive its height. Returns our own anchor.
    fn own_app() -> (App, Entity) {
        let (mut app, own, _other) = app();
        app.insert_resource(SlIdentity {
            agent_id: Some(agent(BYSTANDER)),
            ..SlIdentity::default()
        });
        let mut settings = ViewerSettings::declared_for_test(&[register_settings]);
        settings.mark_account_loaded_for_test();
        app.insert_resource(settings)
            .init_resource::<HoverHeightSupport>()
            .add_message::<SetHoverHeight>()
            .add_message::<SlCommand>()
            .add_systems(
                Update,
                (track_hover_support, take_hover_requests, drive_own_hover).chain(),
            );
        (app, own)
    }

    /// A region's features, stating whether it supports hover height.
    fn features(supported: Option<bool>) -> SlSessionEvent {
        SlSessionEvent::SimulatorFeatures(Box::new(SimulatorFeatures {
            avatar_hover_height_enabled: supported,
            ..SimulatorFeatures::default()
        }))
    }

    /// Store `metres` as a slider does, and run a frame.
    fn set(app: &mut App, metres: f32) {
        app.world_mut()
            .resource_mut::<ViewerSettings>()
            .set_account(SETTING_HOVER_HEIGHT, SettingValue::F32(metres));
        app.update();
    }

    /// The hover heights sent since the last call, in millimetres.
    fn sent(app: &mut App) -> Vec<String> {
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .filter_map(|SlCommand(command)| match command {
                Command::SetAgentPreferences(preferences) => preferences.hover_height,
                _other => None,
            })
            .map(|metres| format!("{metres:.3}"))
            .collect()
    }

    /// Our own height is the stored one, not our appearance's. It is sent once
    /// the region has said it takes one, whatever it is, and then once for each
    /// change, held to 3 m.
    #[test]
    fn our_own_height_is_the_stored_one_and_is_sent_once() {
        let (mut app, own) = own_app();
        set(&mut app, 0.25);
        assert_eq!(height(&app, own), Some(0.0), "the region has not said");
        deliver(&mut app, features(Some(true)));
        assert_eq!(height(&app, own), Some(0.25));
        deliver(&mut app, appearance(BYSTANDER, 218, Some(1.0)));
        assert_eq!(height(&app, own), Some(0.25));
        assert_eq!(sent(&mut app), vec!["0.250"]);
        app.world_mut().write_message(SetHoverHeight(9.0));
        app.update();
        app.update();
        assert_eq!(height(&app, own), Some(3.0));
        assert_eq!(sent(&mut app), vec!["3.000"]);
    }

    /// A height of zero is sent too at login, as the grid may hold another.
    #[test]
    fn a_zero_height_is_sent_at_login() {
        let (mut app, _own) = own_app();
        deliver(&mut app, features(Some(true)));
        app.update();
        assert_eq!(sent(&mut app), vec!["0.000"]);
    }

    /// A dragged slider moves the avatar, and only where it is let go is sent.
    #[test]
    fn a_drag_sends_only_where_it_ends() {
        let (mut app, own) = own_app();
        deliver(&mut app, features(Some(true)));
        assert_eq!(sent(&mut app), vec!["0.000"]);
        let mut drag = SliderDragState::default();
        drag.dragging = true;
        let slider = app
            .world_mut()
            .spawn((SettingBinding::account(SETTING_HOVER_HEIGHT), drag))
            .id();
        for metres in [0.25, 0.5, 0.75] {
            set(&mut app, metres);
            assert_eq!(height(&app, own), Some(metres));
        }
        assert_eq!(sent(&mut app), Vec::<String>::new());
        if let Some(mut drag) = app.world_mut().get_mut::<SliderDragState>(slider) {
            drag.dragging = false;
        }
        app.update();
        app.update();
        assert_eq!(sent(&mut app), vec!["0.750"]);
    }

    /// Where the region takes no hover height we stand at zero, the grid is
    /// told only of a height taken back, and the stored one returns with a
    /// region that takes it.
    #[test]
    fn a_region_without_support_stands_us_at_zero() {
        let (mut app, own) = own_app();
        set(&mut app, 0.5);
        deliver(&mut app, features(None));
        assert_eq!(height(&app, own), Some(0.0));
        assert_eq!(sent(&mut app), Vec::<String>::new());
        deliver(&mut app, features(Some(true)));
        assert_eq!(height(&app, own), Some(0.5));
        deliver(&mut app, features(Some(false)));
        assert_eq!(height(&app, own), Some(0.0));
        assert_eq!(sent(&mut app), vec!["0.500", "0.000"]);
    }

    /// The offset lowers both drops an anchor is placed by: the standing one,
    /// resolved or at rest, and the seated one. A sphere has no seat drop and
    /// stays where its seat puts it.
    #[test]
    fn the_offset_is_taken_off_the_standing_and_seated_drops() {
        let mut state = AvatarState::default();
        let lift = state.set_hover_offset(agent(OTHER), 0.5);
        assert_eq!(lift.to_bits(), 0.5_f32.to_bits());
        assert_eq!(
            state.plant_drop(agent(OTHER), 1.0).to_bits(),
            0.5_f32.to_bits()
        );
        let _previous = state.root_drops.insert(agent(OTHER), 2.0);
        assert_eq!(
            state.plant_drop(agent(OTHER), 1.0).to_bits(),
            1.5_f32.to_bits()
        );

        let mut world = World::new();
        let anchor = world.spawn_empty().id();
        let label = world.spawn_empty().id();
        let _previous = state
            .objects
            .insert(agent(OTHER), AvatarEntities { anchor, label });
        let object =
            sl_viewer_world_objects::objects::fixture_object(sl_client_bevy::pcode::AVATAR);
        let _previous = state.seated.insert(
            agent(OTHER),
            sl_viewer_world_api::SeatedTarget {
                seat: object.scoped_parent_id(),
                offset: Transform::default(),
            },
        );
        let seat_drops = |state: &AvatarState| -> Vec<u32> {
            state
                .seated_placements()
                .map(|(_, _, _, drop)| drop.to_bits())
                .collect()
        };
        assert_eq!(seat_drops(&state), vec![0.0_f32.to_bits()]);
        let _previous = state.seat_drops.insert(agent(OTHER), 1.0);
        assert_eq!(seat_drops(&state), vec![0.5_f32.to_bits()]);
    }
}
