//! The **RLVa console** (`rlv_console`): type `@`-commands at your own viewer
//! and watch what each one does.
//!
//! This is the debugging and authoring tool, and it is the only place in the
//! viewer where the *agent itself* is the issuing object. Everything a worn
//! attachment can say, a person can say here — which is exactly how the RLV
//! engine is meant to be exercised, and how the reference's own console works.
//!
//! # What a line does
//!
//! The input takes one chat line, in the form an object would `llOwnerSay`:
//! `@detach=n`, or several commands comma-separated, `@detach=n,fly=n`. The
//! line is run exactly as an object's line is — by the intake
//! ([`RlvConsoleQueue`]), with the **agent's own key** as the issuer
//! (`RlvFloaterConsole::onInput` calls `processCommand(gAgent.getID(), …)`) —
//! and each command's outcome is reported the way the reference reports it:
//!
//! - `INFO:` — accepted, and the held set changed;
//! - `ERR:` — refused (a keyword the dictionary does not know, an option that
//!   does not parse, a duplicate);
//! - `RET:` — retained, held back until the viewer knows more.
//!
//! So a `=force` command is carried out (`@sit:<uuid>=force`,
//! `@remoutfit=force`, `@tpto:…=force`), and a query is answered from the
//! viewer's own inventory, outfit and avatar, as it is for an object. The
//! answer is shown on the reply stream and — as the reference does, which
//! sends every answer through `RlvUtil::sendChatReply` — chatted on the
//! channel the query named, so a script listening there hears it.
//!
//! Because the issuer is the agent, closing the window lifts everything typed
//! into it — the reference clears the agent's own restrictions in `onClose` for
//! exactly this reason, so an experiment cannot leave the viewer restrained
//! after the window that made it is gone.
//!
//! Reference (Firestorm, read-only): `rlvfloaters.cpp` (`RlvFloaterConsole`),
//! `floater_rlv_console.xml`.

use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::input_focus::InputFocus;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui_widgets::Activate;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::SlIdentity;
use sl_rlv::{RLV_PREFIX, RlvCommand, RlvOutcome, RlvState};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_ui_core::i18n::Translated;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, ensure_scrollbar_widget, spawn_scrollbar};
use sl_viewer_ui_core::ui::UiPanelShown;
use sl_viewer_ui_core::ui::{UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, floater_panel,
    floater_shown, spawn_floater,
};
use sl_viewer_ui_widgets::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use sl_viewer_world_api::rlv::{RlvConsoleKind, RlvSession, ViewerRlvExt, rlv_is_enabled};
use uuid::Uuid;

use crate::force::RlvNoWorld;
use crate::intake::{OwnerSayRun, RlvConsoleQueue, apply_owner_say};
use crate::style::{DIM_LABEL_COLOR, FONT_SIZE, spawn_action_button};
use sl_viewer_ui_core::skin::{
    CONSOLE_ERROR_CLASS, CONSOLE_INFO_CLASS, CONSOLE_REPLY_CLASS, LIST_SURFACE_CLASS, TEXT_CLASS,
    set_state_class, text_role,
};

/// The floater's stable id.
pub const CONSOLE_FLOATER_ID: &str = "rlv-console";

/// The width of the input field, in `"0"` advances. It fills its row, so this
/// is only the intrinsic width the fill overrides.
const INPUT_WIDTH_GLYPHS: f32 = 48.0;

/// Logical pixels the transcript scrolls per wheel notch reported in
/// [`MouseScrollUnit::Line`] units — the Conversations transcript's step.
const LINE_SCROLL_PIXELS: f32 = 48.0;

/// A scroll offset past any transcript's end: `bevy_ui` clamps it to the
/// scrollable range at layout, so writing it is "show the newest line".
const SCROLL_TO_BOTTOM: f32 = 1.0e6;

// --- Pure command handling ------------------------------------------------

/// What the console decided about one submitted line, before it touched the
/// state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleVerdict {
    /// Nothing was typed; nothing to do and nothing to say.
    Empty,
    /// RLV is switched off, so the line is not run.
    Disabled,
    /// The line does not start with `@`, or carries no command after it.
    NotACommand,
    /// The commands to run, in the order they were written.
    Run(Vec<String>),
}

/// Classify a submitted line the way the reference's `onInput` does: an empty
/// field does nothing, a viewer with RLV off says so, a line that is not an
/// `@`-command says so, and anything else is split on commas into the commands
/// to run.
///
/// The reference also requires more than three characters, which is its way of
/// rejecting `@` alone and `@x`; splitting and dropping the empty pieces says
/// the same thing without a magic length, and correctly accepts the shortest
/// real command there is (`@fly=n`).
#[must_use]
pub fn classify(line: &str, rlv_enabled: bool) -> ConsoleVerdict {
    let line = line.trim();
    if line.is_empty() {
        return ConsoleVerdict::Empty;
    }
    if !rlv_enabled {
        return ConsoleVerdict::Disabled;
    }
    let Some(body) = line.strip_prefix(RLV_PREFIX) else {
        return ConsoleVerdict::NotACommand;
    };
    let commands: Vec<String> = body
        .split(',')
        .map(|part| part.trim().to_lowercase())
        .filter(|part| !part.is_empty())
        .collect();
    if commands.is_empty() {
        return ConsoleVerdict::NotACommand;
    }
    ConsoleVerdict::Run(commands)
}

/// Which console stream an outcome is reported on — the reference's INFO / ERR
/// split. (Its third stream, `RET:`, has no outcome here that could fill it;
/// see [`RlvConsoleKind`].)
#[must_use]
pub const fn outcome_stream(outcome: RlvOutcome) -> RlvConsoleKind {
    if outcome.succeeded() {
        RlvConsoleKind::Info
    } else {
        RlvConsoleKind::Error
    }
}

/// The short word appended to a reported command, naming what happened to it —
/// the reference's `getStringFromReturnCode`. `None` for a plain success, which
/// needs no explaining.
///
/// The wildcard arm is not laziness: [`RlvOutcome`] is `#[non_exhaustive]`, so
/// a variant added to the engine later must still report *something* rather
/// than fail to compile a window that has nothing to say about it.
#[must_use]
pub const fn outcome_suffix(outcome: RlvOutcome) -> Option<&'static str> {
    match outcome {
        RlvOutcome::Success => None,
        RlvOutcome::SuccessDuplicate => Some("already set"),
        RlvOutcome::SuccessUnset => Some("was not set"),
        RlvOutcome::SuccessDeprecated => Some("deprecated spelling"),
        RlvOutcome::SuccessDelayed => Some("delayed"),
        RlvOutcome::FailedThrottled => Some("throttled"),
        RlvOutcome::FailedBlocked => Some("blocked object"),
        RlvOutcome::NotAStateChange => Some("not a restriction"),
        RlvOutcome::FailedParam => Some("unknown command"),
        RlvOutcome::FailedOption => Some("bad option"),
        RlvOutcome::FailedLock => Some("already held by another object"),
        RlvOutcome::FailedUnheldBehaviour => Some("behaviour not held"),
        RlvOutcome::FailedNoBehaviour => Some("no active behaviours"),
        RlvOutcome::FailedNoSharedRoot => Some("no #RLV folder"),
        RlvOutcome::FailedDisabled => Some("turned off in your settings"),
        _ => Some("failed"),
    }
}

/// How one command is written on its console line: the command as typed, with
/// the outcome's word in brackets where there is one.
#[must_use]
pub fn report_line(command: &str, outcome: RlvOutcome) -> String {
    match outcome_suffix(outcome) {
        Some(suffix) => format!("{RLV_PREFIX}{command} ({suffix})"),
        None => format!("{RLV_PREFIX}{command}"),
    }
}

/// Whether this outcome is one the `RLVaDebugHideUnsetDuplicate` setting hides:
/// a command that set nothing new, or lifted nothing that was held.
#[must_use]
pub const fn is_unset_or_duplicate(outcome: RlvOutcome) -> bool {
    matches!(
        outcome,
        RlvOutcome::SuccessDuplicate | RlvOutcome::SuccessUnset
    )
}

/// What the console shows for one line it ran: each command's report, then
/// each answer as the asking script would have heard it, `<channel>: <text>`
/// (an empty answer shown as an empty one).
#[must_use]
pub fn console_lines(run: &OwnerSayRun) -> Vec<(RlvConsoleKind, String)> {
    run.echo
        .iter()
        .cloned()
        .chain(run.replies.iter().map(|reply| {
            (
                RlvConsoleKind::Reply,
                format!("{}: {}", reply.channel, reply.message),
            )
        }))
        .collect()
}

/// One command written back the way it arrived —
/// `keyword[:option]=param` — which is what the console echoes so a typo is
/// visible in the report line, not normalised away.
#[must_use]
pub fn command_text(command: &RlvCommand) -> String {
    let option = command
        .option
        .as_ref()
        .map(|option| format!(":{option}"))
        .unwrap_or_default();
    if command.param_text.is_empty() {
        format!("{}{option}", command.keyword)
    } else {
        format!("{}{option}={}", command.keyword, command.param_text)
    }
}

// --- Resources ------------------------------------------------------------

/// The floater's retained entities.
#[derive(Resource, Debug)]
struct ConsoleUi {
    /// The transcript's scrolling box.
    transcript: Entity,
    /// The column inside it holding one text node per console line.
    lines: Entity,
    /// The input field's `EditableText` entity.
    input: Entity,
}

/// What the transcript view was last built against, so a rebuild only happens
/// when a line was appended.
#[derive(Resource, Debug, Default)]
struct ConsoleView {
    /// The console revision the lines were written at.
    built_revision: u64,
    /// Whether the lines have been written at least once.
    built: bool,
    /// Whether the floater was open on the previous frame, so a close can be
    /// noticed and the agent's own restrictions lifted.
    was_open: bool,
}

// --- Plugin ---------------------------------------------------------------

/// Registers the RLVa console and its systems.
#[derive(Debug, Clone, Copy, Default)]
pub struct RlvConsolePlugin;

impl Plugin for RlvConsolePlugin {
    fn build(&self, app: &mut App) {
        // The transcript's bar is the shared widget, which hides it while
        // every line fits.
        ensure_scrollbar_widget(app);
        app.init_resource::<ConsoleView>()
            // Where a typed line waits for the intake
            // ([`RlvIntakePlugin`](crate::intake::RlvIntakePlugin)), which runs
            // it; a host without the intake only echoes what is typed.
            .init_resource::<RlvConsoleQueue>()
            .add_systems(
                Startup,
                spawn_console_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    submit_console_line,
                    bind_console_lines,
                    scroll_console_transcript,
                )
                    .chain()
                    .run_if(floater_shown(CONSOLE_FLOATER_ID)),
            )
            // Not gated: the whole point is to notice the frame the window
            // *stopped* being shown.
            .add_systems(Update, clear_console_restrictions_on_close);
    }
}

// --- Floater --------------------------------------------------------------

/// The RLVa console's [`FloaterSpec`].
#[must_use]
pub fn rlv_console_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: CONSOLE_FLOATER_ID,
        title: "RLVa Console".to_owned(),
        position: Vec2::new(300.0, 140.0),
        default_size: Some(Vec2::new(560.0, 320.0)),
        min_size: Some(Vec2::new(360.0, 200.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: chrome only.
fn spawn_console_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, rlv_console_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("rlv-console-title"));
    let builder = commands.register_system(build_console_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build: the transcript above, the input and Clear below.
fn build_console_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let ui = spawn_console_content(&mut commands, handle.content, FONT_SIZE);
    commands.insert_resource(ui);
}

/// Build the console's content into `parent` at `font_size`: the transcript
/// and its scrollbar, the prompt, the input and the Clear button. Shared by the
/// live floater's first-open build and its specimen.
///
/// The transcript is a plain scrolling column of wrapping lines — the
/// Conversations transcript's shape — not a virtualized list: it holds at most
/// [`RLV_CONSOLE_CAPACITY`](sl_viewer_world_api::rlv::RLV_CONSOLE_CAPACITY)
/// lines, and a list's uniform rows could only cut a long command short where
/// the reference wraps it.
fn spawn_console_content(commands: &mut Commands, parent: Entity, font_size: f32) -> ConsoleUi {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(4.0))
            },
            Name::new("rlv-console-content"),
            ChildOf(parent),
        ))
        .id();

    // The transcript and its scrollbar share a row that takes the spare
    // height.
    let transcript_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..row(Val::ZERO)
            },
            Name::new("rlv-console-transcript-row"),
            ChildOf(content),
        ))
        .id();
    let transcript = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                overflow: Overflow::scroll_y(),
                // A column, so the lines below are laid out along the
                // scrolled axis and grow it, rather than being stretched to
                // this box's height and spilling out of it.
                flex_direction: FlexDirection::Column,
                ..default()
            },
            ScrollPosition::default(),
            // The lines' face, from the skin (`--list-bg`), plus the
            // field-family text roles the class re-roots for a light list.
            // See `LIST_SURFACE_CLASS`.
            ClassList::new_with_classes([LIST_SURFACE_CLASS]),
            // Not a focus stop: unlike the virtualized list this replaced, a
            // scroll box has no keys of its own (the Conversations
            // transcript's arrangement), so the input is the first stop.
            // Blocking, so the wheel over the transcript scrolls it and does
            // not also zoom the world camera.
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("rlv-console-transcript"),
            ChildOf(transcript_row),
        ))
        .id();
    spawn_scrollbar(
        commands,
        transcript_row,
        ScrollTarget::Container(transcript),
        Node::default(),
        "rlv-console-transcript-scrollbar",
    );
    let lines = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // Its full height, however long: the scroll box above clips it.
                flex_shrink: 0.0,
                ..column(Val::ZERO)
            },
            Pickable::IGNORE,
            Name::new("rlv-console-lines"),
            ChildOf(transcript),
        ))
        .id();

    let input_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..row(Val::Px(6.0))
            },
            Name::new("rlv-console-input-row"),
            ChildOf(content),
        ))
        .id();
    commands.spawn((
        Text::new(RlvConsoleKind::Input.prefix().to_owned()),
        UiFont::Mono.at(font_size),
        text_role(DIM_LABEL_COLOR),
        Pickable::IGNORE,
        Name::new("rlv-console-prompt"),
        ChildOf(input_row),
    ));
    let input = spawn_text_input(
        commands,
        input_row,
        &TextInputSpec {
            tab_index: 0,
            font_size,
            width_glyphs: INPUT_WIDTH_GLYPHS,
            fill: true,
            // The prompt beside it is a `>` glyph, not a caption.
            name_key: Some("rlv-console-input-name"),
            ..TextInputSpec::new("rlv-console-input", TextInputKind::Line)
        },
    );
    spawn_clear_button(commands, input_row, font_size);

    ConsoleUi {
        transcript,
        lines,
        input,
    }
}

/// The Clear button: empty the transcript.
///
/// The session is optional so a press in a host that has none (the gallery's
/// specimen) is a no-op rather than a failed observer.
fn spawn_clear_button(commands: &mut Commands, parent: Entity, font_size: f32) {
    let button = spawn_action_button(commands, parent, "rlv-console-clear", 2, font_size);
    commands.entity(button).observe(
        move |_activate: On<Activate>, session: Option<ResMut<RlvSession>>| {
            if let Some(mut session) = session {
                session.clear_console();
            }
        },
    );
}

// --- Gallery specimen -----------------------------------------------------

/// The lines the console specimen types, in order: a restriction pair that
/// lands, an unknown keyword that is refused, an extension read that is
/// answered, and a query that is accepted but unanswered — one of each thing a
/// transcript line can be.
const SPECIMEN_LINES: [&str; 4] = [
    "@detach=n,fly=n",
    "@notacommand=n",
    "@getdebug_avatarsex=2222",
    "@getoutfit=2222",
];

/// The RLVa console's gallery / `ui_test` specimen: the live content, built by
/// the same `spawn_console_content` the floater is, with a transcript made by
/// running `SPECIMEN_LINES` through the intake's own [`apply_owner_say`]
/// against a fresh state and an empty world, and drawn by the live line
/// builder.
pub fn spawn_rlv_console_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: sl_viewer_ui_core::ui_element::ElementCx,
) -> Entity {
    let ui = spawn_console_content(commands, parent, cx.font_size);
    let mut state = RlvState::new();
    let mut ext = ViewerRlvExt {
        settings: None,
        facts: sl_viewer_world_api::rlv::RlvExtFacts {
            aspect_ratio: Some(1.5),
            avatar_is_male: Some(false),
        },
    };
    let mut environment = sl_viewer_world_api::rlv::RlvEnvironmentSlot::default();
    let mut world = RlvNoWorld::default();
    let mut transcript = Vec::new();
    for line in SPECIMEN_LINES {
        // Echoed first, the way `submit_console_line` logs what was typed.
        transcript.push((RlvConsoleKind::Input, line.to_owned()));
        let run = apply_owner_say(
            &mut state,
            Uuid::nil(),
            Uuid::nil(),
            line,
            false,
            &mut ext,
            &mut environment,
            &mut world,
        );
        transcript.extend(console_lines(&run));
    }
    for (kind, text) in &transcript {
        let _line = spawn_console_line(
            commands,
            ui.lines,
            *kind,
            cx.text(&console_line_text(*kind, text)),
            cx.font_size,
        );
    }
    parent
}

// --- Systems --------------------------------------------------------------

/// Run a line when the input field is committed with `Enter`.
///
/// The single-line field deliberately leaves `Enter` for its consumer (the chat
/// bar relies on that too), so the console owns the key: on a press while the
/// input has focus, take the text, clear the field, and run it. The press is
/// consumed so nothing downstream sees it as a second submit.
#[expect(
    clippy::too_many_arguments,
    reason = "the key, the focus, the field, its layout, and the three places a line goes"
)]
fn submit_console_line(
    mut keyboard: ResMut<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    ui: Option<Res<ConsoleUi>>,
    settings: Option<Res<ViewerSettings>>,
    mut session: ResMut<RlvSession>,
    mut queue: ResMut<RlvConsoleQueue>,
    mut fields: Query<&mut EditableText>,
    mut contexts: (ResMut<FontCx>, ResMut<LayoutCx>),
) {
    let Some(ui) = ui else {
        return;
    };
    if !keyboard.just_pressed(KeyCode::Enter) {
        return;
    }
    if focus.get() != Some(ui.input) {
        return;
    }
    let Ok(mut field) = fields.get_mut(ui.input) else {
        return;
    };
    let typed = field.value().to_string();
    if typed.trim().is_empty() {
        return;
    }
    // Clear the field for the next line, caret at the start — the chat bar's
    // own reset, so the two behave the same.
    field.editor_mut().set_text("");
    let mut driver = field.editor_mut().driver(&mut contexts.0, &mut contexts.1);
    driver.refresh_layout();
    driver.move_to_text_start();
    keyboard.clear_just_pressed(KeyCode::Enter);

    let enabled = rlv_is_enabled(settings.as_deref());
    session.log(RlvConsoleKind::Input, typed.clone());
    match classify(&typed, enabled) {
        ConsoleVerdict::Empty => {}
        ConsoleVerdict::Disabled => {
            session.log(RlvConsoleKind::Error, "RLVa is disabled");
        }
        ConsoleVerdict::NotACommand => {
            session.log(RlvConsoleKind::Error, "Invalid command");
        }
        // The intake runs it, as the agent — see the module documentation —
        // and reports it here.
        ConsoleVerdict::Run(_commands) => queue.push(typed),
    }
}

/// Write the console's lines into the transcript whenever one was appended,
/// trimmed or cleared, and pin the transcript to the newest line.
///
/// The text nodes already there are rewritten in place, in order; the console
/// only grows by appending and shrinks from the front or all at once, so this
/// spawns only the lines that are new and despawns only the surplus.
fn bind_console_lines(
    mut commands: Commands,
    session: Res<RlvSession>,
    ui: Option<Res<ConsoleUi>>,
    mut view: ResMut<ConsoleView>,
    children: Query<&Children>,
    mut nodes: Query<(&mut Text, &mut ClassList)>,
    mut scrolls: Query<&mut ScrollPosition>,
) {
    let Some(ui) = ui else {
        return;
    };
    if view.built && view.built_revision == session.console_revision() {
        return;
    }
    view.built = true;
    view.built_revision = session.console_revision();

    let existing: Vec<Entity> = children
        .get(ui.lines)
        .map(|children| children.iter().collect())
        .unwrap_or_default();
    let console = session.console();
    for (index, line) in console.iter().enumerate() {
        let value = console_line_text(line.kind, &line.text);
        let Some(&node) = existing.get(index) else {
            let _line = spawn_console_line(&mut commands, ui.lines, line.kind, value, FONT_SIZE);
            continue;
        };
        let Ok((mut text, mut classes)) = nodes.get_mut(node) else {
            continue;
        };
        if text.0 != value {
            text.0 = value;
        }
        for (class, of) in CONSOLE_KIND_CLASSES {
            set_state_class(&mut classes, class, line.kind == of);
        }
    }
    for &surplus in existing.iter().skip(console.len()) {
        commands.entity(surplus).despawn();
    }
    // A console reads from the bottom: a new line should be the one on
    // screen, not one the user has to scroll to.
    if let Ok(mut scroll) = scrolls.get_mut(ui.transcript) {
        scroll.0.y = SCROLL_TO_BOTTOM;
    }
}

/// Scroll the transcript with the wheel while the pointer is over it.
///
/// `bevy_ui` clips a scroll node but does not move it — the app owns the
/// wheel, as for the Conversations transcript. The offset floors at zero;
/// `bevy_ui` clamps the far end to the scrollable range at layout.
fn scroll_console_transcript(
    wheel: Res<AccumulatedMouseScroll>,
    hover: Res<HoverMap>,
    ui: Option<Res<ConsoleUi>>,
    parents: Query<&ChildOf>,
    mut scrolls: Query<&mut ScrollPosition>,
) {
    if wheel.delta.y.abs() < f32::EPSILON {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    let over = hover.values().flat_map(|hits| hits.keys()).any(|hovered| {
        let mut node = *hovered;
        loop {
            if node == ui.transcript {
                return true;
            }
            match parents.get(node) {
                Ok(parent) => node = parent.parent(),
                Err(_root) => return false,
            }
        }
    });
    if !over {
        return;
    }
    let delta = match wheel.unit {
        MouseScrollUnit::Line => wheel.delta.y * LINE_SCROLL_PIXELS,
        MouseScrollUnit::Pixel => wheel.delta.y,
    };
    if let Ok(mut scroll) = scrolls.get_mut(ui.transcript) {
        scroll.0.y = (scroll.0.y - delta).max(0.0);
    }
}

/// The class each kind of transcript line carries. A typed command
/// ([`RlvConsoleKind::Input`]) is not listed: it carries none and reads as
/// plain text.
const CONSOLE_KIND_CLASSES: [(&str, RlvConsoleKind); 3] = [
    (CONSOLE_REPLY_CLASS, RlvConsoleKind::Reply),
    (CONSOLE_INFO_CLASS, RlvConsoleKind::Info),
    (CONSOLE_ERROR_CLASS, RlvConsoleKind::Error),
];

/// How a transcript line is written: its stream's prefix, then its text.
fn console_line_text(kind: RlvConsoleKind, text: &str) -> String {
    format!("{}{text}", kind.prefix())
}

/// Spawn one transcript line under `lines`: `text`, drawn as a `kind` line,
/// wrapped at the transcript's width. Returns the text node.
///
/// A line breaks between words where it can and inside one where it must: a
/// comma-separated command line has no spaces to break at, and is often longer
/// than the window.
fn spawn_console_line(
    commands: &mut Commands,
    lines: Entity,
    kind: RlvConsoleKind,
    text: impl Into<String>,
    font_size: f32,
) -> Entity {
    // What the line *is* — a reply, an accepted command, a refused one — said
    // as a class. A typed command carries none and reads as plain text.
    let classes = core::iter::once(TEXT_CLASS).chain(
        CONSOLE_KIND_CLASSES
            .iter()
            .filter(|&&(_class, of)| of == kind)
            .map(|&(class, _of)| class),
    );
    commands
        .spawn((
            Text::new(text),
            TextLayout {
                linebreak: LineBreak::WordOrCharacter,
                ..default()
            },
            UiFont::Mono.at(font_size),
            ClassList::new_with_classes(classes),
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            Name::new("rlv-console-line"),
            ChildOf(lines),
        ))
        .id()
}

/// Lift everything the console put in force when the window closes.
///
/// The reference does this in `onClose` and it is not a nicety: the console
/// issues as the agent, and an agent-issued restriction has no object that can
/// go away to lift it. Without this, closing the window after `@detach=n` would
/// leave the viewer restrained with nothing to take the restriction off.
fn clear_console_restrictions_on_close(
    mut view: ResMut<ConsoleView>,
    identity: Option<Res<SlIdentity>>,
    floaters: Query<(Entity, &Floater)>,
    panels: Query<&UiPanelShown>,
    mut session: ResMut<RlvSession>,
) {
    let open = floater_panel(&floaters, CONSOLE_FLOATER_ID)
        .and_then(|panel| panels.get(panel).ok())
        .is_some_and(|shown| shown.0);
    if open == view.was_open {
        return;
    }
    view.was_open = open;
    if open {
        return;
    }
    let issuer = identity
        .as_deref()
        .and_then(|identity| identity.agent_id)
        .map_or_else(Uuid::nil, |agent| agent.uuid());
    if session.state().restrictions_of(issuer).is_empty() {
        return;
    }
    session.state_mut().clear_object(issuer);
    session.bump();
}

#[cfg(test)]
mod tests {
    use super::{
        ConsoleUi, ConsoleVerdict, SCROLL_TO_BOTTOM, bind_console_lines, classify, console_lines,
        is_unset_or_duplicate, outcome_stream, outcome_suffix, report_line,
    };
    use crate::force::RlvNoWorld;
    use crate::intake::{OwnerSayRun, apply_owner_say};
    use bevy::prelude::*;
    use bevy_flair::style::components::ClassList;
    use pretty_assertions::assert_eq;
    use sl_rlv::{RlvDebugSetting, RlvDebugValue, RlvExtSource as _, RlvOutcome, RlvState};
    use sl_viewer_ui_core::skin::{CONSOLE_ERROR_CLASS, CONSOLE_INFO_CLASS};
    use sl_viewer_world_api::rlv::{RLV_CONSOLE_CAPACITY, RlvSession};
    use sl_viewer_world_api::rlv::{RlvConsoleKind, RlvEnvironmentSlot, RlvExtFacts, ViewerRlvExt};
    use uuid::Uuid;

    /// A `Box<dyn Error>` alias, so a test can use `?`.
    type TestError = Box<dyn core::error::Error>;

    /// The extension source a test line is run against: the viewer's own, with
    /// no settings store and whichever facts the test supplies.
    fn ext(facts: RlvExtFacts) -> ViewerRlvExt<'static> {
        ViewerRlvExt {
            settings: None,
            facts,
        }
    }

    /// Run one typed line as the intake runs it — as `issuer`, the agent — in a
    /// world with nothing in it, and append what the console shows to `lines`.
    fn run_line(
        state: &mut RlvState,
        issuer: Uuid,
        line: &str,
        hide_unset_duplicate: bool,
        ext: &mut ViewerRlvExt<'_>,
        lines: &mut Vec<(RlvConsoleKind, String)>,
    ) -> OwnerSayRun {
        let run = apply_owner_say(
            state,
            issuer,
            issuer,
            line,
            hide_unset_duplicate,
            ext,
            &mut RlvEnvironmentSlot::default(),
            &mut RlvNoWorld::default(),
        );
        lines.extend(console_lines(&run));
        run
    }

    /// Run one line with no extension facts, which is what every test that is
    /// not about the extension family wants.
    fn run(
        state: &mut RlvState,
        issuer: Uuid,
        line: &str,
        hide_unset_duplicate: bool,
        lines: &mut Vec<(RlvConsoleKind, String)>,
    ) -> OwnerSayRun {
        run_line(
            state,
            issuer,
            line,
            hide_unset_duplicate,
            &mut ext(RlvExtFacts::default()),
            lines,
        )
    }

    /// The console's transcript and its binder, with no `bevy_ui` layout: the
    /// scroll box and the line column are bare nodes.
    fn transcript_app() -> App {
        let mut app = App::new();
        app.init_resource::<RlvSession>()
            .init_resource::<super::ConsoleView>()
            .add_systems(Update, bind_console_lines);
        let transcript = app
            .world_mut()
            .spawn((Node::default(), ScrollPosition::default()))
            .id();
        let lines = app
            .world_mut()
            .spawn((Node::default(), ChildOf(transcript)))
            .id();
        let input = app.world_mut().spawn_empty().id();
        app.insert_resource(ConsoleUi {
            transcript,
            lines,
            input,
        });
        app
    }

    /// The transcript's line nodes, in order.
    fn line_nodes(app: &App) -> Vec<Entity> {
        let lines = app.world().resource::<ConsoleUi>().lines;
        app.world()
            .get::<Children>(lines)
            .map(|children| children.iter().collect())
            .unwrap_or_default()
    }

    /// Every transcript line's text, in order.
    fn shown_lines(app: &App) -> Vec<String> {
        line_nodes(app)
            .into_iter()
            .map(|node| {
                app.world()
                    .get::<Text>(node)
                    .map(|text| text.0.clone())
                    .unwrap_or_default()
            })
            .collect()
    }

    /// **A line shows as soon as it is logged**, not when the next one is.
    /// (Found by the RLVa console's end-to-end test, against the virtualized
    /// list this replaced: the transcript showed every command one submit
    /// late.)
    #[test]
    fn a_logged_line_shows_without_waiting_for_the_next() {
        let mut app = transcript_app();
        for _frame in 0..3 {
            app.update();
        }
        app.world_mut()
            .resource_mut::<RlvSession>()
            .log(RlvConsoleKind::Info, "first");
        app.update();
        assert_eq!(shown_lines(&app), vec!["INFO: first".to_owned()]);
        {
            let mut session = app.world_mut().resource_mut::<RlvSession>();
            session.log(RlvConsoleKind::Input, "@fly=n");
            session.log(RlvConsoleKind::Info, "@fly=n");
        }
        app.update();
        assert_eq!(
            shown_lines(&app),
            vec![
                "INFO: first".to_owned(),
                "> @fly=n".to_owned(),
                "INFO: @fly=n".to_owned(),
            ]
        );
    }

    /// **A long line is one node that wraps**, never cut: it keeps every
    /// character, breaks inside a word where it has to (a command line has no
    /// spaces), and nothing clips it or stands in for its tail.
    #[test]
    fn a_long_line_is_kept_whole_and_wraps() -> Result<(), TestError> {
        let mut app = transcript_app();
        let long = format!("@{}", vec!["detach=n"; 40].join(","));
        app.world_mut()
            .resource_mut::<RlvSession>()
            .log(RlvConsoleKind::Input, long.clone());
        app.update();
        assert_eq!(shown_lines(&app), vec![format!("> {long}")]);
        let node = *line_nodes(&app).first().ok_or("no line node")?;
        let layout = app
            .world()
            .get::<TextLayout>(node)
            .ok_or("the line has no text layout")?;
        assert_eq!(layout.linebreak, LineBreak::WordOrCharacter);
        let width = app.world().get::<Node>(node).ok_or("no node")?.width;
        assert_eq!(
            width,
            Val::Percent(100.0),
            "it wraps at the transcript's width"
        );
        Ok(())
    }

    /// The nodes follow the console as it is appended to, trimmed from the
    /// front at its capacity, and cleared, with each line's class following
    /// its kind; and every change pins the transcript to its newest line.
    #[test]
    fn the_lines_follow_the_console_and_pin_to_the_bottom() -> Result<(), TestError> {
        let mut app = transcript_app();
        {
            let mut session = app.world_mut().resource_mut::<RlvSession>();
            session.log(RlvConsoleKind::Info, "kept");
            session.log(RlvConsoleKind::Error, "refused");
        }
        app.update();
        let nodes = line_nodes(&app);
        let classes = |app: &App, index: usize| -> Result<(bool, bool), TestError> {
            let node = *line_nodes(app).get(index).ok_or("no such line")?;
            let list = app.world().get::<ClassList>(node).ok_or("no class list")?;
            Ok((
                list.contains(CONSOLE_INFO_CLASS),
                list.contains(CONSOLE_ERROR_CLASS),
            ))
        };
        assert_eq!(classes(&app, 0)?, (true, false));
        assert_eq!(classes(&app, 1)?, (false, true));
        let transcript = app.world().resource::<ConsoleUi>().transcript;
        let scrolled = app
            .world()
            .get::<ScrollPosition>(transcript)
            .ok_or("no scroll position")?
            .0
            .y;
        assert!(
            (scrolled - SCROLL_TO_BOTTOM).abs() < f32::EPSILON,
            "pinned to the newest line, not at {scrolled}"
        );

        // Filled past its capacity, the console drops its oldest lines; the
        // nodes already there are rewritten, not respawned.
        {
            let mut session = app.world_mut().resource_mut::<RlvSession>();
            for index in 0..RLV_CONSOLE_CAPACITY {
                session.log(RlvConsoleKind::Error, format!("line {index}"));
            }
        }
        app.update();
        let shown = shown_lines(&app);
        assert_eq!(shown.len(), RLV_CONSOLE_CAPACITY);
        assert_eq!(shown.first().map(String::as_str), Some("ERR: line 0"));
        assert_eq!(line_nodes(&app).get(..2), Some(nodes.as_slice()));
        assert_eq!(
            classes(&app, 0)?,
            (false, true),
            "the kind moved with the text"
        );

        app.world_mut().resource_mut::<RlvSession>().clear_console();
        app.update();
        assert!(shown_lines(&app).is_empty());
        Ok(())
    }

    /// The four things a submitted line can be.
    #[test]
    fn a_line_is_classified_before_it_is_run() {
        assert_eq!(classify("   ", true), ConsoleVerdict::Empty);
        assert_eq!(classify("@detach=n", false), ConsoleVerdict::Disabled);
        assert_eq!(classify("hello", true), ConsoleVerdict::NotACommand);
        assert_eq!(classify("@", true), ConsoleVerdict::NotACommand);
        assert_eq!(
            classify("@detach=n,fly=n", true),
            ConsoleVerdict::Run(vec!["detach=n".to_owned(), "fly=n".to_owned()])
        );
    }

    /// A line is lower-cased and its parts trimmed, the way an object's own
    /// line is, so `@Detach=N` behaves exactly as `@detach=n` does.
    #[test]
    fn a_line_is_normalised_the_way_the_wire_form_is() {
        assert_eq!(
            classify("@Detach=N , Fly=N ", true),
            ConsoleVerdict::Run(vec!["detach=n".to_owned(), "fly=n".to_owned()])
        );
    }

    /// The shortest real command is accepted — the reference's length check
    /// would have been off by one for it.
    #[test]
    fn the_shortest_real_command_is_accepted() {
        assert_eq!(
            classify("@fly=n", true),
            ConsoleVerdict::Run(vec!["fly=n".to_owned()])
        );
    }

    /// Each outcome reports on the stream the reference puts it on.
    #[test]
    fn an_outcome_reports_on_its_own_stream() {
        assert_eq!(outcome_stream(RlvOutcome::Success), RlvConsoleKind::Info);
        assert_eq!(
            outcome_stream(RlvOutcome::SuccessDuplicate),
            RlvConsoleKind::Info
        );
        assert_eq!(
            outcome_stream(RlvOutcome::FailedParam),
            RlvConsoleKind::Error
        );
        assert_eq!(
            outcome_stream(RlvOutcome::FailedOption),
            RlvConsoleKind::Error
        );
    }

    /// A plain success needs no explaining; everything else says what happened.
    #[test]
    fn only_a_plain_success_reports_without_a_reason() {
        assert_eq!(report_line("detach=n", RlvOutcome::Success), "@detach=n");
        assert_eq!(
            report_line("detach=n", RlvOutcome::SuccessDuplicate),
            "@detach=n (already set)"
        );
        assert!(outcome_suffix(RlvOutcome::Success).is_none());
        assert!(outcome_suffix(RlvOutcome::FailedParam).is_some());
    }

    /// A keyword the *user* turned off does not read as one the viewer never
    /// had: the console is where they find out it was their own doing.
    #[test]
    fn a_disabled_keyword_says_whose_doing_it_was() {
        assert_eq!(
            report_line("setenv=n", RlvOutcome::FailedDisabled),
            "@setenv=n (turned off in your settings)"
        );
        assert_eq!(
            outcome_stream(RlvOutcome::FailedDisabled),
            RlvConsoleKind::Error
        );
    }

    /// Running a real line applies it and reports one line per command.
    #[test]
    fn a_run_line_applies_and_reports_each_command() -> Result<(), TestError> {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let run = run(&mut state, agent, "@detach=n,fly=n", false, &mut lines);

        assert!(run.changed);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().all(|(kind, _)| *kind == RlvConsoleKind::Info));
        // Both are held by the agent. `@fly` is reference-counted, so it also
        // reads as in force globally; `@detach` deliberately is not — "may this
        // come off" is the lock model's question, not a global yes/no — so the
        // held set is what proves it landed.
        assert!(state.has_behaviour(sl_rlv::RlvBehaviour::Fly));
        let held: Vec<String> = state
            .restrictions_of(agent)
            .iter()
            .map(sl_rlv::RlvHeldCommand::as_string)
            .collect();
        assert_eq!(held, vec!["detach".to_owned(), "fly".to_owned()]);
        Ok(())
    }

    /// A keyword the dictionary does not know is refused, and says so.
    #[test]
    fn an_unknown_command_is_refused() -> Result<(), TestError> {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let run = run(&mut state, agent, "@notacommand=n", false, &mut lines);

        assert!(!run.changed);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(
            lines.first().ok_or("no report line")?.0,
            RlvConsoleKind::Error
        );
        Ok(())
    }

    /// The hide-unset-duplicate setting drops exactly the two outcomes it
    /// names, and nothing else.
    #[test]
    fn hiding_unset_duplicates_drops_only_those() {
        assert!(is_unset_or_duplicate(RlvOutcome::SuccessDuplicate));
        assert!(is_unset_or_duplicate(RlvOutcome::SuccessUnset));
        assert!(!is_unset_or_duplicate(RlvOutcome::Success));
        assert!(!is_unset_or_duplicate(RlvOutcome::FailedParam));

        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let _first = run(&mut state, agent, "@detach=n", true, &mut lines);
        let before = lines.len();
        let _duplicate = run(&mut state, agent, "@detach=n", true, &mut lines);
        assert_eq!(
            lines.len(),
            before,
            "the duplicate should have been hidden: {lines:?}"
        );
    }

    /// A query is answered as an object's is, and the answer is shown with the
    /// channel it goes out on; one that needs an inventory the world does not
    /// have says so rather than answering wrongly.
    #[test]
    fn a_query_is_answered_or_says_why_not() -> Result<(), TestError> {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let version = run(&mut state, agent, "@version=2222", false, &mut lines);
        assert_eq!(version.replies.len(), 1, "the answer is chatted, too");
        let reply = lines
            .iter()
            .find(|(kind, _)| *kind == RlvConsoleKind::Reply)
            .ok_or("no reply line")?;
        assert!(
            reply.1.starts_with("2222: RestrainedLife viewer"),
            "{reply:?}"
        );

        let mut lines = Vec::new();
        let outfit = run(&mut state, agent, "@getoutfit=2222", false, &mut lines);
        assert!(outfit.replies.is_empty());
        assert!(
            lines
                .iter()
                .any(|(kind, text)| *kind == RlvConsoleKind::Error
                    && text.contains("no inventory to answer from")),
            "{lines:?}"
        );
        Ok(())
    }

    /// An extension read is answered, on the reply stream, with the channel it
    /// is shouted on.
    #[test]
    fn an_extension_read_is_answered() -> Result<(), TestError> {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let mut source = ext(RlvExtFacts {
            aspect_ratio: Some(1.5),
            avatar_is_male: Some(true),
        });
        let run = run_line(
            &mut state,
            agent,
            "@getdebug_avatarsex=2222",
            false,
            &mut source,
            &mut lines,
        );

        assert!(
            !run.changed,
            "a read changes no restriction, so it must not wake the floaters \
             watching the revision"
        );
        let reply = lines
            .iter()
            .find(|(kind, _)| *kind == RlvConsoleKind::Reply)
            .ok_or("no reply line")?;
        assert_eq!(reply.1, "2222: 1");
        // The report line itself is a plain success, not "unknown command".
        assert_eq!(
            lines.first().ok_or("no report line")?.0,
            RlvConsoleKind::Info,
            "{lines:?}"
        );
        Ok(())
    }

    /// With no settings store behind it — which is every test here, and any
    /// harness app that never built one — the writable row reads as "not
    /// reduced" and the write is refused rather than silently swallowed.
    ///
    /// The store-backed half of this row (the write lands, and the value a
    /// script wrote is kept out of the user's settings file) is pinned where
    /// the source lives, in `sl_viewer_world_api::rlv`.
    #[test]
    fn a_write_with_no_settings_store_is_refused() -> Result<(), TestError> {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let mut source = ext(RlvExtFacts::default());
        assert_eq!(
            source.debug_value(RlvDebugSetting::RenderResolutionDivisor),
            Some(RlvDebugValue::U32(1))
        );
        assert_eq!(
            source.debug_value(RlvDebugSetting::WindLightUseAtmosShaders),
            Some(RlvDebugValue::Bool(true)),
            "this viewer always renders the atmospheric sky"
        );
        let _run = run_line(
            &mut state,
            agent,
            "@setdebug_renderresolutiondivisor:4=force",
            false,
            &mut source,
            &mut lines,
        );
        assert_eq!(
            lines.first().ok_or("no report line")?.0,
            RlvConsoleKind::Error,
            "{lines:?}"
        );
        Ok(())
    }

    /// `@setrot` comes back as a heading for the caller to hand to the movement
    /// driver, rather than being applied here.
    #[test]
    fn setrot_hands_back_a_heading() {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();
        let mut lines = Vec::new();
        let run = run(&mut state, agent, "@setrot:0=force", false, &mut lines);
        assert_eq!(run.rotate_to, Some(sl_rlv::SETROT_OFFSET));
        assert!(!run.changed, "turning the avatar is not a restriction");
        assert_eq!(
            lines.first().map(|(kind, _)| *kind),
            Some(RlvConsoleKind::Info),
            "{lines:?}"
        );
    }

    /// A *read* on a channel no reply may go on says so; `@setrot` written as a
    /// query still turns the avatar and stays quiet, because it is not a read
    /// and never had an answer to lose.
    #[test]
    fn only_a_read_complains_about_the_channel() {
        let agent = Uuid::from_u128(1);
        let mut state = RlvState::new();

        let mut read = Vec::new();
        let _run = run(&mut state, agent, "@getdebug_avatarsex=0", false, &mut read);
        assert!(
            read.iter()
                .any(|(kind, text)| *kind == RlvConsoleKind::Error && text.contains("channel")),
            "{read:?}"
        );

        let mut turn = Vec::new();
        let run = run(&mut state, agent, "@setrot:0=2222", false, &mut turn);
        assert_eq!(run.rotate_to, Some(sl_rlv::SETROT_OFFSET));
        assert!(
            turn.iter().all(|(kind, _)| *kind == RlvConsoleKind::Info),
            "{turn:?}"
        );
    }
}
