//! The **gesture editor** (`viewer-gesture-management-ui`): the reference's
//! `LLPreviewGesture` (`floater_preview_gesture.xml`).
//!
//! A gesture is a list of steps — start or stop an animation, play a sound,
//! say a line, wait — with a chat word that fires it, the word it is replaced
//! with, and a key that fires it. The window edits all of that:
//!
//! - **Description**, **Trigger** and **Replace with** (the last only while a
//!   trigger or a replacement is set), and the **Shortcut Key** as a modifier
//!   and a key;
//! - the **Library** (Animation, Sound, Chat, Wait) and **Add >>** (or a
//!   double-click) append a step, which the **Steps** list shows with **Up**,
//!   **Down** and **Remove**;
//! - the options of the selected step: the animation to play and whether the
//!   step starts or stops it, the sound to play, the line to say, or what a
//!   wait waits for (the key's release, the gesture's animations, a time);
//! - **Active** turns the gesture on or off at once, **Preview** plays the
//!   steps as they stand without saving them (every control is locked while
//!   it plays, as in the reference), and **Save** uploads the body.
//!
//! The animations offered are the built-in ones a resident may name
//! (`gUserAnimStates`) and the inventory's full-permission animations; the
//! sounds are the inventory's full-permission sounds — `addAnimations` and
//! `addSounds`. A step naming an asset outside those lists keeps it, and the
//! list gains a row for it so it reads as what it is.
//!
//! A gesture Second Life has just made names no asset yet; it opens with the
//! reference's starter steps (wave, wait for it, say hello) and as unsaved
//! work. A save goes over `UpdateGestureAgentInventory`, or for a gesture in
//! an object's contents over `UpdateGestureTaskInventory`, refused here when
//! its body passes the reference's 1000 bytes (`GestureSaveFailedTooManySteps`).
//! An active gesture plays the saved body from then on ([`GestureSaved`]).
//!
//! Only a gesture in the agent's inventory can be made active, so a task
//! gesture's Active is greyed, and its description, which lives on the object's
//! item, is not edited here.
//!
//! Reference (Firestorm, read-only): `llpreviewgesture`, `llmultigesture`.

use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::Checked;
use bevy::ui_widgets::ValueChange;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{AnimationStepFlags, FolderType, GestureKey, WaitStepFlags};
use sl_client_bevy::{
    AssetKey, AssetType, CAP_VIEWER_ASSET, Command, GestureActivation, GestureAsset, GestureStep,
    InventoryKey, Permissions, SlCommand, SlEvent, SlGrantedCapabilities, SlSessionEvent,
    UpdatableAssetType, Uuid,
};
use sl_viewer_gestures::keys::{bindable_keys, key_label};
use sl_viewer_gestures::manager::GestureManager;
use sl_viewer_gestures::{GestureSaved, PreviewGesture, gestures_enabled};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::double_click::DoubleClickWindow;
use sl_viewer_ui_core::skin::{
    DisabledButtons, SELECTED_CLASS, set_action_button_enabled, set_state_class_on, text_role,
};
use sl_viewer_ui_widgets::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use sl_viewer_ui_widgets::ui_radio::{RadioLayout, RadioSelection, RadioSpec, spawn_radio_group};
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};

use crate::asset_editor::{
    CONTROL_BACKGROUND, CONTROL_BORDER, DIM_COLOR, ERROR_COLOR, FONT_SIZE, LABEL_COLOR,
    SaveEditorWindow, UnsavedWork, set_status, spawn_save_button, spawn_status,
};
use crate::floater::{
    FloaterCaps, FloaterHandle, FloaterKey, FloaterSpec, FloaterSystems, KeyedFloaterOpen,
    KeyedFloaters,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::{NotecardSource, OpenGesture};
use crate::inventory::InventoryModel;
use crate::notifications::ShowNotification;
use crate::ui::{column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, UiLabel};

/// The editor window's floater id.
pub const GESTURE_EDITOR_FLOATER_ID: &str = "gesture-editor";

/// The largest gesture body the reference saves (`saveIfNeeded`'s
/// `dp.getCurrentSize() > 1000`).
const MAX_GESTURE_BYTES: usize = 1000;

/// The trigger's longest length, in bytes (`trigger_editor`'s
/// `max_length_bytes`).
const MAX_TRIGGER_BYTES: usize = 31;

/// The replacement's longest length, in bytes (`replace_editor`).
const MAX_REPLACE_BYTES: usize = 63;

/// A chat step's longest line, in bytes (`chat_editor`).
const MAX_CHAT_BYTES: usize = 127;

/// The description's longest length, in bytes (`desc`'s
/// `DB_INV_ITEM_DESC_STR_LEN`).
const MAX_DESCRIPTION_BYTES: usize = 127;

/// The longest wait a step may hold, in seconds (`onCommitWait`'s clamp).
const MAX_WAIT_SECONDS: f32 = 3600.0;

/// The `MASK` bit the Ctrl modifier is (`MASK_CONTROL`).
const MASK_CONTROL: u32 = 0x0001;

/// The `MASK` bit the Shift modifier is (`MASK_SHIFT`).
const MASK_SHIFT: u32 = 0x0004;

/// The steps list's height, in logical pixels.
const STEPS_HEIGHT: f32 = 150.0;

/// The built-in animations a gesture may name, in the reference's
/// `gUserAnimStates` order: the registry name and the Fluent key of its label.
const USER_ANIMATIONS: &[(&str, &str)] = &[
    ("express_afraid", "gesture-anim-afraid"),
    ("express_anger", "gesture-anim-angry"),
    ("away", "gesture-anim-away"),
    ("backflip", "gesture-anim-backflip"),
    ("express_laugh", "gesture-anim-belly-laugh"),
    ("express_toothsmile", "gesture-anim-big-smile"),
    ("blow_kiss", "gesture-anim-blow-kiss"),
    ("express_bored", "gesture-anim-bored"),
    ("bow", "gesture-anim-bow"),
    ("clap", "gesture-anim-clap"),
    ("courtbow", "gesture-anim-court-bow"),
    ("express_cry", "gesture-anim-cry"),
    ("dance1", "gesture-anim-dance1"),
    ("dance2", "gesture-anim-dance2"),
    ("dance3", "gesture-anim-dance3"),
    ("dance4", "gesture-anim-dance4"),
    ("dance5", "gesture-anim-dance5"),
    ("dance6", "gesture-anim-dance6"),
    ("dance7", "gesture-anim-dance7"),
    ("dance8", "gesture-anim-dance8"),
    ("express_disdain", "gesture-anim-disdain"),
    ("drink", "gesture-anim-drink"),
    ("express_embarrassed", "gesture-anim-embarrassed"),
    ("finger_wag", "gesture-anim-finger-wag"),
    ("fist_pump", "gesture-anim-fist-pump"),
    ("yoga_float", "gesture-anim-floating-yoga"),
    ("express_frown", "gesture-anim-frown"),
    ("impatient", "gesture-anim-impatient"),
    ("jump_for_joy", "gesture-anim-jump-for-joy"),
    ("kiss_my_butt", "gesture-anim-kiss-my-butt"),
    ("express_kiss", "gesture-anim-kiss"),
    ("laugh_short", "gesture-anim-laugh"),
    ("muscle_beach", "gesture-anim-muscle-beach"),
    ("no_unhappy", "gesture-anim-no-unhappy"),
    ("no", "gesture-anim-no"),
    ("nyah_nyah", "gesture-anim-nyah-nyah"),
    ("onetwo_punch", "gesture-anim-one-two-punch"),
    ("express_open_mouth", "gesture-anim-open-mouth"),
    ("peace", "gesture-anim-peace"),
    ("point_you", "gesture-anim-point-you"),
    ("point_me", "gesture-anim-point-me"),
    ("punch_left", "gesture-anim-punch-left"),
    ("punch_right", "gesture-anim-punch-right"),
    ("rps_countdown", "gesture-anim-rps-countdown"),
    ("rps_paper", "gesture-anim-rps-paper"),
    ("rps_rock", "gesture-anim-rps-rock"),
    ("rps_scissors", "gesture-anim-rps-scissors"),
    ("express_repulsed", "gesture-anim-repulsed"),
    ("roundhouse_kick", "gesture-anim-roundhouse-kick"),
    ("express_sad", "gesture-anim-sad"),
    ("salute", "gesture-anim-salute"),
    ("shout", "gesture-anim-shout"),
    ("express_shrug", "gesture-anim-shrug"),
    ("express_smile", "gesture-anim-smile"),
    ("smoke_idle", "gesture-anim-smoke-idle"),
    ("smoke_inhale", "gesture-anim-smoke-inhale"),
    ("smoke_throw_down", "gesture-anim-smoke-throw-down"),
    ("express_surprise", "gesture-anim-surprise"),
    ("sword_strike", "gesture-anim-sword-strike"),
    ("tantrum", "gesture-anim-tantrum"),
    ("express_tongue_out", "gesture-anim-tongue-out"),
    ("hello", "gesture-anim-wave"),
    ("whisper", "gesture-anim-whisper"),
    ("whistle", "gesture-anim-whistle"),
    ("express_wink", "gesture-anim-wink"),
    ("wink_hollywood", "gesture-anim-wink-hollywood"),
    ("express_worry", "gesture-anim-worry"),
    ("yes_happy", "gesture-anim-yes-happy"),
    ("yes", "gesture-anim-yes"),
];

// ---------------------------------------------------------------------------
// The pure half: steps, labels and the body a save writes.
// ---------------------------------------------------------------------------

/// The four kinds of step, in the Library's order (`EStepType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepKind {
    /// Start or stop an animation.
    Animation,
    /// Play a sound.
    Sound,
    /// Say a line.
    Chat,
    /// Wait.
    Wait,
}

impl StepKind {
    /// Every kind, in the Library's order.
    pub(crate) const ALL: [Self; 4] = [Self::Animation, Self::Sound, Self::Chat, Self::Wait];

    /// The kind of `step`.
    pub(crate) const fn of(step: &GestureStep) -> Self {
        match step {
            GestureStep::Animation { .. } => Self::Animation,
            GestureStep::Sound { .. } => Self::Sound,
            GestureStep::Chat { .. } => Self::Chat,
            GestureStep::Wait { .. } => Self::Wait,
        }
    }

    /// A fresh step of this kind, as `addStep` makes one: no animation (to
    /// start), no sound, no line, and a wait for nothing.
    pub(crate) const fn new_step(self) -> GestureStep {
        match self {
            Self::Animation => GestureStep::Animation {
                name: String::new(),
                asset_id: Uuid::nil(),
                flags: AnimationStepFlags::START,
            },
            Self::Sound => GestureStep::Sound {
                name: String::new(),
                asset_id: Uuid::nil(),
                flags: 0,
            },
            Self::Chat => GestureStep::Chat {
                text: String::new(),
                flags: 0,
            },
            Self::Wait => GestureStep::Wait {
                seconds: 0.0,
                flags: WaitStepFlags::from_bits(0),
            },
        }
    }

    /// The Fluent key of the Library row.
    const fn library_key(self) -> &'static str {
        match self {
            Self::Animation => "gesture-library-animation",
            Self::Sound => "gesture-library-sound",
            Self::Chat => "gesture-library-chat",
            Self::Wait => "gesture-library-wait",
        }
    }

    /// The node-name tail of this kind's controls.
    const fn slug(self) -> &'static str {
        match self {
            Self::Animation => "animation",
            Self::Sound => "sound",
            Self::Chat => "chat",
            Self::Wait => "wait",
        }
    }

    /// The index of this kind in [`Self::ALL`].
    const fn index(self) -> usize {
        match self {
            Self::Animation => 0,
            Self::Sound => 1,
            Self::Chat => 2,
            Self::Wait => 3,
        }
    }
}

/// What a step's label says after its kind (`getLabel`'s second string).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StepDetail {
    /// A name or a line, as it stands.
    Text(String),
    /// Nothing named (`GestureActionNone`).
    Nothing,
    /// A wait of this many seconds, written with one decimal.
    Seconds(String),
    /// A wait for the gesture's animations.
    Animations,
    /// A wait for neither.
    Empty,
}

/// A step's label: the Fluent key of its kind and what follows it — the
/// reference's `LLPreviewGesture::getLabel` over the step's `getLabel`.
pub(crate) fn step_label_parts(step: &GestureStep) -> (&'static str, StepDetail) {
    let named = |name: &str| {
        if name.is_empty() {
            StepDetail::Nothing
        } else {
            StepDetail::Text(name.to_owned())
        }
    };
    match step {
        GestureStep::Animation { name, flags, .. } => (
            if flags.contains(AnimationStepFlags::STOP) {
                "gesture-step-stop-animation"
            } else {
                "gesture-step-start-animation"
            },
            named(name),
        ),
        GestureStep::Sound { name, .. } => ("gesture-step-sound", named(name)),
        GestureStep::Chat { text, .. } => ("gesture-step-chat", StepDetail::Text(text.clone())),
        GestureStep::Wait { seconds, flags } => (
            "gesture-step-wait",
            if flags.contains(WaitStepFlags::TIME) {
                StepDetail::Seconds(format!("{seconds:.1}"))
            } else if flags.contains(WaitStepFlags::ALL_ANIMATIONS) {
                StepDetail::Animations
            } else {
                StepDetail::Empty
            },
        ),
    }
}

/// A step's label in the user's language.
fn step_label(translator: &Translator, step: &GestureStep) -> String {
    let (key, detail) = step_label_parts(step);
    let detail = match detail {
        StepDetail::Text(text) => text,
        StepDetail::Nothing => translator.get("gesture-step-none"),
        StepDetail::Seconds(seconds) => translator.format(
            "gesture-step-wait-seconds",
            &TransArgs::new().text("seconds", &seconds),
        ),
        StepDetail::Animations => translator.get("gesture-wait-animations"),
        StepDetail::Empty => String::new(),
    };
    translator.format(key, &TransArgs::new().text("detail", &detail))
}

/// The reference's starter gesture for one that names no asset yet
/// (`initDefaultGesture`): wave, wait for the wave, say hello.
pub(crate) fn starter_gesture(wave_label: &str, hello: &str) -> GestureAsset {
    let wave = sl_anim::builtin_animation_by_name("hello").map_or_else(Uuid::nil, |anim| anim.id);
    GestureAsset {
        key: GestureKey::NONE,
        mask: 0,
        trigger: String::new(),
        replacement: String::new(),
        steps: vec![
            GestureStep::Animation {
                name: wave_label.to_owned(),
                asset_id: wave,
                flags: AnimationStepFlags::START,
            },
            GestureStep::Wait {
                seconds: 0.0,
                flags: WaitStepFlags::ALL_ANIMATIONS,
            },
            GestureStep::Chat {
                text: hello.to_owned(),
                flags: 0,
            },
        ],
    }
}

/// Swap the step at `index` with its neighbour above (`up`) or below, and
/// return where it went; `None` when it has no neighbour that way.
pub(crate) fn move_step(steps: &mut [GestureStep], index: usize, up: bool) -> Option<usize> {
    let target = if up {
        index.checked_sub(1)?
    } else {
        index
            .checked_add(1)
            .filter(|target| *target < steps.len())?
    };
    if index >= steps.len() {
        return None;
    }
    steps.swap(index, target);
    Some(target)
}

/// Why a save was refused before it went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveRefusal {
    /// The body is larger than the reference saves.
    TooManySteps,
    /// The body could not be written.
    TryAgain,
}

impl SaveRefusal {
    /// The notification the reference raises for it.
    const fn notification(self) -> &'static str {
        match self {
            Self::TooManySteps => "GestureSaveFailedTooManySteps",
            Self::TryAgain => "GestureSaveFailedTryAgain",
        }
    }
}

/// The body a save writes, or why it is refused (`saveIfNeeded`).
pub(crate) fn save_body(gesture: &GestureAsset) -> Result<Vec<u8>, SaveRefusal> {
    let body = gesture.to_bytes().map_err(|_error| SaveRefusal::TryAgain)?;
    if body.len() > MAX_GESTURE_BYTES {
        return Err(SaveRefusal::TooManySteps);
    }
    Ok(body)
}

/// `text` cut to at most `max` bytes on a character boundary.
pub(crate) fn clip_bytes(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default().to_owned()
}

/// A description as the reference's `desc` field accepts it: printable ASCII
/// without the pipe (`LLTextValidate::validateASCIIPrintableNoPipe`).
pub(crate) fn description_text(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|character| (' '..='~').contains(character) && *character != '|')
        .collect();
    clip_bytes(&kept, MAX_DESCRIPTION_BYTES)
}

/// The modifier combo's row for a mask: None, Shift, Ctrl.
pub(crate) const fn modifier_index(mask: u32) -> usize {
    match mask {
        MASK_SHIFT => 1,
        MASK_CONTROL => 2,
        _other => 0,
    }
}

/// The mask the modifier combo's row stands for.
pub(crate) const fn modifier_mask(index: usize) -> u32 {
    match index {
        1 => MASK_SHIFT,
        2 => MASK_CONTROL,
        _other => 0,
    }
}

/// One row of an asset combo: its label and the asset it names (nil for the
/// leading None).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssetOption {
    /// What the row reads.
    pub(crate) label: String,
    /// The asset it names.
    pub(crate) asset_id: Uuid,
}

/// The rows of an asset combo: None, then `offered` in order, then a row for
/// each asset `steps` name that is not offered, so a step keeps reading as
/// what it plays.
pub(crate) fn asset_options(
    none_label: &str,
    offered: Vec<AssetOption>,
    named: impl Iterator<Item = (String, Uuid)>,
) -> Vec<AssetOption> {
    let mut options = vec![AssetOption {
        label: none_label.to_owned(),
        asset_id: Uuid::nil(),
    }];
    options.extend(offered);
    for (name, asset_id) in named {
        if asset_id.is_nil() || options.iter().any(|option| option.asset_id == asset_id) {
            continue;
        }
        options.push(AssetOption {
            label: name,
            asset_id,
        });
    }
    options
}

/// The inventory's full-permission items of `asset_type` outside the Trash,
/// sorted by name — `addAnimations` / `addSounds`.
fn offered_inventory(model: &InventoryModel, asset_type: AssetType) -> Vec<AssetOption> {
    let trash = model.folder_by_type(FolderType::Trash);
    let mut offered: Vec<AssetOption> = model
        .all_loaded_items()
        .filter(|item| item.asset_type == asset_type)
        .filter(|item| {
            item.permissions
                .owner
                .contains(Permissions::ITEM_UNRESTRICTED)
        })
        .filter(|item| !trash.is_some_and(|trash| model.is_within(item.folder_id, trash)))
        .map(|item| AssetOption {
            label: item.name.clone(),
            asset_id: item.asset_id,
        })
        .collect();
    offered.sort_by_key(|option| option.label.to_lowercase());
    offered
}

/// The built-in animations a gesture may name, with their labels.
fn builtin_animations(translator: &Translator) -> Vec<AssetOption> {
    USER_ANIMATIONS
        .iter()
        .filter_map(|(name, key)| {
            sl_anim::builtin_animation_by_name(name).map(|anim| AssetOption {
                label: translator.get(key),
                asset_id: anim.id,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The plugin owning the gesture editor floater.
#[derive(Debug)]
pub struct EditGesturePlugin;

impl Plugin for EditGesturePlugin {
    /// Register the open message and the per-window systems.
    fn build(&self, app: &mut App) {
        app.add_message::<OpenGesture>()
            .add_message::<PreviewGesture>()
            .add_message::<GestureSaved>()
            .add_systems(
                Update,
                (
                    open_gesture.after(FloaterSystems::Commands),
                    (
                        request_gesture_bodies,
                        ingest_gesture_bodies,
                        build_loaded_editors,
                        apply_gesture_clicks,
                        read_gesture_fields,
                        read_gesture_choices,
                        apply_active_requests,
                        mark_selected_rows,
                        rebuild_step_rows,
                        sync_step_options,
                        refresh_gesture_controls,
                        save_gesture,
                        report_gesture_save,
                    )
                        .chain()
                        .run_if(any_with_component::<GestureEditorState>),
                )
                    .chain(),
            );
    }
}

// ---------------------------------------------------------------------------
// Window state.
// ---------------------------------------------------------------------------

/// Where a window's gesture body is in its load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyLoad {
    /// Waiting to be asked for: an agent gesture waits until the region has
    /// said whether `ViewerAsset` serves it.
    Unrequested,
    /// Asked for.
    Requested,
    /// In the window.
    Loaded,
    /// Refused or unreadable.
    Failed,
}

/// A press in the window, for the systems to carry out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureClick {
    /// A Library row was picked; `double` adds its step as well.
    Library {
        /// The row's kind.
        kind: StepKind,
        /// Whether it completed a double click.
        double: bool,
    },
    /// Add >>.
    Add,
    /// A step row was picked, by index (a body of at most 1000 bytes holds
    /// far fewer steps than a `u16` counts).
    Step(u16),
    /// Up.
    Up,
    /// Down.
    Down,
    /// Remove.
    Remove,
    /// Preview / Stop.
    Preview,
}

/// The editor's checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureCheck {
    /// The wait step's "until key is released".
    KeyRelease,
    /// The wait step's "until animations are done".
    Animations,
    /// The wait step's "time in seconds".
    Time,
    /// Active.
    Active,
}

/// A checkbox of an editor window, naming the window and what it toggles.
#[derive(Component, Debug, Clone, Copy)]
struct GestureCheckbox {
    /// The editor window.
    window: Entity,
    /// What it toggles.
    check: GestureCheck,
}

/// A button (or a pickable row) of an editor window.
#[derive(Component, Debug, Clone, Copy)]
struct GestureButton {
    /// The editor window.
    window: Entity,
    /// What a press on it does.
    click: GestureClick,
}

/// The entities of a loaded editor's controls.
#[derive(Debug, Clone)]
struct GestureEditorUi {
    /// The description field.
    description: Entity,
    /// The trigger field.
    trigger: Entity,
    /// The replacement field.
    replace: Entity,
    /// The "Replace with:" caption, greyed with its field.
    replace_label: Entity,
    /// The modifier combo.
    modifier: Entity,
    /// The key combo.
    key: Entity,
    /// The Library rows, in [`StepKind::ALL`] order.
    library: [Entity; 4],
    /// Add >>.
    add: Entity,
    /// The steps list, whose children are the step rows.
    steps: Entity,
    /// Up, Down, Remove.
    up: Entity,
    /// Down.
    down: Entity,
    /// Remove.
    remove: Entity,
    /// The options caption ("Animation to play:" …).
    options_label: Entity,
    /// The option panels, in [`StepKind::ALL`] order.
    panels: [Entity; 4],
    /// The animation combo.
    animation: Entity,
    /// The Start / Stop radio.
    animation_mode: Entity,
    /// The sound combo.
    sound: Entity,
    /// The chat line field.
    chat: Entity,
    /// The wait checkboxes: key release, animations, time.
    wait_checks: [Entity; 3],
    /// The wait time field.
    wait_time: Entity,
    /// Active.
    active: Entity,
    /// Preview / Stop.
    preview: Entity,
    /// Preview / Stop's caption.
    preview_label: Entity,
    /// Save.
    save: Entity,
}

/// One open gesture window's state — a component on the window, since gesture
/// editors open per gesture ([`FloaterKey`]).
#[derive(Component, Debug)]
struct GestureEditorState {
    /// The content slot the editor is built into.
    content: Entity,
    /// Where the gesture lives.
    source: NotecardSource,
    /// Whether the owner may modify it.
    editable: bool,
    /// The asset the item names now (a save moves it).
    asset_id: Uuid,
    /// Where its body is.
    load: BodyLoad,
    /// The body as edited.
    draft: Option<GestureAsset>,
    /// The body as loaded or last saved; `None` for one never saved, which is
    /// unsaved work from the start.
    saved: Option<GestureAsset>,
    /// The description as edited.
    description: String,
    /// The description as the item holds it.
    saved_description: String,
    /// The selected step.
    selected: Option<usize>,
    /// The selected Library row.
    library: Option<StepKind>,
    /// When the last Library row press was, for a double click.
    library_pressed_at: f64,
    /// Bumped when the steps or the selection change, to rebuild the rows.
    steps_revision: u64,
    /// The revision the rows were built at.
    built_revision: Option<u64>,
    /// The step rows, in step order.
    step_rows: Vec<Entity>,
    /// The selection the option controls were last set for, with the revision.
    options_for: Option<(Option<usize>, u64)>,
    /// The presses not yet carried out.
    clicks: Vec<GestureClick>,
    /// An Active toggle not yet sent.
    active_request: Option<bool>,
    /// The animation combo's rows.
    animations: Vec<AssetOption>,
    /// The sound combo's rows.
    sounds: Vec<AssetOption>,
    /// The key combo's keys after None.
    keys: Vec<GestureKey>,
    /// The save in flight: the body and description it wrote.
    pending_save: Option<(GestureAsset, String)>,
    /// The status line.
    status: Entity,
    /// The text size the controls are built at.
    font_size: f32,
    /// The controls, once the body is in.
    ui: Option<GestureEditorUi>,
}

impl GestureEditorState {
    /// Whether the window holds edits a close would lose.
    fn dirty(&self) -> bool {
        self.saved.as_ref() != self.draft.as_ref() || self.description != self.saved_description
    }

    /// The selected step, when there is one.
    fn selected_step(&self) -> Option<&GestureStep> {
        let index = self.selected?;
        self.draft.as_ref()?.steps.get(index)
    }

    /// The selected step, to change it.
    fn selected_step_mut(&mut self) -> Option<&mut GestureStep> {
        let index = self.selected?;
        self.draft.as_mut()?.steps.get_mut(index)
    }

    /// Mark the steps changed, so the rows and the options follow.
    const fn touch_steps(&mut self) {
        self.steps_revision = self.steps_revision.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// Opening and loading.
// ---------------------------------------------------------------------------

/// The editor window's [`FloaterSpec`] (`floater_preview_gesture`, 280 × 475;
/// sized to its content here).
#[must_use]
pub fn gesture_editor_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: GESTURE_EDITOR_FLOATER_ID,
        title: "Gesture".to_owned(),
        position: Vec2::new(420.0, 90.0),
        default_size: None,
        min_size: None,
        dock_host: None,
        caps: FloaterCaps {
            resizable: false,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// The [`FloaterKey`] of the window editing the gesture at `source`.
fn gesture_key(source: NotecardSource) -> FloaterKey {
    match source {
        NotecardSource::Agent { item_id } => FloaterKey::subject(&item_id),
        NotecardSource::Task { task_id, item_id } => {
            FloaterKey::subject(&format!("{task_id}/{item_id}"))
        }
    }
}

/// Open a gesture per gesture: raise its window when it is up, and otherwise
/// spawn one with its state.
fn open_gesture(
    mut opens: MessageReader<OpenGesture>,
    mut floaters: KeyedFloaters,
    model: Option<Res<InventoryModel>>,
    translator: Translator,
    mut commands: Commands,
) {
    for open in opens.read().cloned() {
        let KeyedFloaterOpen::Spawned(handle) =
            floaters.open(gesture_editor_floater_spec(), gesture_key(open.source))
        else {
            continue;
        };
        let description = match open.source {
            NotecardSource::Agent { item_id } => model
                .as_deref()
                .and_then(|model| model.find_item(item_id))
                .map(|item| item.description.clone())
                .unwrap_or_default(),
            NotecardSource::Task { .. } => String::new(),
        };
        let title = translator.format(
            "gesture-editor-title",
            &TransArgs::new().text("name", &open.name),
        );
        build_gesture_window(&mut commands, handle, &open, description, title);
    }
}

/// Furnish a freshly spawned gesture window: its title, a loading line and the
/// state the per-window systems find it by.
fn build_gesture_window(
    commands: &mut Commands,
    handle: FloaterHandle,
    open: &OpenGesture,
    description: String,
    title: String,
) {
    // The title carries the gesture's name; it is set as text, not as a key,
    // so the translator does not fight it (as the notecard editor's does).
    commands.entity(handle.title_text).insert(Text::new(title));
    let status = spawn_status(
        commands,
        handle.content,
        "gesture-status-loading",
        DIM_COLOR,
    );
    commands.entity(handle.root).insert((
        UnsavedWork::default(),
        GestureEditorState {
            content: handle.content,
            source: open.source,
            editable: open.editable,
            asset_id: open.asset_id,
            load: BodyLoad::Unrequested,
            draft: None,
            saved: None,
            saved_description: description.clone(),
            description,
            selected: None,
            library: None,
            library_pressed_at: f64::NEG_INFINITY,
            steps_revision: 0,
            built_revision: None,
            step_rows: Vec::new(),
            options_for: None,
            clicks: Vec::new(),
            active_request: None,
            animations: Vec::new(),
            sounds: Vec::new(),
            keys: Vec::new(),
            pending_save: None,
            status,
            font_size: FONT_SIZE,
            ui: None,
        },
    ));
}

/// Fill a window's body without a fetch where one is not needed: the starter
/// steps for a gesture that names no asset, the runtime's copy of an active
/// gesture it has loaded — and otherwise ask for the body, an agent gesture
/// over `ViewerAsset` when the region grants it and through its item when the
/// region refuses it (the runtime's rule), a task gesture through its object.
fn request_gesture_bodies(
    mut windows: Query<&mut GestureEditorState>,
    manager: Option<Res<GestureManager>>,
    granted: Option<Res<SlGrantedCapabilities>>,
    translator: Translator,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    for mut state in &mut windows {
        if state.load != BodyLoad::Unrequested {
            continue;
        }
        if state.asset_id.is_nil() {
            state.draft = Some(starter_gesture(
                &translator.get("gesture-anim-wave"),
                &translator.get("gesture-hello-avatar"),
            ));
            state.load = BodyLoad::Loaded;
            continue;
        }
        let asset_id = AssetKey::from(state.asset_id);
        match state.source {
            NotecardSource::Agent { item_id } => {
                if let Some(gesture) = manager
                    .as_deref()
                    .filter(|manager| manager.asset_of(item_id) == Some(asset_id))
                    .and_then(|manager| manager.gesture(item_id))
                {
                    state.saved = Some(gesture.clone());
                    state.draft = Some(gesture.clone());
                    state.load = BodyLoad::Loaded;
                    continue;
                }
                let Some(granted) = granted.as_deref() else {
                    continue;
                };
                let over_capability = granted.grants(CAP_VIEWER_ASSET);
                if !over_capability && !granted.refuses(CAP_VIEWER_ASSET) {
                    continue;
                }
                sl_commands.write(SlCommand(if over_capability {
                    Command::FetchAsset {
                        asset_id,
                        asset_type: AssetType::Gesture,
                        byte_range: None,
                    }
                } else {
                    Command::FetchInventoryItemAsset {
                        item_id,
                        asset_id,
                        asset_type: AssetType::Gesture,
                    }
                }));
            }
            NotecardSource::Task { task_id, item_id } => {
                sl_commands.write(SlCommand(Command::FetchTaskItemAsset {
                    task: task_id,
                    item_id,
                    asset_id,
                    asset_type: AssetType::Gesture,
                }));
            }
        }
        state.load = BodyLoad::Requested;
    }
}

/// What one event says about the body a window awaits.
enum Body<'event> {
    /// The body arrived.
    Bytes(&'event [u8]),
    /// It was refused.
    Refused,
}

/// What `event` says about the gesture at `source` whose asset is `asset_id`.
fn body_of(event: &SlSessionEvent, source: NotecardSource, asset_id: Uuid) -> Option<Body<'_>> {
    match (event, source) {
        (SlSessionEvent::AssetReceived(asset), _source)
            if asset.asset_type == AssetType::Gesture && asset.id == asset_id =>
        {
            Some(Body::Bytes(&asset.data))
        }
        (
            SlSessionEvent::AssetTransferFailed {
                asset_id: failed,
                asset_type: AssetType::Gesture,
                ..
            },
            _source,
        ) if *failed == asset_id => Some(Body::Refused),
        (
            SlSessionEvent::InventoryItemAssetReceived { item, data, .. },
            NotecardSource::Agent { item_id },
        ) if *item == item_id => Some(Body::Bytes(data)),
        (
            SlSessionEvent::TaskItemAssetReceived {
                task, item, data, ..
            },
            NotecardSource::Task { task_id, item_id },
        ) if *task == task_id && *item == item_id => Some(Body::Bytes(data)),
        (
            SlSessionEvent::TransferFailed {
                item: Some(item), ..
            },
            source,
        ) if *item == source.item_id() => Some(Body::Refused),
        _other => None,
    }
}

/// Fold an awaited body into its window: decode it, or say it is unreadable.
fn ingest_gesture_bodies(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<&mut GestureEditorState>,
    mut commands: Commands,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for mut state in &mut windows {
        if state.load != BodyLoad::Requested {
            continue;
        }
        for event in &frame {
            let Some(body) = body_of(&event.0, state.source, state.asset_id) else {
                continue;
            };
            match body {
                Body::Bytes(bytes) => match GestureAsset::from_bytes(bytes) {
                    Ok(gesture) => {
                        state.saved = Some(gesture.clone());
                        state.draft = Some(gesture);
                        state.load = BodyLoad::Loaded;
                    }
                    Err(error) => {
                        warn!("gesture body unreadable: {error}");
                        state.load = BodyLoad::Failed;
                        set_status(
                            &mut commands,
                            state.status,
                            "gesture-status-unreadable",
                            ERROR_COLOR,
                        );
                    }
                },
                Body::Refused => {
                    state.load = BodyLoad::Failed;
                    set_status(
                        &mut commands,
                        state.status,
                        "gesture-status-unreadable",
                        ERROR_COLOR,
                    );
                }
            }
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// Building the controls.
// ---------------------------------------------------------------------------

/// Build the controls of every window whose body has just come in.
fn build_loaded_editors(
    mut windows: Query<(Entity, &mut GestureEditorState)>,
    model: Option<Res<InventoryModel>>,
    translator: Translator,
    mut commands: Commands,
) {
    for (window, mut state) in &mut windows {
        if state.load != BodyLoad::Loaded || state.ui.is_some() {
            continue;
        }
        let Some(draft) = state.draft.clone() else {
            continue;
        };
        set_status(
            &mut commands,
            state.status,
            "gesture-status-empty",
            DIM_COLOR,
        );
        let named_animations = draft.steps.iter().filter_map(|step| match step {
            GestureStep::Animation { name, asset_id, .. } => Some((name.clone(), *asset_id)),
            _other => None,
        });
        let mut offered = builtin_animations(&translator);
        if let Some(model) = model.as_deref() {
            offered.extend(offered_inventory(model, AssetType::Animation));
        }
        state.animations =
            asset_options(&translator.get("gesture-none"), offered, named_animations);
        let named_sounds = draft.steps.iter().filter_map(|step| match step {
            GestureStep::Sound { name, asset_id, .. } => Some((name.clone(), *asset_id)),
            _other => None,
        });
        let offered_sounds = model
            .as_deref()
            .map(|model| offered_inventory(model, AssetType::Sound))
            .unwrap_or_default();
        state.sounds = asset_options(
            &translator.get("gesture-none"),
            offered_sounds,
            named_sounds,
        );
        state.keys = bindable_keys();
        let ui = spawn_gesture_controls(&mut commands, window, &state, &draft, &translator);
        state.selected = (!draft.steps.is_empty()).then_some(0);
        state.ui = Some(ui);
        state.touch_steps();
    }
}

/// Spawn a captioned row under `parent` and return the row.
fn spawn_caption_row(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    width: f32,
    font_size: f32,
) -> (Entity, Entity) {
    let holder = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            ChildOf(parent),
        ))
        .id();
    let label = spawn_caption(commands, holder, key, font_size);
    commands.entity(label).insert(Node {
        width: Val::Px(width),
        ..default()
    });
    (holder, label)
}

/// Spawn a caption under `parent`.
fn spawn_caption(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Text::default(),
            Translated::new(key),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// Spawn a single-line field under `parent`.
fn spawn_line(
    commands: &mut Commands,
    parent: Entity,
    element: &'static str,
    initial: &str,
    width_glyphs: f32,
    max_characters: usize,
    font_size: f32,
) -> Entity {
    spawn_text_input(
        commands,
        parent,
        &TextInputSpec {
            initial: initial.to_owned(),
            font_size,
            width_glyphs,
            max_characters: Some(max_characters),
            ..TextInputSpec::new(element, TextInputKind::Line)
        },
    )
}

/// Spawn one of the window's buttons.
fn spawn_gesture_button(
    commands: &mut Commands,
    parent: Entity,
    (window, font_size): (Entity, f32),
    click: GestureClick,
    label: UiLabel,
    element: &str,
) -> (Entity, Entity) {
    let spawned = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(label, element)
            .colors(CONTROL_BACKGROUND, CONTROL_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size)
            .no_wrap(),
    );
    commands
        .entity(spawned.button)
        .insert(GestureButton { window, click })
        .observe(on_gesture_button);
    (spawned.button, spawned.label)
}

/// Spawn one of the window's checkboxes.
fn spawn_gesture_checkbox(
    commands: &mut Commands,
    parent: Entity,
    (window, font_size): (Entity, f32),
    check: GestureCheck,
    element: &'static str,
    key: &'static str,
) -> Entity {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element,
            label: key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    )
    .checkbox;
    commands
        .entity(checkbox)
        .insert(GestureCheckbox { window, check })
        .observe(on_gesture_checkbox);
    checkbox
}

/// Build the editor's controls into the window's content slot.
fn spawn_gesture_controls(
    commands: &mut Commands,
    window: Entity,
    state: &GestureEditorState,
    draft: &GestureAsset,
    translator: &Translator,
) -> GestureEditorUi {
    let body = commands
        .spawn((
            Node {
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("gesture-editor:body"),
            ChildOf(state.content),
        ))
        .id();
    let caption_width = 96.0;
    let font_size = state.font_size;
    let at = (window, font_size);

    let (holder, _label) = spawn_caption_row(
        commands,
        body,
        "gesture-description",
        caption_width,
        font_size,
    );
    let description = spawn_line(
        commands,
        holder,
        "gesture-description",
        &state.description,
        22.0,
        MAX_DESCRIPTION_BYTES,
        font_size,
    );
    let (holder, _label) =
        spawn_caption_row(commands, body, "gesture-trigger", caption_width, font_size);
    let trigger = spawn_line(
        commands,
        holder,
        "gesture-trigger",
        &draft.trigger,
        22.0,
        MAX_TRIGGER_BYTES,
        font_size,
    );
    let (holder, replace_label) =
        spawn_caption_row(commands, body, "gesture-replace", caption_width, font_size);
    let replace = spawn_line(
        commands,
        holder,
        "gesture-replace",
        &draft.replacement,
        22.0,
        MAX_REPLACE_BYTES,
        font_size,
    );

    let (holder, _label) = spawn_caption_row(
        commands,
        body,
        "gesture-shortcut-key",
        caption_width,
        font_size,
    );
    let modifier_labels = [
        translator.get("gesture-none"),
        translator.get("gesture-modifier-shift"),
        translator.get("gesture-modifier-ctrl"),
    ];
    let modifier = spawn_combo(
        commands,
        holder,
        &ComboSpec {
            element: "gesture-modifier",
            labels: &modifier_labels,
            active: modifier_index(draft.mask),
            tab_index: 0,
            font_size,
            translate_labels: false,
        },
    );
    let mut key_labels = vec![translator.get("gesture-none")];
    key_labels.extend(state.keys.iter().map(|key| key_label(*key)));
    let key_active = state
        .keys
        .iter()
        .position(|key| *key == draft.key)
        .map_or(0, |index| index.saturating_add(1));
    let key = spawn_combo(
        commands,
        holder,
        &ComboSpec {
            element: "gesture-key",
            labels: &key_labels,
            active: key_active,
            tab_index: 0,
            font_size,
            translate_labels: false,
        },
    );

    // The Library beside the Steps.
    let lists = commands
        .spawn((
            Node {
                align_items: AlignItems::FlexStart,
                ..row(Val::Px(8.0))
            },
            ChildOf(body),
        ))
        .id();
    let library_column = commands
        .spawn((
            Node {
                ..column(Val::Px(2.0))
            },
            ChildOf(lists),
        ))
        .id();
    let _caption = spawn_caption(commands, library_column, "gesture-library", font_size);
    let library = StepKind::ALL.map(|kind| {
        spawn_gesture_button(
            commands,
            library_column,
            at,
            GestureClick::Library {
                kind,
                double: false,
            },
            UiLabel::key(kind.library_key()),
            &format!("gesture-library-{}", kind.slug()),
        )
        .0
    });
    let (add, _label) = spawn_gesture_button(
        commands,
        library_column,
        at,
        GestureClick::Add,
        UiLabel::key("gesture-add"),
        "gesture-add",
    );

    let steps_column = commands
        .spawn((
            Node {
                ..column(Val::Px(2.0))
            },
            ChildOf(lists),
        ))
        .id();
    let _caption = spawn_caption(commands, steps_column, "gesture-steps", font_size);
    let steps = commands
        .spawn((
            Node {
                width: Val::Px(210.0),
                height: Val::Px(STEPS_HEIGHT),
                overflow: Overflow::scroll_y(),
                border: UiRect::all(Val::Px(1.0)),
                ..column(Val::Px(0.0))
            },
            BorderColor::all(CONTROL_BORDER),
            BackgroundColor(CONTROL_BACKGROUND),
            Name::new("gesture-steps:list"),
            ChildOf(steps_column),
        ))
        .id();
    let step_buttons = commands
        .spawn((
            Node {
                ..row(Val::Px(4.0))
            },
            ChildOf(steps_column),
        ))
        .id();
    let (up, _label) = spawn_gesture_button(
        commands,
        step_buttons,
        at,
        GestureClick::Up,
        UiLabel::key("gesture-up"),
        "gesture-up",
    );
    let (down, _label) = spawn_gesture_button(
        commands,
        step_buttons,
        at,
        GestureClick::Down,
        UiLabel::key("gesture-down"),
        "gesture-down",
    );
    let (remove, _label) = spawn_gesture_button(
        commands,
        step_buttons,
        at,
        GestureClick::Remove,
        UiLabel::key("gesture-remove"),
        "gesture-remove",
    );

    // The selected step's options.
    let options_label = spawn_caption(commands, body, "gesture-options-none", font_size);
    let panel = |commands: &mut Commands| {
        commands
            .spawn((
                Node {
                    display: Display::None,
                    ..column(Val::Px(4.0))
                },
                ChildOf(body),
            ))
            .id()
    };
    let animation_panel = panel(commands);
    let animation_labels: Vec<String> = state
        .animations
        .iter()
        .map(|option| option.label.clone())
        .collect();
    let animation = spawn_combo(
        commands,
        animation_panel,
        &ComboSpec {
            element: "gesture-animation",
            labels: &animation_labels,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: false,
        },
    );
    let mode_labels = [
        "gesture-animation-start".to_owned(),
        "gesture-animation-stop".to_owned(),
    ];
    let animation_mode = spawn_radio_group(
        commands,
        animation_panel,
        &RadioSpec {
            element: "gesture-animation-mode",
            labels: &mode_labels,
            active: 0,
            tab_index: 0,
            font_size,
            layout: RadioLayout::Row,
            translate_labels: true,
        },
    );
    let sound_panel = panel(commands);
    let sound_labels: Vec<String> = state
        .sounds
        .iter()
        .map(|option| option.label.clone())
        .collect();
    let sound = spawn_combo(
        commands,
        sound_panel,
        &ComboSpec {
            element: "gesture-sound",
            labels: &sound_labels,
            active: 0,
            tab_index: 0,
            font_size,
            translate_labels: false,
        },
    );
    let chat_panel = panel(commands);
    let chat = spawn_line(
        commands,
        chat_panel,
        "gesture-chat",
        "",
        28.0,
        MAX_CHAT_BYTES,
        font_size,
    );
    let wait_panel = panel(commands);
    let wait_checks = [
        spawn_gesture_checkbox(
            commands,
            wait_panel,
            at,
            GestureCheck::KeyRelease,
            "gesture-wait-key-release",
            "gesture-wait-key-release",
        ),
        spawn_gesture_checkbox(
            commands,
            wait_panel,
            at,
            GestureCheck::Animations,
            "gesture-wait-animations",
            "gesture-wait-animations",
        ),
        spawn_gesture_checkbox(
            commands,
            wait_panel,
            at,
            GestureCheck::Time,
            "gesture-wait-time",
            "gesture-wait-time",
        ),
    ];
    let wait_time = spawn_text_input(
        commands,
        wait_panel,
        &TextInputSpec {
            initial: String::new(),
            font_size,
            width_glyphs: 8.0,
            ..TextInputSpec::new("gesture-wait-seconds", TextInputKind::Float)
        },
    );

    let help = spawn_caption(commands, body, "gesture-help", font_size);
    commands.entity(help).insert(text_role(DIM_COLOR));

    let footer = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(8.0))
            },
            ChildOf(body),
        ))
        .id();
    let active = spawn_gesture_checkbox(
        commands,
        footer,
        at,
        GestureCheck::Active,
        "gesture-active",
        "gesture-active",
    );
    let (preview, preview_label) = spawn_gesture_button(
        commands,
        footer,
        at,
        GestureClick::Preview,
        UiLabel::key("gesture-preview"),
        "gesture-preview",
    );
    let save = spawn_save_button(commands, footer, "gesture-save", "gesture-save", font_size);

    GestureEditorUi {
        description,
        trigger,
        replace,
        replace_label,
        modifier,
        key,
        library,
        add,
        steps,
        up,
        down,
        remove,
        options_label,
        panels: [animation_panel, sound_panel, chat_panel, wait_panel],
        animation,
        animation_mode,
        sound,
        chat,
        wait_checks,
        wait_time,
        active,
        preview,
        preview_label,
        save,
    }
}

// ---------------------------------------------------------------------------
// Presses.
// ---------------------------------------------------------------------------

/// A press on one of a window's buttons or rows: queue it on the window.
fn on_gesture_button(
    mut press: On<PointerPress>,
    buttons: Query<&GestureButton>,
    disabled: DisabledButtons,
    double_click: DoubleClickWindow,
    mut windows: Query<&mut GestureEditorState>,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(button) = buttons.get(press.entity).copied() else {
        return;
    };
    press.propagate(false);
    let Ok(mut state) = windows.get_mut(button.window) else {
        return;
    };
    let click = match button.click {
        GestureClick::Library { kind, .. } => {
            let now = double_click.now_secs();
            let double =
                state.library == Some(kind) && double_click.holds(now - state.library_pressed_at);
            state.library_pressed_at = if double { f64::NEG_INFINITY } else { now };
            GestureClick::Library { kind, double }
        }
        other => other,
    };
    state.clicks.push(click);
}

/// A checkbox of a window was toggled: change the selected wait step, or ask
/// for the gesture to be turned on or off.
fn on_gesture_checkbox(
    change: On<ValueChange<bool>>,
    boxes: Query<&GestureCheckbox>,
    mut windows: Query<&mut GestureEditorState>,
) {
    let Ok(checkbox) = boxes.get(change.source).copied() else {
        return;
    };
    let Ok(mut state) = windows.get_mut(checkbox.window) else {
        return;
    };
    let flag = match checkbox.check {
        GestureCheck::Active => {
            state.active_request = Some(change.value);
            return;
        }
        GestureCheck::KeyRelease => WaitStepFlags::KEY_RELEASE,
        GestureCheck::Animations => WaitStepFlags::ALL_ANIMATIONS,
        GestureCheck::Time => WaitStepFlags::TIME,
    };
    if let Some(GestureStep::Wait { flags, .. }) = state.selected_step_mut() {
        let bits = if change.value {
            flags.bits() | flag.bits()
        } else {
            flags.bits() & !flag.bits()
        };
        *flags = WaitStepFlags::from_bits(bits);
        state.touch_steps();
    }
}

/// Carry out the queued presses: pick, add, move, remove, preview.
fn apply_gesture_clicks(
    mut windows: Query<&mut GestureEditorState>,
    manager: Option<Res<GestureManager>>,
    mut previews: MessageWriter<PreviewGesture>,
) {
    for mut state in &mut windows {
        let clicks = core::mem::take(&mut state.clicks);
        for click in clicks {
            match click {
                GestureClick::Library { kind, double } => {
                    state.library = Some(kind);
                    state.touch_steps();
                    if double {
                        add_step(&mut state, kind);
                    }
                }
                GestureClick::Add => {
                    if let Some(kind) = state.library {
                        add_step(&mut state, kind);
                    }
                }
                GestureClick::Step(index) => {
                    state.selected = Some(usize::from(index));
                    state.touch_steps();
                }
                GestureClick::Up | GestureClick::Down => {
                    let up = click == GestureClick::Up;
                    let Some(index) = state.selected else {
                        continue;
                    };
                    let moved = state
                        .draft
                        .as_mut()
                        .and_then(|draft| move_step(&mut draft.steps, index, up));
                    if let Some(moved) = moved {
                        state.selected = Some(moved);
                        state.touch_steps();
                    }
                }
                GestureClick::Remove => {
                    let Some(index) = state.selected else {
                        continue;
                    };
                    let Some(draft) = state.draft.as_mut() else {
                        continue;
                    };
                    if index < draft.steps.len() {
                        let _removed = draft.steps.remove(index);
                    }
                    let remaining = draft.steps.len();
                    state.selected =
                        (remaining > 0).then(|| index.min(remaining.saturating_sub(1)));
                    // Another step now sits at this index: its options are
                    // to be shown, not the removed one's kept.
                    state.options_for = None;
                    state.touch_steps();
                }
                GestureClick::Preview => {
                    let item_id = state.source.item_id();
                    let playing = manager
                        .as_deref()
                        .is_some_and(|manager| manager.is_previewing(item_id));
                    previews.write(PreviewGesture {
                        item_id,
                        gesture: if playing { None } else { state.draft.clone() },
                    });
                }
            }
        }
    }
}

/// Append a step of `kind` and select it (`addStep`).
fn add_step(state: &mut GestureEditorState, kind: StepKind) {
    let Some(draft) = state.draft.as_mut() else {
        return;
    };
    draft.steps.push(kind.new_step());
    state.selected = Some(draft.steps.len().saturating_sub(1));
    state.touch_steps();
}

// ---------------------------------------------------------------------------
// Reading the controls back.
// ---------------------------------------------------------------------------

/// Fold what was typed into the draft: the description, trigger and
/// replacement, the selected chat step's line and wait step's time.
fn read_gesture_fields(
    mut windows: Query<(&mut GestureEditorState, &mut UnsavedWork)>,
    mut fields: Query<&mut EditableText>,
) {
    for (mut state, mut unsaved) in &mut windows {
        let Some(ui) = state.ui.clone() else {
            continue;
        };
        let value = |fields: &Query<&mut EditableText>, entity: Entity| {
            fields
                .get(entity)
                .ok()
                .map(|field| field.value().to_string())
        };
        if let Some(typed) = value(&fields, ui.description) {
            let accepted = description_text(&typed);
            if accepted != typed
                && let Ok(mut field) = fields.get_mut(ui.description)
            {
                field.editor.set_text(&accepted);
            }
            if state.description != accepted {
                state.description = accepted;
            }
        }
        if let Some(typed) = value(&fields, ui.trigger) {
            let trigger = clip_bytes(&typed, MAX_TRIGGER_BYTES);
            if let Some(draft) = state.draft.as_mut()
                && draft.trigger != trigger
            {
                draft.trigger = trigger;
            }
        }
        if let Some(typed) = value(&fields, ui.replace) {
            let replacement = clip_bytes(&typed, MAX_REPLACE_BYTES);
            if let Some(draft) = state.draft.as_mut()
                && draft.replacement != replacement
            {
                draft.replacement = replacement;
            }
        }
        // The step fields belong to the step they were last set for; until
        // the options follow a new selection they still hold the old step's.
        let options_current = state
            .options_for
            .is_some_and(|(selected, _revision)| selected == state.selected);
        if options_current {
            let chat = value(&fields, ui.chat).map(|typed| clip_bytes(&typed, MAX_CHAT_BYTES));
            let seconds = value(&fields, ui.wait_time)
                .and_then(|typed| typed.trim().parse::<f32>().ok())
                .map(|seconds| seconds.clamp(0.0, MAX_WAIT_SECONDS));
            let mut changed = false;
            match state.selected_step_mut() {
                Some(GestureStep::Chat { text, flags }) => {
                    if let Some(chat) = chat
                        && *text != chat
                    {
                        *text = chat;
                        *flags = 0;
                        changed = true;
                    }
                }
                Some(GestureStep::Wait { seconds: held, .. }) => {
                    if let Some(seconds) = seconds
                        && (*held - seconds).abs() > f32::EPSILON
                    {
                        *held = seconds;
                        changed = true;
                    }
                }
                _other => {}
            }
            if changed {
                state.touch_steps();
                // The rows follow, the fields stay as typed.
                state.options_for = Some((state.selected, state.steps_revision));
            }
        }
        let dirty = state.dirty();
        if unsaved.dirty != dirty {
            unsaved.dirty = dirty;
        }
    }
}

/// Fold the combos and the Start / Stop radio into the draft.
fn read_gesture_choices(
    mut changes: MessageReader<ComboChanged>,
    mut windows: Query<&mut GestureEditorState>,
    radios: Query<&RadioSelection>,
) {
    let changes: Vec<ComboChanged> = changes.read().copied().collect();
    for mut state in &mut windows {
        let Some(ui) = state.ui.clone() else {
            continue;
        };
        for change in &changes {
            if change.combo == ui.modifier {
                if let Some(draft) = state.draft.as_mut() {
                    draft.mask = modifier_mask(change.active);
                }
            } else if change.combo == ui.key {
                let key = change
                    .active
                    .checked_sub(1)
                    .and_then(|index| state.keys.get(index).copied())
                    .unwrap_or(GestureKey::NONE);
                if let Some(draft) = state.draft.as_mut() {
                    draft.key = key;
                }
            } else if change.combo == ui.animation {
                let option = state.animations.get(change.active).cloned();
                if let Some(GestureStep::Animation { name, asset_id, .. }) =
                    state.selected_step_mut()
                {
                    let option = option.filter(|option| !option.asset_id.is_nil());
                    *name = option
                        .as_ref()
                        .map(|option| option.label.clone())
                        .unwrap_or_default();
                    *asset_id = option.map_or_else(Uuid::nil, |option| option.asset_id);
                    state.touch_steps();
                }
            } else if change.combo == ui.sound {
                let option = state.sounds.get(change.active).cloned();
                if let Some(GestureStep::Sound {
                    name,
                    asset_id,
                    flags,
                }) = state.selected_step_mut()
                {
                    let option = option.filter(|option| !option.asset_id.is_nil());
                    *name = option
                        .as_ref()
                        .map(|option| option.label.clone())
                        .unwrap_or_default();
                    *asset_id = option.map_or_else(Uuid::nil, |option| option.asset_id);
                    *flags = 0;
                    state.touch_steps();
                }
            }
        }
        let stop = radios
            .get(ui.animation_mode)
            .is_ok_and(|selection| selection.active == 1);
        let mut changed = false;
        if state
            .options_for
            .is_some_and(|(selected, _revision)| selected == state.selected)
            && let Some(GestureStep::Animation { flags, .. }) = state.selected_step_mut()
        {
            let wanted = if stop {
                AnimationStepFlags::STOP
            } else {
                AnimationStepFlags::START
            };
            if *flags != wanted {
                *flags = wanted;
                changed = true;
            }
        }
        if changed {
            state.touch_steps();
            state.options_for = Some((state.selected, state.steps_revision));
        }
    }
}

/// Send the Active toggles: turn the gesture on (`ActivateGestures`) or off
/// (`DeactivateGestures`, and out of the outfit), as `onCommitActive` does.
fn apply_active_requests(
    mut windows: Query<&mut GestureEditorState>,
    model: Option<Res<InventoryModel>>,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    for mut state in &mut windows {
        let Some(active) = state.active_request.take() else {
            continue;
        };
        let NotecardSource::Agent { item_id } = state.source else {
            continue;
        };
        if active {
            sl_commands.write(SlCommand(Command::ActivateGestures {
                gestures: vec![GestureActivation {
                    item_id,
                    asset_id: state.asset_id,
                }],
            }));
        } else if let Some(model) = model.as_deref() {
            crate::inventory_actions::deactivate_gestures(model, vec![item_id], &mut sl_commands);
        } else {
            sl_commands.write(SlCommand(Command::DeactivateGestures {
                item_ids: vec![item_id],
            }));
        }
    }
}

// ---------------------------------------------------------------------------
// Showing the draft.
// ---------------------------------------------------------------------------

/// Rebuild a window's step rows when its steps or selection changed.
fn rebuild_step_rows(
    mut windows: Query<(Entity, &mut GestureEditorState)>,
    children: Query<&Children>,
    translator: Translator,
    mut commands: Commands,
) {
    for (window, mut state) in &mut windows {
        let Some(ui) = state.ui.clone() else {
            continue;
        };
        if state.built_revision == Some(state.steps_revision) {
            continue;
        }
        state.built_revision = Some(state.steps_revision);
        let font_size = state.font_size;
        crate::asset_editor::tear_down(&mut commands, &children, ui.steps);
        let steps = state
            .draft
            .as_ref()
            .map(|draft| draft.steps.clone())
            .unwrap_or_default();
        state.step_rows = steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                spawn_gesture_button(
                    &mut commands,
                    ui.steps,
                    (window, font_size),
                    GestureClick::Step(u16::try_from(index).unwrap_or(u16::MAX)),
                    UiLabel::literal(step_label(&translator, step)),
                    &format!("gesture-step-{index}"),
                )
                .0
            })
            .collect();
    }
}

/// Highlight the selected step row and Library row. A pass of its own, a
/// frame after a rebuild: a freshly spawned row has no class list to mark
/// until its spawn has been applied.
fn mark_selected_rows(windows: Query<&GestureEditorState>, mut classes: Query<&mut ClassList>) {
    for state in &windows {
        let Some(ui) = state.ui.as_ref() else {
            continue;
        };
        for (index, row) in state.step_rows.iter().enumerate() {
            set_state_class_on(
                &mut classes,
                *row,
                SELECTED_CLASS,
                state.selected == Some(index),
            );
        }
        for kind in StepKind::ALL {
            if let Some(row) = ui.library.get(kind.index()) {
                set_state_class_on(
                    &mut classes,
                    *row,
                    SELECTED_CLASS,
                    state.library == Some(kind),
                );
            }
        }
    }
}

/// The option controls a selection change rewrites, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct OptionControls<'w, 's> {
    /// The option panels' layout, for which one shows.
    nodes: Query<'w, 's, &'static mut Node>,
    /// The animation and sound combos.
    combos: Query<'w, 's, &'static mut ComboSelection>,
    /// The Start / Stop radio.
    radios: Query<'w, 's, &'static mut RadioSelection>,
    /// The chat and wait-time fields.
    fields: Query<'w, 's, &'static mut EditableText>,
    /// The checked markers already set.
    checked: Query<'w, 's, (), With<Checked>>,
    /// The options caption.
    texts: Query<'w, 's, &'static mut Translated>,
}

/// Point the option controls at the selected step when the selection moved.
fn sync_step_options(
    mut windows: Query<&mut GestureEditorState>,
    controls: OptionControls,
    mut commands: Commands,
) {
    let OptionControls {
        mut nodes,
        mut combos,
        mut radios,
        mut fields,
        checked,
        mut texts,
    } = controls;
    for mut state in &mut windows {
        let Some(ui) = state.ui.clone() else {
            continue;
        };
        if state
            .options_for
            .is_some_and(|(selected, _revision)| selected == state.selected)
            && state.options_for.map(|(_selected, revision)| revision) == Some(state.steps_revision)
        {
            continue;
        }
        let same_step = state
            .options_for
            .is_some_and(|(selected, _revision)| selected == state.selected);
        state.options_for = Some((state.selected, state.steps_revision));
        let step = state.selected_step().cloned();
        let kind = step.as_ref().map(StepKind::of);
        for (index, panel) in ui.panels.iter().enumerate() {
            if let Ok(mut node) = nodes.get_mut(*panel) {
                let display = if kind.map(StepKind::index) == Some(index) {
                    Display::Flex
                } else {
                    Display::None
                };
                if node.display != display {
                    node.display = display;
                }
            }
        }
        if let Ok(mut caption) = texts.get_mut(ui.options_label) {
            let key = match kind {
                Some(StepKind::Animation) => "gesture-options-animation",
                Some(StepKind::Sound) => "gesture-options-sound",
                Some(StepKind::Chat) => "gesture-options-chat",
                Some(StepKind::Wait) => "gesture-options-wait",
                None => "gesture-options-none",
            };
            if caption.key() != key {
                *caption = Translated::new(key);
            }
        }
        // A change made through the controls themselves leaves them as they
        // are: rewriting a field the resident is typing in moves the caret.
        if same_step {
            continue;
        }
        let set_check = |commands: &mut Commands, entity: Entity, on: bool| {
            if checked.contains(entity) != on {
                if on {
                    commands.entity(entity).insert(Checked);
                } else {
                    commands.entity(entity).remove::<Checked>();
                }
            }
        };
        match step {
            Some(GestureStep::Animation {
                asset_id, flags, ..
            }) => {
                let index = state
                    .animations
                    .iter()
                    .position(|option| option.asset_id == asset_id)
                    .unwrap_or(0);
                if let Ok(mut combo) = combos.get_mut(ui.animation) {
                    combo.active = index;
                }
                if let Ok(mut radio) = radios.get_mut(ui.animation_mode) {
                    radio.active = usize::from(flags.contains(AnimationStepFlags::STOP));
                }
            }
            Some(GestureStep::Sound { asset_id, .. }) => {
                let index = state
                    .sounds
                    .iter()
                    .position(|option| option.asset_id == asset_id)
                    .unwrap_or(0);
                if let Ok(mut combo) = combos.get_mut(ui.sound) {
                    combo.active = index;
                }
            }
            Some(GestureStep::Chat { text, .. }) => {
                if let Ok(mut field) = fields.get_mut(ui.chat) {
                    field.editor.set_text(&text);
                }
            }
            Some(GestureStep::Wait { seconds, flags }) => {
                let [release, animations, time] = ui.wait_checks;
                set_check(
                    &mut commands,
                    release,
                    flags.contains(WaitStepFlags::KEY_RELEASE),
                );
                set_check(
                    &mut commands,
                    animations,
                    flags.contains(WaitStepFlags::ALL_ANIMATIONS),
                );
                set_check(&mut commands, time, flags.contains(WaitStepFlags::TIME));
                if let Ok(mut field) = fields.get_mut(ui.wait_time) {
                    field.editor.set_text(&format!("{seconds:.1}"));
                }
            }
            None => {}
        }
    }
}

/// What the control refresh reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct GestureRefreshInputs<'w, 's> {
    /// The runtime, for whether the gesture is active or previewing.
    manager: Option<Res<'w, GestureManager>>,
    /// The settings, for whether gestures are switched on.
    settings: Option<Res<'w, ViewerSettings>>,
    /// The disabled markers already set.
    disabled: DisabledButtons<'w, 's>,
    /// The checked markers already set.
    checked: Query<'w, 's, (), With<Checked>>,
    /// The field values, for the replacement's gate.
    fields: Query<'w, 's, &'static EditableText>,
}

/// Grey what may not be used now and keep Active and Preview truthful — the
/// reference's `LLPreviewGesture::refresh`.
fn refresh_gesture_controls(
    windows: Query<(&GestureEditorState, &UnsavedWork)>,
    inputs: GestureRefreshInputs,
    mut labels: Query<&mut Translated>,
    mut commands: Commands,
) {
    let enabled = gestures_enabled(inputs.settings.as_deref());
    for (state, unsaved) in &windows {
        let Some(ui) = state.ui.as_ref() else {
            continue;
        };
        let item_id = state.source.item_id();
        let previewing = inputs
            .manager
            .as_deref()
            .is_some_and(|manager| manager.is_previewing(item_id));
        let active = inputs
            .manager
            .as_deref()
            .is_some_and(|manager| manager.is_active(item_id));
        let open = !previewing;
        let modifiable = open && state.editable;
        let set = |commands: &mut Commands, entity: Entity, on: bool| {
            set_action_button_enabled(commands, &inputs.disabled, entity, on);
        };
        let agent = matches!(state.source, NotecardSource::Agent { .. });
        set(&mut commands, ui.description, modifiable && agent);
        set(&mut commands, ui.trigger, open);
        let text_of = |entity: Entity| {
            inputs
                .fields
                .get(entity)
                .is_ok_and(|field| !field.value().to_string().is_empty())
        };
        let replace_open = open && (text_of(ui.trigger) || text_of(ui.replace));
        set(&mut commands, ui.replace, replace_open);
        set(&mut commands, ui.replace_label, replace_open);
        set(&mut commands, ui.modifier, open);
        set(&mut commands, ui.key, open);
        for row in ui.library {
            set(&mut commands, row, modifiable);
        }
        set(&mut commands, ui.add, modifiable && state.library.is_some());
        let count = state.draft.as_ref().map_or(0, |draft| draft.steps.len());
        let selected = state.selected.filter(|index| *index < count);
        set(
            &mut commands,
            ui.up,
            modifiable && selected.is_some_and(|index| index > 0),
        );
        set(
            &mut commands,
            ui.down,
            modifiable && selected.is_some_and(|index| index.saturating_add(1) < count),
        );
        set(&mut commands, ui.remove, modifiable && selected.is_some());
        set(&mut commands, ui.steps, modifiable);
        set(&mut commands, ui.animation, modifiable);
        set(&mut commands, ui.animation_mode, modifiable);
        set(&mut commands, ui.sound, modifiable);
        set(&mut commands, ui.chat, modifiable);
        for check in ui.wait_checks {
            set(&mut commands, check, modifiable);
        }
        let timed = matches!(
            state.selected_step(),
            Some(GestureStep::Wait { flags, .. }) if flags.contains(WaitStepFlags::TIME)
        );
        set(&mut commands, ui.wait_time, modifiable && timed);
        set(&mut commands, ui.active, open && agent);
        if inputs.checked.contains(ui.active) != active {
            if active {
                commands.entity(ui.active).insert(Checked);
            } else {
                commands.entity(ui.active).remove::<Checked>();
            }
        }
        set(
            &mut commands,
            ui.preview,
            enabled && (previewing || count > 0),
        );
        if let Ok(mut label) = labels.get_mut(ui.preview_label) {
            let key = if previewing {
                "gesture-stop"
            } else {
                "gesture-preview"
            };
            if label.key() != key {
                *label = Translated::new(key);
            }
        }
        set(
            &mut commands,
            ui.save,
            modifiable && unsaved.dirty && state.pending_save.is_none(),
        );
    }
}

// ---------------------------------------------------------------------------
// Saving.
// ---------------------------------------------------------------------------

/// Save a window's gesture (`saveIfNeeded`): refuse a body the reference would
/// not save, upload it, and write a changed description to the item.
fn save_gesture(
    mut requests: MessageReader<SaveEditorWindow>,
    mut windows: Query<&mut GestureEditorState>,
    model: Option<Res<InventoryModel>>,
    mut sl_commands: MessageWriter<SlCommand>,
    mut notify: MessageWriter<ShowNotification>,
    mut commands: Commands,
) {
    for request in requests.read() {
        let Ok(mut state) = windows.get_mut(request.window) else {
            continue;
        };
        if !state.editable || state.pending_save.is_some() {
            continue;
        }
        let Some(draft) = state.draft.clone() else {
            continue;
        };
        let data = match save_body(&draft) {
            Ok(data) => data,
            Err(refusal) => {
                notify.write(ShowNotification::new(refusal.notification()));
                continue;
            }
        };
        sl_commands.write(SlCommand(Command::UpdateInventoryAsset {
            location: state.source.location(),
            asset_type: UpdatableAssetType::Gesture,
            data,
        }));
        if let NotecardSource::Agent { item_id } = state.source
            && state.description != state.saved_description
            && let Some(mut item) = model
                .as_deref()
                .and_then(|model| model.find_item(item_id))
                .cloned()
        {
            item.description.clone_from(&state.description);
            crate::inventory_properties::send_item_update(&item, &mut sl_commands);
        }
        state.pending_save = Some((draft, state.description.clone()));
        set_status(
            &mut commands,
            state.status,
            "gesture-status-saving",
            DIM_COLOR,
        );
    }
}

/// Report a save's outcome; a saved body is what an active gesture plays from
/// now on.
fn report_gesture_save(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<&mut GestureEditorState>,
    mut inventory: Option<ResMut<InventoryModel>>,
    mut saved: MessageWriter<GestureSaved>,
    mut notify: MessageWriter<ShowNotification>,
    mut commands: Commands,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for mut state in &mut windows {
        for event in &frame {
            let Some((gesture, description)) = state.pending_save.clone() else {
                break;
            };
            match &event.0 {
                SlSessionEvent::AssetUploaded {
                    new_asset,
                    new_inventory_item,
                    created: _,
                } => {
                    let item_id = state.source.item_id();
                    if matches!(new_inventory_item, Some(id) if *id != item_id.uuid()) {
                        continue;
                    }
                    state.pending_save = None;
                    state.asset_id = *new_asset;
                    state.saved = Some(gesture.clone());
                    state.saved_description = description;
                    if let NotecardSource::Agent { item_id } = state.source {
                        if let Some(model) = inventory.as_mut() {
                            let _folder = model.rebind_asset(item_id, *new_asset);
                        }
                        saved.write(GestureSaved {
                            item_id,
                            asset_id: AssetKey::from(*new_asset),
                            gesture,
                        });
                    }
                    set_status(
                        &mut commands,
                        state.status,
                        "gesture-status-saved",
                        DIM_COLOR,
                    );
                }
                SlSessionEvent::AssetUploadFailed { reason } => {
                    warn!("gesture save failed: {reason}");
                    state.pending_save = None;
                    notify.write(
                        ShowNotification::new("GestureSaveFailedReason").arg("REASON", reason),
                    );
                    set_status(
                        &mut commands,
                        state.status,
                        "gesture-status-save-failed",
                        ERROR_COLOR,
                    );
                }
                _other => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The editor as the gallery shows it: the starter gesture, built at once.
pub fn spawn_gesture_editor_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    // The status line at the gallery's text size: `spawn_status` builds the
    // window's at the editors' fixed one.
    let status = spawn_caption(commands, parent, "gesture-status-empty", cx.font_size);
    commands.entity(status).insert(text_role(DIM_COLOR));
    let window = commands
        .spawn((
            Node {
                ..column(Val::Px(0.0))
            },
            ChildOf(parent),
        ))
        .id();
    let state = GestureEditorState {
        content: window,
        source: NotecardSource::Agent {
            item_id: InventoryKey::from(Uuid::nil()),
        },
        editable: true,
        asset_id: Uuid::nil(),
        load: BodyLoad::Loaded,
        draft: Some(starter_gesture("Wave", "Hello, avatar!")),
        saved: None,
        description: String::new(),
        saved_description: String::new(),
        selected: None,
        library: None,
        library_pressed_at: f64::NEG_INFINITY,
        steps_revision: 0,
        built_revision: None,
        step_rows: Vec::new(),
        options_for: None,
        clicks: Vec::new(),
        active_request: None,
        animations: Vec::new(),
        sounds: Vec::new(),
        keys: Vec::new(),
        pending_save: None,
        status,
        font_size: cx.font_size,
        ui: None,
    };
    commands
        .entity(window)
        .insert((UnsavedWork::default(), state));
    window
}

#[cfg(test)]
mod tests {
    use super::{
        AssetOption, MASK_CONTROL, MASK_SHIFT, SaveRefusal, StepDetail, StepKind, USER_ANIMATIONS,
        asset_options, clip_bytes, description_text, modifier_index, modifier_mask, move_step,
        save_body, starter_gesture, step_label_parts,
    };
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{AnimationStepFlags, GestureKey, GestureStep, Uuid, WaitStepFlags};

    /// A chat step saying `text`.
    fn chat(text: &str) -> GestureStep {
        GestureStep::Chat {
            text: text.to_owned(),
            flags: 0,
        }
    }

    /// Every built-in animation the editor offers is one the registry knows.
    #[test]
    fn every_offered_animation_is_built_in() {
        let missing: Vec<&str> = USER_ANIMATIONS
            .iter()
            .filter(|(name, _key)| sl_anim::builtin_animation_by_name(name).is_none())
            .map(|(name, _key)| *name)
            .collect();
        assert_eq!(missing, Vec::<&str>::new());
        assert_eq!(USER_ANIMATIONS.len(), 69);
    }

    /// A fresh step of each kind is the reference's `addStep` default.
    #[test]
    fn a_new_step_is_empty() {
        for kind in StepKind::ALL {
            assert_eq!(StepKind::of(&kind.new_step()), kind);
        }
        assert_eq!(
            step_label_parts(&StepKind::Animation.new_step()),
            ("gesture-step-start-animation", StepDetail::Nothing)
        );
        assert_eq!(
            step_label_parts(&StepKind::Wait.new_step()),
            ("gesture-step-wait", StepDetail::Empty)
        );
    }

    /// Step labels name the kind and what follows it, as `getLabel` does.
    #[test]
    fn step_labels_follow_the_reference() {
        let stop = GestureStep::Animation {
            name: "Wave".to_owned(),
            asset_id: Uuid::nil(),
            flags: AnimationStepFlags::STOP,
        };
        assert_eq!(
            step_label_parts(&stop),
            (
                "gesture-step-stop-animation",
                StepDetail::Text("Wave".to_owned())
            )
        );
        let timed = GestureStep::Wait {
            seconds: 2.25,
            flags: WaitStepFlags::from_bits(
                WaitStepFlags::TIME.bits() | WaitStepFlags::ALL_ANIMATIONS.bits(),
            ),
        };
        assert_eq!(
            step_label_parts(&timed),
            ("gesture-step-wait", StepDetail::Seconds("2.2".to_owned()))
        );
        let animations = GestureStep::Wait {
            seconds: 0.0,
            flags: WaitStepFlags::ALL_ANIMATIONS,
        };
        assert_eq!(
            step_label_parts(&animations),
            ("gesture-step-wait", StepDetail::Animations)
        );
        assert_eq!(
            step_label_parts(&chat("hi")),
            ("gesture-step-chat", StepDetail::Text("hi".to_owned()))
        );
    }

    /// The starter gesture waves, waits for it and says hello.
    #[test]
    fn the_starter_gesture_waves_and_says_hello() {
        let gesture = starter_gesture("Wave", "Hello, avatar!");
        assert_eq!(gesture.key, GestureKey::NONE);
        let kinds: Vec<StepKind> = gesture.steps.iter().map(StepKind::of).collect();
        assert_eq!(
            kinds,
            vec![StepKind::Animation, StepKind::Wait, StepKind::Chat]
        );
        let first = gesture.steps.first().and_then(|step| match step {
            GestureStep::Animation {
                asset_id, flags, ..
            } => Some((*asset_id, *flags)),
            _other => None,
        });
        assert!(first.is_some_and(|(asset_id, _flags)| !asset_id.is_nil()));
        assert_eq!(
            first.map(|(_asset_id, flags)| flags),
            Some(AnimationStepFlags::START)
        );
        assert_eq!(gesture.steps.get(2), Some(&chat("Hello, avatar!")));
    }

    /// Up and Down swap with a neighbour and stop at the ends.
    #[test]
    fn steps_move_within_the_list() {
        let mut steps = vec![chat("a"), chat("b"), chat("c")];
        assert_eq!(move_step(&mut steps, 0, true), None);
        assert_eq!(move_step(&mut steps, 2, false), None);
        assert_eq!(move_step(&mut steps, 1, true), Some(0));
        assert_eq!(steps, vec![chat("b"), chat("a"), chat("c")]);
        assert_eq!(move_step(&mut steps, 1, false), Some(2));
        assert_eq!(steps, vec![chat("b"), chat("c"), chat("a")]);
        assert_eq!(move_step(&mut steps, 5, true), None);
    }

    /// A body past 1000 bytes is refused as too many steps.
    #[test]
    fn a_long_gesture_is_refused() {
        let mut gesture = starter_gesture("Wave", "Hello, avatar!");
        assert_eq!(save_body(&gesture).err(), None);
        gesture.steps = core::iter::repeat_with(|| chat(&"x".repeat(100)))
            .take(20)
            .collect();
        assert_eq!(save_body(&gesture), Err(SaveRefusal::TooManySteps));
    }

    /// Lengths are bytes, cut on a character boundary; a description keeps
    /// printable ASCII without the pipe.
    #[test]
    fn texts_are_held_to_the_reference_rules() {
        assert_eq!(clip_bytes("abcdef", 3), "abc");
        assert_eq!(clip_bytes("aé", 2), "a");
        assert_eq!(description_text("a|b\u{e9}c\n"), "abc");
    }

    /// The modifier rows are None, Shift and Ctrl.
    #[test]
    fn modifiers_map_to_masks() {
        assert_eq!(modifier_index(0), 0);
        assert_eq!(modifier_index(MASK_SHIFT), 1);
        assert_eq!(modifier_index(MASK_CONTROL), 2);
        for index in 0..3 {
            assert_eq!(modifier_index(modifier_mask(index)), index);
        }
    }

    /// An asset a step names but the lists do not offer still gets a row.
    #[test]
    fn a_named_asset_keeps_a_row() {
        let offered = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        let options = asset_options(
            "None",
            vec![AssetOption {
                label: "Offered".to_owned(),
                asset_id: offered,
            }],
            [
                ("Offered".to_owned(), offered),
                ("Kept".to_owned(), other),
                (String::new(), Uuid::nil()),
            ]
            .into_iter(),
        );
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, vec!["None", "Offered", "Kept"]);
    }
}
