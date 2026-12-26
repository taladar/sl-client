//! The input **action map** (`viewer-input-action-map`): named actions and a
//! per-mode binding-profile system that replaces the hardcoded keys in
//! [`crate::movement`] and [`crate::camera`].
//!
//! # The two axes, and where this one sits
//!
//! [`crate::input_context`] owns the *focus* axis — who receives input at all
//! (the world, a UI widget, a text field), via `world_has_keyboard`. This
//! module owns the *mode* axis, Firestorm's `keys.xml` **modes**
//! (`MODE_THIRD_PERSON` / `MODE_FIRST_PERSON` / …): what a physical key *does*
//! once the world has the keyboard. The two compose — a key only reaches an
//! action when the world owns the keyboard *and* the active mode's profile binds
//! it.
//!
//! # The model
//!
//! - **Named actions.** [`Action`] is the closed set of viewer actions the
//!   camera and avatar-movement systems consume. A system asks "is
//!   [`Action::MoveForward`] held?" rather than "is `W` down?", so the physical
//!   key is a rebindable detail (`viewer-input-rebinding-ui` /
//!   `-persistence` build the editor and the disk layer on top of this).
//! - **Per-mode profiles.** `InputBindings` holds one `BindingProfile` per
//!   `InputMode`, mirroring the per-mode blocks of the reference's `keys.xml`.
//!   One physical key means different things in third-person vs. flycam — `W`
//!   walks the avatar in third person and slides the *camera* in flycam, where
//!   it resolves to [`Action::FlycamForward`] rather than
//!   [`Action::MoveForward`].
//! - **Many-to-one bindings.** A profile is a `key -> target` map, so several
//!   keys can drive one action (both `W` and `↑` → [`Action::MoveForward`]); a
//!   key resolves to exactly one action in a given mode.
//! - **Dynamic binding targets.** A binding's target is `BindingTarget`, an
//!   **open** model: an [`Action`] from the mode's profile, or a **gesture**
//!   (`viewer-input-gesture-bindings`), a dynamic entry the profile does not
//!   hold. An active gesture's asset names its own key and modifiers, and the
//!   gesture runtime publishes those chords as [`GestureKeyBindings`]; a chord
//!   one of them binds resolves to `BindingTarget::Gesture` in every mode,
//!   ahead of the profile, as the reference's `triggerGesture` takes a key
//!   before `keys.xml` sees it (`LLViewerInput::scanKey` skips a key the UI or
//!   a gesture handled).
//!
//! # Resolution
//!
//! `update_action_input` rebuilds a `ButtonInput<Action>` resource each frame
//! from the physical `ButtonInput<KeyCode>` and the active mode's profile, so a
//! consumer reads actions with the same `pressed` / `just_pressed` /
//! `just_released` interface it would read keys with. When the world does not own
//! the keyboard (a focused UI), every action reads released — the gate lives here
//! once rather than as a run-condition on every movement / camera system.
//!
//! `dispatch_gesture_keys` writes each press and release of a chord resolving
//! to a gesture as a [`GestureKeyInput`] for the runtime, after the menu
//! accelerators have had the keystroke (a chord a menu entry took is not a
//! gesture's, as in the reference's `LLViewerWindow::handleKey`). Unlike an
//! action, a gesture key also reaches past a focused UI where the reference's
//! does: a function key fires its gesture over a text field or a widget, and a
//! `Ctrl` / `Alt` chord over a widget, since neither is typed text.
//!
//! Reference (Firestorm, read-only): `indra/newview/llviewerinput.cpp/h` (the
//! keybinding table and its `keys.xml`), `indra/llwindow/llkeyboard`,
//! `indra/newview/llviewerwindow.cpp` (`handleKey`, `handleKeyUp`).

use std::collections::HashMap;

use bevy::prelude::*;

use sl_viewer_ui_widgets::menu_accel::{FiredAccelerators, MenuAcceleratorDispatch};
use sl_viewer_world_api::{
    GestureKeyBindings, GestureKeyDispatch, GestureKeyInput, InputContext, KeyChord, KeyMask,
};

/// A named viewer action a binding can drive — the stable target the camera and
/// avatar-movement systems consume instead of a raw key.
///
/// The `Move*` actions always drive the **avatar** ([`crate::movement`]), in
/// every mode — flycam included, as in the reference, whose flycam moves the
/// camera on the 6-DOF device and leaves the keyboard's movement keys on the
/// avatar. The `Flycam*` actions translate the free camera
/// ([`crate::camera`]) and are bound only in the flycam profile, on keys
/// that profile does not also give the avatar, so one key never moves both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// Walk the avatar forward.
    MoveForward,
    /// Walk the avatar back.
    MoveBackward,
    /// Turn the avatar left (strafe left in mouselook).
    MoveLeft,
    /// Turn the avatar right (strafe right in mouselook).
    MoveRight,
    /// Ascend (fly up, or a held take-off).
    MoveUp,
    /// Descend (fly down).
    MoveDown,
    /// Slide the flycam forward along its view.
    FlycamForward,
    /// Slide the flycam back along its view.
    FlycamBackward,
    /// Slide the flycam left.
    FlycamLeft,
    /// Slide the flycam right.
    FlycamRight,
    /// Raise the flycam.
    FlycamUp,
    /// Lower the flycam.
    FlycamDown,
    /// Run / move fast (a held modifier, not a toggle): runs the avatar, and
    /// speeds the flycam up while it is moving.
    Run,
    /// Toggle flight on the avatar.
    ToggleFly,
    /// Enter or leave first-person **mouselook**.
    ToggleMouselook,
    /// Enter or leave the free **flycam**.
    ToggleFlycam,
    /// **Sit down** on the ground, or **stand up** from any sit — the
    /// reference's `toggle_sit`. Like the reference's, it is bound to no key by
    /// default: its `Alt+Shift+S` is the accelerator on Avatar ▸ Movement ▸
    /// Sit Down / Stand Up, and the action is here so a key can be bound to it
    /// (the reference lists it in its rebinding table as *Sit/Stand*).
    ToggleSit,
}

impl Action {
    /// Every action, for the per-frame reconciliation in `update_action_input`.
    pub(crate) const ALL: [Self; 17] = [
        Self::MoveForward,
        Self::MoveBackward,
        Self::MoveLeft,
        Self::MoveRight,
        Self::MoveUp,
        Self::MoveDown,
        Self::FlycamForward,
        Self::FlycamBackward,
        Self::FlycamLeft,
        Self::FlycamRight,
        Self::FlycamUp,
        Self::FlycamDown,
        Self::Run,
        Self::ToggleFly,
        Self::ToggleMouselook,
        Self::ToggleFlycam,
        Self::ToggleSit,
    ];
}

/// What a key resolves to.
///
/// Deliberately **not** a bare [`Action`]: a key can also be taken by a
/// dynamic entry, an active inventory gesture bound to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindingTarget {
    /// A named viewer action.
    Action(Action),
    /// An active gesture is bound to the chord. Which one plays is the gesture
    /// runtime's pick (a random one of those sharing the chord, as the
    /// reference's `triggerGesture` picks), so the target names none.
    Gesture,
}

/// The keys.xml **mode** the active binding profile is chosen by: what a key does
/// once the world owns the keyboard.
///
/// Derived from the camera mode by [`crate::camera`] (never assigned by hand),
/// this is the second axis of `viewer-input-focus-contexts` — the one that task
/// deliberately left with a single inhabitant until mouselook / flycam gave it
/// more. `Sitting` / `EditAvatar` (`viewer-input-sitting-edit-avatar-modes`)
/// extend it later.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) enum InputMode {
    /// Orbiting third-person: the movement keys drive the avatar.
    #[default]
    ThirdPerson,
    /// First-person mouselook: the movement keys still drive the avatar; the
    /// mouse aims.
    Mouselook,
    /// Free flycam: the WASD cluster drives the camera, while the arrow keys,
    /// `PageUp` / `PageDown` and the fly toggle still drive the avatar.
    Flycam,
}

/// One mode's `key -> target` bindings.
///
/// A `key -> target` map is many-to-one by construction: several keys may map to
/// the same target (both `W` and `↑` → [`Action::MoveForward`]), while a key
/// resolves to exactly one target in the mode.
#[derive(Clone, Debug, Default)]
pub(crate) struct BindingProfile {
    /// The physical key → binding-target map for this mode.
    bindings: HashMap<KeyCode, BindingTarget>,
}

impl BindingProfile {
    /// Bind `key` to `target`, returning the profile so builders can chain.
    fn bind(mut self, key: KeyCode, target: BindingTarget) -> Self {
        self.bindings.insert(key, target);
        self
    }

    /// Bind `key` to a plain [`Action`].
    fn action(self, key: KeyCode, action: Action) -> Self {
        self.bind(key, BindingTarget::Action(action))
    }

    /// The target bound to `key` in this profile, if any.
    #[must_use]
    pub(crate) fn target(&self, key: KeyCode) -> Option<BindingTarget> {
        self.bindings.get(&key).copied()
    }

    /// Every `(key, target)` binding in this profile.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (KeyCode, BindingTarget)> + '_ {
        self.bindings.iter().map(|(key, target)| (*key, *target))
    }
}

/// The per-mode binding profiles. See the [module documentation](self).
#[derive(Resource, Clone, Debug)]
pub(crate) struct InputBindings {
    /// One profile per `InputMode`.
    profiles: HashMap<InputMode, BindingProfile>,
}

impl InputBindings {
    /// The active mode's profile (an empty profile if a mode somehow has none, so
    /// resolution degrades to "no action bound" rather than panicking).
    #[must_use]
    fn profile(&self, mode: InputMode) -> Option<&BindingProfile> {
        self.profiles.get(&mode)
    }

    /// What `key` pressed with `mask` resolves to in `mode`: a gesture when one
    /// is bound to the chord, in any mode, else the mode profile's binding of
    /// the key.
    #[must_use]
    fn resolve(
        &self,
        mode: InputMode,
        key: KeyCode,
        mask: KeyMask,
        gestures: Option<&GestureKeyBindings>,
    ) -> Option<BindingTarget> {
        if gestures.is_some_and(|gestures| gestures.binds(KeyChord { key, mask })) {
            return Some(BindingTarget::Gesture);
        }
        self.profile(mode)?.target(key)
    }
}

impl Default for InputBindings {
    /// The reference-faithful default bindings.
    ///
    /// Third-person and mouselook share an avatar-driving profile — `W`/`↑`
    /// forward, `A`/`←` turn, `Shift` run, `F` fly, `PageUp`/`E` up while flying —
    /// mirroring the reference's default `keys.xml`. Flycam rebinds the WASD
    /// cluster and `E` / `C` to the *camera*, the difference the per-mode split
    /// exists to express, and leaves the rest of the avatar keys on the avatar.
    /// Mouselook and flycam are toggled with the same keys from either side so
    /// they read as their own off switch.
    fn default() -> Self {
        // Avatar-driving profile, shared by third-person and mouselook.
        let avatar = BindingProfile::default()
            .action(KeyCode::KeyW, Action::MoveForward)
            .action(KeyCode::ArrowUp, Action::MoveForward)
            .action(KeyCode::KeyS, Action::MoveBackward)
            .action(KeyCode::ArrowDown, Action::MoveBackward)
            .action(KeyCode::KeyA, Action::MoveLeft)
            .action(KeyCode::ArrowLeft, Action::MoveLeft)
            .action(KeyCode::KeyD, Action::MoveRight)
            .action(KeyCode::ArrowRight, Action::MoveRight)
            .action(KeyCode::PageUp, Action::MoveUp)
            .action(KeyCode::KeyE, Action::MoveUp)
            .action(KeyCode::PageDown, Action::MoveDown)
            .action(KeyCode::KeyC, Action::MoveDown)
            .action(KeyCode::ShiftLeft, Action::Run)
            .action(KeyCode::ShiftRight, Action::Run)
            .action(KeyCode::KeyF, Action::ToggleFly)
            .action(KeyCode::KeyM, Action::ToggleMouselook);

        // Flycam: the WASD cluster drives the camera and `E` / `C` raise and
        // lower it. Everything else the avatar profile binds stays on the
        // avatar, as the reference's flycam leaves the keyboard to the avatar:
        // the arrows walk and turn it, `PageUp` / `PageDown` fly it up and
        // down, `F` toggles its flight. The two key sets are disjoint, so no key
        // moves both the camera and the body. `Shift` is the one shared key,
        // a modifier rather than a motion: it runs the avatar and speeds the
        // camera, each only while that one is moving. `M` still drops to
        // mouselook. Deliberately NOT `Space` / `Ctrl` for the camera's
        // vertical: a bare modifier as a movement key collides with every chord
        // shortcut — holding `Ctrl` for `Ctrl+B` would sink the camera.
        let flycam = BindingProfile::default()
            .action(KeyCode::KeyW, Action::FlycamForward)
            .action(KeyCode::KeyS, Action::FlycamBackward)
            .action(KeyCode::KeyA, Action::FlycamLeft)
            .action(KeyCode::KeyD, Action::FlycamRight)
            .action(KeyCode::KeyE, Action::FlycamUp)
            .action(KeyCode::KeyC, Action::FlycamDown)
            .action(KeyCode::ArrowUp, Action::MoveForward)
            .action(KeyCode::ArrowDown, Action::MoveBackward)
            .action(KeyCode::ArrowLeft, Action::MoveLeft)
            .action(KeyCode::ArrowRight, Action::MoveRight)
            .action(KeyCode::PageUp, Action::MoveUp)
            .action(KeyCode::PageDown, Action::MoveDown)
            .action(KeyCode::KeyF, Action::ToggleFly)
            .action(KeyCode::ShiftLeft, Action::Run)
            .action(KeyCode::ShiftRight, Action::Run)
            .action(KeyCode::KeyM, Action::ToggleMouselook);

        let mut profiles = HashMap::new();
        profiles.insert(InputMode::ThirdPerson, avatar.clone());
        profiles.insert(InputMode::Mouselook, avatar);
        profiles.insert(InputMode::Flycam, flycam);
        Self { profiles }
    }
}

/// The input action-map plugin: registers the bindings, the active mode, the
/// derived `ButtonInput<Action>`, and the per-frame resolution.
#[derive(Debug, Clone, Copy, Default)]
pub struct InputActionPlugin;

impl Plugin for InputActionPlugin {
    /// Wire the action map. Resolution runs in `PreUpdate` after the input
    /// context is computed (so its `world` reading is this frame's) and before any
    /// `Update` consumer reads `ButtonInput<Action>`.
    fn build(&self, app: &mut App) {
        app.init_resource::<InputBindings>()
            .init_resource::<InputMode>()
            .init_resource::<ButtonInput<Action>>()
            .init_resource::<GestureKeyBindings>()
            .add_message::<GestureKeyInput>()
            .add_systems(
                PreUpdate,
                update_action_input.after(crate::input_context::compute_input_context),
            )
            .add_systems(
                Update,
                dispatch_gesture_keys
                    .in_set(GestureKeyDispatch)
                    .after(MenuAcceleratorDispatch),
            );
    }
}

/// Whether a gesture key pressed with `mask` reaches its gesture while
/// `context` has the keyboard: the reference's `handleKey`, where a focused
/// control keeps the keys it types — every unmodified key below `KEY_SPECIAL`
/// for a widget, and, for a text field, the editing and navigation keys as
/// well — and the rest go on to the menus and the gestures. A function key is
/// never a control's, nor a `Ctrl` / `Alt` chord a widget's. A focused media
/// face has every key.
const fn gesture_key_reaches(context: InputContext, key: KeyCode, mask: KeyMask) -> bool {
    match context {
        InputContext::World => true,
        InputContext::UiWidget => {
            is_function_key(key) || mask.contains(KeyMask::CONTROL) || mask.contains(KeyMask::ALT)
        }
        InputContext::TextEntry => is_function_key(key),
        InputContext::Media => false,
    }
}

/// Whether `key` is one of the function keys `F1` to `F12`, the reference's
/// `KEY_F1` to `KEY_F12`.
const fn is_function_key(key: KeyCode) -> bool {
    matches!(
        key,
        KeyCode::F1
            | KeyCode::F2
            | KeyCode::F3
            | KeyCode::F4
            | KeyCode::F5
            | KeyCode::F6
            | KeyCode::F7
            | KeyCode::F8
            | KeyCode::F9
            | KeyCode::F10
            | KeyCode::F11
            | KeyCode::F12
    )
}

/// What [`dispatch_gesture_keys`] reads of the input layer.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct GestureKeyWorld<'w> {
    /// The binding profiles.
    bindings: Res<'w, InputBindings>,
    /// The active mode.
    mode: Res<'w, InputMode>,
    /// Who has the keyboard.
    context: Res<'w, InputContext>,
    /// The chords the active gestures are bound to.
    gestures: Res<'w, GestureKeyBindings>,
    /// The keys a menu accelerator took this frame; absent without menus.
    menus: Option<Res<'w, FiredAccelerators>>,
}

/// Write each press of a chord that resolves to a gesture, and the release of
/// its key, as a [`GestureKeyInput`] (the reference's `triggerGesture` from
/// `handleKey` and `triggerGestureRelease` from `handleKeyUp`).
///
/// A press counts once: a held key does not fire again on the system's key
/// repeat, where the reference restarts a gesture bound to a key other than a
/// function key on every repeat. A release is written for every pressed
/// gesture key, with the chord of its press, wherever the keyboard has gone
/// since, so a gesture waiting for its key is never left waiting on a
/// modifier let go first.
pub(crate) fn dispatch_gesture_keys(
    keyboard: Res<ButtonInput<KeyCode>>,
    world: GestureKeyWorld,
    mut held: Local<HashMap<KeyCode, KeyChord>>,
    mut input: MessageWriter<GestureKeyInput>,
) {
    for key in keyboard.get_just_released() {
        if let Some(chord) = held.remove(key) {
            input.write(GestureKeyInput {
                chord,
                pressed: false,
            });
        }
    }
    if world.gestures.is_empty() {
        return;
    }
    let mask = KeyMask::held(&keyboard);
    for &key in keyboard.get_just_pressed() {
        if world.menus.as_deref().is_some_and(|menus| menus.took(key))
            || !gesture_key_reaches(*world.context, key, mask)
        {
            continue;
        }
        if world
            .bindings
            .resolve(*world.mode, key, mask, Some(&world.gestures))
            == Some(BindingTarget::Gesture)
        {
            let chord = KeyChord { key, mask };
            held.insert(key, chord);
            input.write(GestureKeyInput {
                chord,
                pressed: true,
            });
        }
    }
}

/// Rebuild `ButtonInput<Action>` from the physical keyboard and the active mode's
/// profile.
///
/// A binding's action is "down" when any key bound to it is pressed *and* the
/// world owns the keyboard; the previous frame's state is reconciled against that
/// so `just_pressed` / `just_released` come out right. When a UI holds focus every
/// action reads released — the single gate that would otherwise be a
/// `world_has_keyboard`(crate::input_context::world_has_keyboard) run-condition
/// on every movement / camera system.
///
/// A key a gesture is bound to under the modifiers held drives no action while
/// it is (it resolves to [`BindingTarget::Gesture`]): a gesture on `W` stops
/// `W` walking, as in the reference.
pub(crate) fn update_action_input(
    keyboard: Res<ButtonInput<KeyCode>>,
    bindings: Res<InputBindings>,
    mode: Res<InputMode>,
    context: Res<InputContext>,
    gestures: Option<Res<GestureKeyBindings>>,
    mut actions: ResMut<ButtonInput<Action>>,
) {
    // Reset just_pressed / just_released for the new frame; pressed is preserved
    // and reconciled below.
    actions.clear();

    // Which actions are down this frame: any bound key pressed, but only while the
    // world owns the keyboard. A focused UI leaves the set empty, so every action
    // releases.
    //
    // A held `Ctrl` / `Alt` leaves it empty too: that keystroke is an
    // **accelerator**, not a movement key. The bindings here carry no modifier of
    // their own (that is [[viewer-input-modifier-chords]]), so without this
    // `Ctrl+F` — Content ▸ Search's accelerator, live since
    // [[viewer-menu-accelerators-inert]] — would *also* toggle flying, and
    // `Ctrl+M` would drop to mouselook on its way to the world map. The reference
    // compares the whole modifier mask (`LLViewerInput::handleKey`), so a bare-key
    // binding there does not fire under a modifier either; `Shift` is deliberately
    // not in this test, since it is bound (Run) and is not an accelerator
    // modifier.
    let chording = keyboard.pressed(KeyCode::ControlLeft)
        || keyboard.pressed(KeyCode::ControlRight)
        || keyboard.pressed(KeyCode::AltLeft)
        || keyboard.pressed(KeyCode::AltRight);
    let mut down = std::collections::HashSet::new();
    if context.is_world() && !chording {
        let mask = KeyMask::held(&keyboard);
        for &key in keyboard.get_pressed() {
            if let Some(BindingTarget::Action(action)) =
                bindings.resolve(*mode, key, mask, gestures.as_deref())
            {
                down.insert(action);
            }
        }
    }

    // Reconcile every action against the previous frame so the edge events fire.
    for action in Action::ALL {
        let is_down = down.contains(&action);
        let was_down = actions.pressed(action);
        if is_down && !was_down {
            actions.press(action);
        } else if !is_down && was_down {
            actions.release(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action, BindingProfile, BindingTarget, InputBindings, InputMode, dispatch_gesture_keys,
        update_action_input,
    };
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_viewer_world_api::{
        GestureKeyBindings, GestureKeyInput, InputContext, KeyChord, KeyMask,
    };

    /// An app wired with the action-map resources but none of the windowing.
    fn action_app(context: InputContext) -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<InputBindings>()
            .init_resource::<InputMode>()
            .init_resource::<ButtonInput<Action>>()
            .insert_resource(context)
            .add_systems(Update, update_action_input);
        app
    }

    /// Press a physical key and step the world one frame.
    fn press(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
    }

    /// Both `W` and `↑` resolve to the same forward action — the many-to-one
    /// requirement — and releasing the key releases the action.
    #[test]
    fn many_keys_map_to_one_action() {
        for key in [KeyCode::KeyW, KeyCode::ArrowUp] {
            let mut app = action_app(InputContext::World);
            press(&mut app, key);
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(actions.pressed(Action::MoveForward), "{key:?} → forward");
            assert!(actions.just_pressed(Action::MoveForward));

            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(key);
            app.update();
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(!actions.pressed(Action::MoveForward));
            assert!(actions.just_released(Action::MoveForward));
        }
    }

    /// The same physical key means different things in different modes: `W`
    /// and `E` drive the avatar in third person and the camera in flycam.
    #[test]
    fn a_key_resolves_per_mode() {
        for (key, avatar, camera) in [
            (KeyCode::KeyW, Action::MoveForward, Action::FlycamForward),
            (KeyCode::KeyE, Action::MoveUp, Action::FlycamUp),
        ] {
            let mut app = action_app(InputContext::World);
            press(&mut app, key);
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(
                actions.pressed(avatar) && !actions.pressed(camera),
                "{key:?} drives the avatar in third person"
            );

            let mut app = action_app(InputContext::World);
            *app.world_mut().resource_mut::<InputMode>() = InputMode::Flycam;
            press(&mut app, key);
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(
                actions.pressed(camera) && !actions.pressed(avatar),
                "{key:?} drives the camera, not the avatar, in flycam"
            );
        }
    }

    /// **The avatar keys still reach the avatar in flycam**, as the
    /// reference's flycam leaves the keyboard to the avatar: the arrows walk
    /// and turn it, `PageUp` / `PageDown` fly it, `F` toggles flight — each
    /// resolving to the same action it does in third person.
    #[test]
    fn the_avatar_keys_drive_the_avatar_in_flycam() {
        for (key, action) in [
            (KeyCode::ArrowUp, Action::MoveForward),
            (KeyCode::ArrowDown, Action::MoveBackward),
            (KeyCode::ArrowLeft, Action::MoveLeft),
            (KeyCode::ArrowRight, Action::MoveRight),
            (KeyCode::PageUp, Action::MoveUp),
            (KeyCode::PageDown, Action::MoveDown),
            (KeyCode::KeyF, Action::ToggleFly),
        ] {
            let mut app = action_app(InputContext::World);
            *app.world_mut().resource_mut::<InputMode>() = InputMode::Flycam;
            press(&mut app, key);
            let actions = app.world().resource::<ButtonInput<Action>>();
            let held: Vec<Action> = Action::ALL
                .into_iter()
                .filter(|held| actions.pressed(*held))
                .collect();
            assert_eq!(held, vec![action], "{key:?} in flycam");
        }
    }

    /// **No key moves both the camera and the avatar in flycam**: the flycam
    /// profile's camera keys and avatar-motion keys are disjoint sets, and no
    /// `Flycam*` action is bound outside the flycam profile.
    #[test]
    fn no_key_moves_both_the_flycam_and_the_avatar() {
        const CAMERA: [Action; 6] = [
            Action::FlycamForward,
            Action::FlycamBackward,
            Action::FlycamLeft,
            Action::FlycamRight,
            Action::FlycamUp,
            Action::FlycamDown,
        ];
        let bindings = InputBindings::default();
        let flycam = bindings.profile(InputMode::Flycam);
        let camera_bound = |action: Action| {
            flycam.is_some_and(|profile| {
                profile
                    .iter()
                    .any(|(_key, target)| target == BindingTarget::Action(action))
            })
        };
        assert!(
            CAMERA.into_iter().all(camera_bound),
            "every flycam direction has a key"
        );
        for mode in [InputMode::ThirdPerson, InputMode::Mouselook] {
            let leaked = bindings.profile(mode).is_some_and(|profile| {
                profile.iter().any(|(_key, target)| {
                    CAMERA
                        .into_iter()
                        .any(|action| target == BindingTarget::Action(action))
                })
            });
            assert!(!leaked, "{mode:?} binds no flycam camera action");
        }
    }

    /// Bare modifiers are never movement keys: holding `Ctrl` (a chord
    /// modifier — `Ctrl+B` opens the build tools) must not sink the flycam,
    /// and `Space` is likewise unbound there.
    #[test]
    fn flycam_has_no_bare_modifier_movement() {
        for key in [KeyCode::ControlLeft, KeyCode::Space] {
            let mut app = action_app(InputContext::World);
            *app.world_mut().resource_mut::<InputMode>() = InputMode::Flycam;
            press(&mut app, key);
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(
                Action::ALL.iter().all(|&action| !actions.pressed(action)),
                "{key:?} must not move the flycam or the avatar"
            );
        }
    }

    /// A menu accelerator is not a movement key: `Ctrl+F` opens Search, and must
    /// not also toggle flying on its way past the world.
    ///
    /// The bindings carry no modifier of their own yet
    /// ([[viewer-input-modifier-chords]]), so the chord is filtered at the
    /// resolution instead — the reference's exact-mask comparison, in the one
    /// place that can see the whole keyboard.
    #[test]
    fn a_chord_is_not_a_movement_key() {
        for (modifier, chord) in [
            (KeyCode::ControlLeft, KeyCode::KeyF),
            (KeyCode::ControlRight, KeyCode::KeyM),
            (KeyCode::AltLeft, KeyCode::KeyW),
        ] {
            let mut app = action_app(InputContext::World);
            press(&mut app, modifier);
            press(&mut app, chord);
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(
                Action::ALL.iter().all(|&action| !actions.pressed(action)),
                "{modifier:?}+{chord:?} is an accelerator, not a binding"
            );
        }
        // The one modifier that *is* bound stays bound: Shift runs.
        let mut app = action_app(InputContext::World);
        press(&mut app, KeyCode::ShiftLeft);
        press(&mut app, KeyCode::KeyW);
        let actions = app.world().resource::<ButtonInput<Action>>();
        assert!(
            actions.pressed(Action::Run) && actions.pressed(Action::MoveForward),
            "Shift+W still runs forward"
        );
    }

    /// A focused UI takes every action away, so typing never drives the avatar or
    /// camera — the gate the module centralises.
    #[test]
    fn a_focused_ui_suppresses_all_actions() {
        let mut app = action_app(InputContext::TextEntry);
        press(&mut app, KeyCode::KeyW);
        assert!(
            !app.world()
                .resource::<ButtonInput<Action>>()
                .pressed(Action::MoveForward),
            "no action fires while a UI holds focus"
        );
    }

    /// **A gesture's chord takes its key from the action**: with a gesture
    /// bound to plain `W`, `W` no longer walks, in any mode; with one bound to
    /// `Shift+W` only, plain `W` still does.
    #[test]
    fn a_gesture_chord_takes_the_key_from_its_action() {
        let plain_w = GestureKeyBindings::new([KeyChord {
            key: KeyCode::KeyW,
            mask: KeyMask::NONE,
        }]);
        for mode in [InputMode::ThirdPerson, InputMode::Flycam] {
            let mut app = action_app(InputContext::World);
            app.insert_resource(plain_w.clone());
            *app.world_mut().resource_mut::<InputMode>() = mode;
            press(&mut app, KeyCode::KeyW);
            let actions = app.world().resource::<ButtonInput<Action>>();
            assert!(
                Action::ALL.iter().all(|&action| !actions.pressed(action)),
                "a gesture on W takes it in {mode:?}"
            );
        }

        let mut app = action_app(InputContext::World);
        app.insert_resource(GestureKeyBindings::new([KeyChord {
            key: KeyCode::KeyW,
            mask: KeyMask::SHIFT,
        }]));
        press(&mut app, KeyCode::KeyW);
        assert!(
            app.world()
                .resource::<ButtonInput<Action>>()
                .pressed(Action::MoveForward),
            "plain W is not the gesture's Shift+W"
        );
        press(&mut app, KeyCode::ShiftLeft);
        let actions = app.world().resource::<ButtonInput<Action>>();
        assert!(
            actions.pressed(Action::Run) && !actions.pressed(Action::MoveForward),
            "with Shift held W is the gesture's, and Shift still runs"
        );
    }

    /// The resolver puts a gesture's chord ahead of the profile.
    #[test]
    fn a_gesture_chord_resolves_ahead_of_the_profile() {
        let bindings = InputBindings::default();
        let gestures = GestureKeyBindings::new([KeyChord {
            key: KeyCode::KeyF,
            mask: KeyMask::NONE,
        }]);
        let resolve =
            |key, mask| bindings.resolve(InputMode::ThirdPerson, key, mask, Some(&gestures));
        assert_eq!(
            resolve(KeyCode::KeyF, KeyMask::NONE),
            Some(BindingTarget::Gesture)
        );
        assert_eq!(
            resolve(KeyCode::KeyF, KeyMask::SHIFT),
            Some(BindingTarget::Action(Action::ToggleFly))
        );
        assert_eq!(
            bindings.resolve(InputMode::ThirdPerson, KeyCode::KeyF, KeyMask::NONE, None),
            Some(BindingTarget::Action(Action::ToggleFly))
        );
        assert_eq!(resolve(KeyCode::F2, KeyMask::NONE), None);
    }

    /// An app with the gesture key dispatch, `F2` and `Shift+G` bound to
    /// gestures, and `context` holding the keyboard.
    fn gesture_app(context: InputContext) -> App {
        let mut app = action_app(context);
        app.insert_resource(GestureKeyBindings::new([
            KeyChord {
                key: KeyCode::F2,
                mask: KeyMask::NONE,
            },
            KeyChord {
                key: KeyCode::KeyG,
                mask: KeyMask::SHIFT,
            },
        ]))
        .add_message::<GestureKeyInput>()
        .add_systems(Update, dispatch_gesture_keys.after(update_action_input))
        // The edges last one frame, as `bevy_input`'s own system keeps them.
        .add_systems(Last, |mut keyboard: ResMut<ButtonInput<KeyCode>>| {
            keyboard.clear();
        });
        app
    }

    /// Release a physical key and step the world one frame.
    fn release(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(key);
        app.update();
    }

    /// The gesture key input written since `cursor` last read.
    fn gesture_input(
        app: &App,
        cursor: &mut bevy::ecs::message::MessageCursor<GestureKeyInput>,
    ) -> Vec<GestureKeyInput> {
        cursor
            .read(app.world().resource::<Messages<GestureKeyInput>>())
            .copied()
            .collect()
    }

    /// A bound chord's press and its key's release reach the runtime, once
    /// each; an unbound key and the wrong modifiers do not.
    #[test]
    fn a_gesture_chord_is_pressed_and_released() {
        let mut app = gesture_app(InputContext::World);
        let mut cursor = bevy::ecs::message::MessageCursor::default();
        let f2 = KeyChord {
            key: KeyCode::F2,
            mask: KeyMask::NONE,
        };
        press(&mut app, KeyCode::F2);
        let mut got = gesture_input(&app, &mut cursor);
        app.update();
        got.extend(gesture_input(&app, &mut cursor));
        release(&mut app, KeyCode::F2);
        got.extend(gesture_input(&app, &mut cursor));
        assert_eq!(
            got,
            vec![
                GestureKeyInput {
                    chord: f2,
                    pressed: true
                },
                GestureKeyInput {
                    chord: f2,
                    pressed: false
                },
            ]
        );
        press(&mut app, KeyCode::F3);
        press(&mut app, KeyCode::KeyG);
        assert_eq!(gesture_input(&app, &mut cursor), vec![]);
    }

    /// A release carries the chord its press did, even with the modifier let
    /// go first.
    #[test]
    fn a_release_carries_the_chord_of_its_press() {
        let mut app = gesture_app(InputContext::World);
        let mut cursor = bevy::ecs::message::MessageCursor::default();
        let shift_g = KeyChord {
            key: KeyCode::KeyG,
            mask: KeyMask::SHIFT,
        };
        press(&mut app, KeyCode::ShiftLeft);
        press(&mut app, KeyCode::KeyG);
        let mut got = gesture_input(&app, &mut cursor);
        release(&mut app, KeyCode::ShiftLeft);
        got.extend(gesture_input(&app, &mut cursor));
        release(&mut app, KeyCode::KeyG);
        got.extend(gesture_input(&app, &mut cursor));
        assert_eq!(
            got,
            vec![
                GestureKeyInput {
                    chord: shift_g,
                    pressed: true
                },
                GestureKeyInput {
                    chord: shift_g,
                    pressed: false
                },
            ]
        );
    }

    /// Over a focused text field a function key still fires its gesture, but
    /// a character key is the field's; a focused media face has every key.
    #[test]
    fn a_focused_ui_keeps_what_it_types() {
        let mut app = gesture_app(InputContext::TextEntry);
        let mut cursor = bevy::ecs::message::MessageCursor::default();
        press(&mut app, KeyCode::ShiftLeft);
        press(&mut app, KeyCode::KeyG);
        release(&mut app, KeyCode::ShiftLeft);
        press(&mut app, KeyCode::F2);
        assert_eq!(
            gesture_input(&app, &mut cursor),
            vec![GestureKeyInput {
                chord: KeyChord {
                    key: KeyCode::F2,
                    mask: KeyMask::NONE,
                },
                pressed: true
            }]
        );

        let mut app = gesture_app(InputContext::Media);
        let mut cursor = bevy::ecs::message::MessageCursor::default();
        press(&mut app, KeyCode::F2);
        assert_eq!(gesture_input(&app, &mut cursor), vec![]);
    }

    /// A chord a menu accelerator took this frame is not a gesture's.
    #[test]
    fn a_menu_accelerator_takes_the_chord_first() {
        use sl_viewer_ui_widgets::menu_accel::FiredAccelerators;
        let mut app = gesture_app(InputContext::World);
        let mut cursor = bevy::ecs::message::MessageCursor::default();
        app.insert_resource(FiredAccelerators::default());
        // Stand in for the menu dispatcher: it took F2 this frame.
        app.add_systems(
            Update,
            (|mut taken: ResMut<FiredAccelerators>| {
                *taken = FiredAccelerators::taking([KeyCode::F2]);
            })
            .before(dispatch_gesture_keys),
        );
        press(&mut app, KeyCode::F2);
        assert_eq!(gesture_input(&app, &mut cursor), vec![]);
    }

    /// **Sit/Stand is bindable but unbound**, as the reference's `toggle_sit`
    /// is: no default key reaches it in any mode (its `Alt+Shift+S` is a menu
    /// accelerator, and `Alt` is a chord the map never resolves), and a key
    /// bound to it resolves like any other action.
    #[test]
    fn toggle_sit_is_bindable_and_unbound_by_default() {
        let bindings = InputBindings::default();
        for mode in [
            InputMode::ThirdPerson,
            InputMode::Mouselook,
            InputMode::Flycam,
        ] {
            let bound = bindings.profile(mode).is_some_and(|profile| {
                profile
                    .iter()
                    .any(|(_key, target)| target == BindingTarget::Action(Action::ToggleSit))
            });
            assert!(!bound, "{mode:?} binds no key to Sit/Stand by default");
        }

        let mut app = action_app(InputContext::World);
        let mut bound = InputBindings::default();
        bound.profiles.insert(
            InputMode::ThirdPerson,
            BindingProfile::default().action(KeyCode::KeyX, Action::ToggleSit),
        );
        app.insert_resource(bound);
        press(&mut app, KeyCode::KeyX);
        assert!(
            app.world()
                .resource::<ButtonInput<Action>>()
                .just_pressed(Action::ToggleSit),
            "a key bound to Sit/Stand fires it"
        );
    }

    /// Every mode has a profile, so resolution never falls through to "no bindings".
    #[test]
    fn every_mode_has_a_profile() {
        let bindings = InputBindings::default();
        for mode in [
            InputMode::ThirdPerson,
            InputMode::Mouselook,
            InputMode::Flycam,
        ] {
            assert!(bindings.profile(mode).is_some(), "{mode:?} has a profile");
        }
    }
}

/// Resolution **under real keystrokes** ([[viewer-ui-keyboard-text-harness]]):
/// the same per-mode table, reached through the `KeyboardInput` messages winit
/// writes rather than through a poked `ButtonInput<KeyCode>`.
///
/// The tests above own the *table*; these own the **path to it**. A binding
/// profile is only worth anything if a physical key press actually lands in
/// `ButtonInput<KeyCode>` — which is `bevy_input`'s own system's job, running
/// before `update_action_input` in the same `PreUpdate` — and if the mode is
/// read on the frame the key is down rather than the frame after.
#[cfg(test)]
mod typed_tests {
    use super::{Action, InputActionPlugin, InputMode};
    use crate::input_context::{CursorGrabAllowed, InputContextPlugin};
    use bevy::input::keyboard::Key;
    use bevy::prelude::*;
    use pretty_assertions::assert_eq;
    use sl_viewer_testkit::interact::{self, InteractionTest};
    use sl_viewer_testkit::settle;
    use sl_viewer_world_api::CameraMode;

    /// The interaction harness with both input layers, in `mode`, with nothing
    /// focused — so the world owns the keyboard.
    fn moded_app(mode: InputMode) -> App {
        let mut app = InteractionTest::new().build();
        app.init_resource::<CameraMode>()
            .insert_resource(CursorGrabAllowed(false))
            .add_plugins((InputContextPlugin, InputActionPlugin));
        settle(&mut app);
        *app.world_mut().resource_mut::<InputMode>() = mode;
        app
    }

    /// Hold every key in `keys` down together, report which of `Action::ALL`
    /// are pressed while they are, then release them — the actions are edge
    /// state, readable only between the down and the up.
    fn actions_while_held(app: &mut App, keys: &[(KeyCode, Key)]) -> Vec<Action> {
        for (key_code, logical) in keys {
            interact::key_down(app, *key_code, logical.clone(), None);
        }
        let held: Vec<Action> = Action::ALL
            .into_iter()
            .filter(|action| {
                app.world()
                    .resource::<ButtonInput<Action>>()
                    .pressed(*action)
            })
            .collect();
        for (key_code, logical) in keys {
            interact::key_up(app, *key_code, logical.clone());
        }
        held
    }

    /// **One physical key, two meanings**: `W` walks the avatar in third
    /// person and slides the camera in flycam, while the arrow walks the avatar
    /// in both. Driven from the key up, so the whole resolution chain — winit
    /// message, `ButtonInput<KeyCode>`, the mode's profile — is in the picture.
    #[test]
    fn a_key_resolves_per_mode_from_a_real_press() {
        let w = (KeyCode::KeyW, Key::Character("w".into()));
        let arrow = (KeyCode::ArrowUp, Key::ArrowUp);

        let mut app = moded_app(InputMode::ThirdPerson);
        assert_eq!(
            actions_while_held(&mut app, core::slice::from_ref(&w)),
            vec![Action::MoveForward],
            "in third person W walks the avatar"
        );
        assert_eq!(
            actions_while_held(&mut app, core::slice::from_ref(&arrow)),
            vec![Action::MoveForward],
            "in third person the arrow walks the avatar"
        );

        let mut app = moded_app(InputMode::Flycam);
        assert_eq!(
            actions_while_held(&mut app, &[w]),
            vec![Action::FlycamForward],
            "in flycam W slides the camera"
        );
        assert_eq!(
            actions_while_held(&mut app, &[arrow]),
            vec![Action::MoveForward],
            "…while the arrow still walks the avatar"
        );
    }

    /// **A held modifier is its own action, resolved alongside the key it
    /// modifies**: `Shift+W` is `Run` *and* `MoveForward`, not one or the
    /// other. The nearest thing the binding table has to a chord, and the shape
    /// every "walk vs run" reader depends on.
    #[test]
    fn shift_and_a_movement_key_resolve_together() {
        let mut app = moded_app(InputMode::ThirdPerson);
        let mut held = actions_while_held(
            &mut app,
            &[
                (KeyCode::ShiftLeft, Key::Shift),
                (KeyCode::KeyW, Key::Character("w".into())),
            ],
        );
        held.sort_by_key(|action| format!("{action:?}"));
        assert_eq!(held, vec![Action::MoveForward, Action::Run]);
    }
}
