//! The **LSL script editor** floater (`viewer-lsl-editor-save-compile`): open a
//! script from agent inventory or a prim's contents, read it, edit its source
//! when permitted, and **save it back — which is the compile**.
//!
//! A script asset is plain UTF-8 source; unlike a notecard there is no embedded
//! container to decode. What makes a script editor more than "a text box" is the
//! grid round-trip: Second Life has *no* compile-without-save, so a Save uploads
//! the source over the `UpdateScriptAgent` / `UpdateScriptTask` capability and the
//! **simulator compiles it**, returning the result (a `compiled` flag plus any
//! [`ScriptCompileError`]s) as [`SlSessionEvent::ScriptUploaded`]. This module
//! surfaces that outcome as a status line and a diagnostics list.
//!
//! # The editor
//!
//! The source is edited in the **code editor** (`ui_code_editor`): monospace and
//! unwrapped, with a line-number gutter, the caret's line washed, undo and redo
//! (`Ctrl+Z` / `Ctrl+Y`), Search / Replace (`Ctrl+F`, `F3` to repeat) and Go to
//! Line (`Ctrl+G`) — the last two also as buttons beside Save, where the
//! reference has them in its Edit menu. The compile diagnostics are listed
//! under it, and **a click on one puts the caret on the line and column it
//! names**, the reference's error-list jump.
//!
//! Saving goes back to **agent** inventory over `UpdateScriptAgent` or, for a
//! script opened from a prim's contents, to that object's **task** inventory over
//! `UpdateScriptTask` — one [`Command::UploadScript`] whose [`ScriptSource`] picks
//! the capability.
//!
//! # Highlighting and the outline
//!
//! The editor is coloured, brace-matched, folded and auto-indented by the code
//! editor (`ui_code_syntax`) from the **LSL highlighter**
//! (`sl_lsl::highlight::structure`), which this module hands it as a
//! [`CodeHighlighter`]. Words are coloured by the **grid's own table** —
//! [`GridLslSyntax`], kept from the `LSLSyntax` document the session fetches —
//! so a function the grid adds colours with no change here, and OpenSim's
//! `os*` functions colour on OpenSim. When the table arrives (or changes, on a
//! grid that serves another), every open script is coloured again. On Second
//! Life the table also carries the five functions the grid compiles and leaves
//! out of the document it serves (`sl_lsl::SECOND_LIFE_UNSERVED`), so a call to
//! `llPointAt` is not flagged as undefined; a region whose features carry
//! `OpenSimExtras` is OpenSim's, whose document is its own.
//!
//! Above the editor, an **outline** lists the script's globals, functions,
//! states and their event handlers; picking one puts the caret on its name.
//!
//! The same table drives the editor's **help** (`ui_code_assist`, from
//! `sl_lsl::help`): completions of the library and the script's own names as
//! a word is typed, the signature of the call the caret is in with its sleep
//! cost, and a description of the word under the pointer.
//!
//! Deferred to its own task: the Firestorm preprocessor
//! (`viewer-lsl-editor-save-compile` keeps it out of v1).
//!
//! # Read-only when you cannot modify
//!
//! Editability is gated on the item's owner mask carrying `MODIFY` (the
//! reference's `LLPreviewLSL::canModify`). For a script inside a prim it is the
//! two-level rule — the object's modify **and** the item's own modify bit. A
//! no-modify script opens in a **read-only** code editor with a note and no
//! Save button: it can be read, searched and copied, and never presented as
//! editable when a save would be refused.
//!
//! # Not silently starting or stopping a running script
//!
//! A task script carries a run state. Saving it *is* a recompile, which resets
//! the script; the upload must carry `is_script_running` so the save does not
//! silently start or stop it. This editor queries the current run state
//! (`RequestScriptRunning`) on open and shows a **Running** checkbox reflecting
//! it, whose value the Save carries through — the reference's Running toggle.
//!
//! Toggling Running starts or stops the script **at once**
//! (`SetScriptRunning`), and the **Reset** button beside it starts it over
//! (`ScriptReset`), both as the reference's live script editor does
//! (`LLLiveLSLEditor::onRunningCheckboxClicked`, `onReset`). With the object
//! out of the scene neither is sent: the tick goes back and the resident is
//! shown `CouldNotStartStopScript`.
//!
//! # Not silently taking a script out of its experience
//!
//! A task script may be compiled under an **experience**, and the save names
//! it: an `UpdateScriptTask` that names none compiles the script under none.
//! So the editor asks which one on open ([`Command::RequestScriptExperience`],
//! the `GetMetadata` capability), shows it under the body, and the Save
//! carries it back. A grid without the capability has no experiences, and
//! answers nothing.
//!
//! # One window per script
//!
//! A script editor is a **keyed floater** ([`FloaterKey`]): opening a second
//! script opens a second window rather than re-pointing the first — the
//! reference happily has several open at once (`LLPreviewLSL` per item id) —
//! and each window's **unsaved source**, run state and compile diagnostics are
//! its own. A task script is keyed by its object *and* item, because two rezzed
//! copies of one object carry the same item ids. Re-opening a script already up
//! only raises its window: a re-fetch would replace what the resident has typed
//! with the grid's copy.
//!
//! Reference (Firestorm, read-only): `llpreviewscript`, `llscripteditor`,
//! `llfloaterscriptdebug`.

use std::sync::Arc;

use bevy::prelude::*;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::ValueChange;
use sl_highlight::{OutlineItem, OutlineKind};
use sl_lsl::LslSyntax;
use sl_lsl::help::LslAssist;

use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use bevy::text::EditableText;
use sl_client_bevy::{
    AssetKey, AssetType, Command, ExperienceKey, InventoryKey, ObjectKey, ScriptCompileError,
    ScriptTarget, SlCommand, SlEvent, SlSessionEvent, Uuid,
};

use crate::asset_editor::{
    CONTROL_BACKGROUND, CONTROL_BORDER, DIM_COLOR, ERROR_COLOR, EditedText, FONT_SIZE, LABEL_COLOR,
    SaveEditorWindow, UnsavedWork, set_status, spawn_note, spawn_save_button, spawn_status,
    tear_down,
};
use crate::floater::{
    Floater, FloaterCaps, FloaterHandle, FloaterKey, FloaterSpec, FloaterSystems, KeyedFloaterOpen,
    KeyedFloaters, host_floater,
};
use crate::i18n::{TransArgs, Translator};
use crate::intents::{OpenScript, ScriptSource};
use crate::notifications::ShowNotification;
use crate::ui::{column, row};
use crate::ui_element::ElementCx;
use crate::ui_font::UiFont;
use crate::world_api::ObjectState;
use bevy::ecs::system::SystemParam;
use sl_viewer_ui_core::scrollbar::{ScrollTarget, spawn_scrollbar};
use sl_viewer_ui_core::skin::{ERROR_TEXT_CLASS, text_meaning, text_role};
use sl_viewer_ui_core::ui_spawn::{self, ButtonSpec, UiLabel};
use sl_viewer_ui_widgets::text_search::{line_of, line_start};
use sl_viewer_ui_widgets::ui_code_assist::CodeAssistant;
use sl_viewer_ui_widgets::ui_code_editor::{
    CodeEditorGoTo, CodeEditorSpec, OpenFindReplace, OpenGoToLine, spawn_code_editor,
};
use sl_viewer_ui_widgets::ui_code_syntax::{CodeHighlighter, CodeSyntax};
use sl_viewer_ui_widgets::ui_combo::{
    ComboChanged, ComboSelection, ComboSpec, SetComboOptions, spawn_named_combo,
};

/// The body field's height, in visible text lines — what the window opens at,
/// being content-driven. It is a *starting* size, not a cap: the body fills, so
/// a resized window gives it every line that fits (`ui_text_input`'s `fill`).
const BODY_VISIBLE_LINES: f32 = 22.0;

/// The tallest the compile-diagnostics list grows before it scrolls, in logical
/// pixels — about five rows, enough to read the first errors without the list
/// taking the window away from the script it is complaining about.
const DIAGNOSTICS_HEIGHT: f32 = 96.0;

// ---------------------------------------------------------------------------
// Messages.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Plugin, resources.
// ---------------------------------------------------------------------------

/// The plugin owning the script editor floater.
#[derive(Debug)]
pub struct EditScriptPlugin;

impl Plugin for EditScriptPlugin {
    /// Register the open message and the open / ingest / report systems.
    ///
    /// Nothing spawns at `Startup`: a script window exists only while that
    /// script is open, so `open_script` spawns the instance and builds its
    /// content. The per-window systems are gated on there being a window.
    fn build(&self, app: &mut App) {
        app.init_resource::<GridLslSyntax>()
            .init_resource::<LslSyntaxSources>()
            .add_systems(
                Update,
                (
                    track_grid_lsl_syntax,
                    highlight_script_bodies,
                    (sync_script_outlines, jump_to_outline_item).chain(),
                )
                    .chain(),
            );
        app.add_message::<OpenScript>().add_systems(
            Update,
            (
                // After the manager's command pass — see `FloaterSystems`:
                // the click that opens a script (an object-contents row)
                // also raises the window it landed in, and the later raise
                // wins.
                open_script.after(FloaterSystems::Commands),
                (
                    ingest_script_asset,
                    report_script_running,
                    report_script_experience,
                    save_script,
                    report_script_save,
                    hold_running_while_saving,
                )
                    .chain()
                    .run_if(any_with_component::<ScriptEditorState>),
            )
                .chain(),
        );
    }
}

/// The grid's LSL library — its functions, constants, events and keywords — as
/// the `LSLSyntax` capability last served it, for the script editor to colour
/// by. Empty until the session has fetched it (or read it from its cache); the
/// grammar's own keywords colour without it.
#[derive(Resource, Debug, Clone, Default)]
pub struct GridLslSyntax(pub Arc<LslSyntax>);

/// What [`GridLslSyntax`] is made of: the table the session last decoded, and
/// whether the region is OpenSim's — read from its simulator features, which
/// only OpenSim fills `OpenSimExtras` in, so it reads Second Life until the
/// first region's features arrive.
#[derive(Resource, Debug)]
struct LslSyntaxSources {
    /// The table the grid served.
    served: LslSyntax,
    /// Whether the current region is an OpenSim one.
    opensim: bool,
    /// The functions Second Life compiles and leaves out of the document it
    /// serves.
    unserved: LslSyntax,
}

impl Default for LslSyntaxSources {
    /// Nothing served yet, on Second Life, with the shipped supplement decoded.
    fn default() -> Self {
        let unserved = sl_client_bevy::second_life_unserved_syntax().unwrap_or_else(|error| {
            error!("the shipped LSLSyntax supplement does not decode: {error}");
            LslSyntax::default()
        });
        Self {
            served: LslSyntax::default(),
            opensim: false,
            unserved,
        }
    }
}

impl LslSyntaxSources {
    /// The table the editor works from: the served one, plus on Second Life
    /// the functions the grid compiles and leaves out of it. A table not yet
    /// served stays empty, since the semantic pass checks symbols only against
    /// a table that has some — five functions alone would make every other
    /// call undefined.
    fn table(&self) -> LslSyntax {
        let mut table = self.served.clone();
        if !self.opensim && !table.is_empty() {
            table.supplement(&self.unserved);
        }
        table
    }
}

/// Keep [`GridLslSyntax`] at the table the session last decoded, for the
/// grid the region is on.
fn track_grid_lsl_syntax(
    mut events: MessageReader<SlEvent>,
    mut sources: ResMut<LslSyntaxSources>,
    mut grid: ResMut<GridLslSyntax>,
) {
    for event in events.read() {
        match &event.0 {
            SlSessionEvent::LslSyntax(syntax) => sources.served = (**syntax).clone(),
            SlSessionEvent::SimulatorFeatures(features) => {
                sources.opensim = features.open_sim_extras.is_some();
            }
            _ => continue,
        }
        let table = sources.table();
        if *grid.0 != table {
            grid.0 = Arc::new(table);
        }
    }
}

/// A script window's code editor field.
#[derive(Component, Debug, Clone, Copy)]
struct ScriptBody;

/// Hand every script body the LSL highlighter and help over the grid's table —
/// a new body as it appears, and every body again when the table changes.
fn highlight_script_bodies(
    grid: Res<GridLslSyntax>,
    bodies: Query<(Entity, Has<CodeHighlighter>), With<ScriptBody>>,
    mut commands: Commands,
) {
    for (body, highlighted) in &bodies {
        if highlighted && !grid.is_changed() {
            continue;
        }
        let syntax = Arc::clone(&grid.0);
        commands.entity(body).insert((
            CodeAssistant::new(LslAssist::new(Arc::clone(&syntax))),
            CodeHighlighter::new(move |source: &str| sl_lsl::highlight::structure(source, &syntax)),
        ));
    }
}

/// A script window's outline: the combo, the field it jumps in, and where each
/// of its entries lands.
#[derive(Component, Debug, Clone)]
struct ScriptOutline {
    /// The editor's field.
    field: Entity,
    /// The labels the combo was last given, the prompt first.
    labels: Vec<String>,
    /// The byte offset each entry after the prompt jumps to.
    targets: Vec<usize>,
}

/// The outline's entries, flattened: a label and where it jumps to.
fn outline_entries(items: &[OutlineItem], entries: &mut Vec<(String, usize)>) {
    for item in items {
        let label = match item.kind {
            OutlineKind::State if item.name == "default" => item.name.clone(),
            OutlineKind::State => format!("state {}", item.name),
            // Under its state, as the source nests it.
            OutlineKind::Event => format!("    {}()", item.name),
            OutlineKind::Function => format!("{}()", item.name),
            OutlineKind::Variable => item.name.clone(),
        };
        entries.push((label, item.name_range.start));
        outline_entries(&item.children, entries);
    }
}

/// Keep every outline combo's entries at its script's outline.
fn sync_script_outlines(
    mut outlines: Query<(Entity, &mut ScriptOutline)>,
    syntaxes: Query<&CodeSyntax>,
    translator: Translator,
    mut options: MessageWriter<SetComboOptions>,
) {
    for (combo, mut outline) in &mut outlines {
        let Ok(syntax) = syntaxes.get(outline.field) else {
            continue;
        };
        let mut entries = Vec::new();
        outline_entries(&syntax.structure().outline, &mut entries);
        let mut labels = vec![translator.get("script-outline")];
        labels.extend(entries.iter().map(|(label, _target)| label.clone()));
        if outline.labels == labels {
            continue;
        }
        outline.targets = entries.into_iter().map(|(_label, target)| target).collect();
        outline.labels.clone_from(&labels);
        options.write(SetComboOptions::new(combo, labels));
    }
}

/// Put the caret on the outline entry the resident picked, and set the combo
/// back to its prompt so the same entry can be picked again.
fn jump_to_outline_item(
    mut changes: MessageReader<ComboChanged>,
    mut outlines: Query<(&ScriptOutline, &mut ComboSelection)>,
    texts: Query<&EditableText>,
    mut jumps: MessageWriter<CodeEditorGoTo>,
) {
    for change in changes.read() {
        let Ok((outline, mut selection)) = outlines.get_mut(change.combo) else {
            continue;
        };
        selection.active = 0;
        let Some(target) = change
            .active
            .checked_sub(1)
            .and_then(|entry| outline.targets.get(entry))
        else {
            continue;
        };
        let Ok(editable) = texts.get(outline.field) else {
            continue;
        };
        let text = editable.editor.raw_text();
        let line = line_of(text, *target);
        let column = line_start(text, line)
            .and_then(|start| text.get(start..*target))
            .map_or(1, |before| before.chars().count().saturating_add(1));
        jumps.write(CodeEditorGoTo {
            field: outline.field,
            line,
            column,
        });
    }
}

/// One open script window's entities and live state — a **component on the
/// window**, since script editors open per script ([`FloaterKey`]). The
/// reference opens several at once, and each one's unsaved source is its own.
#[derive(Component, Debug)]
struct ScriptEditorState {
    /// The content column this window's editor is built under.
    content: Entity,
    /// Where this window's script lives (Save target), fixed for its life.
    source: ScriptSource,
    /// Whether this window's script is editable, fixed for its life.
    editable: bool,
    /// The compile backend to request for this window's script.
    target: ScriptTarget,
    /// Whether the source is still awaited (the item fetch sent, matched on
    /// its `InventoryItemAssetReceived` / `TaskItemAssetReceived` or its
    /// `TransferFailed`).
    pending_load: bool,
    /// The source a save in flight put on the wire, or `None` when none is —
    /// matched on the next `ScriptUploaded` / `AssetUploadFailed`, since a save
    /// is user-triggered one at a time. The text is kept because it, and not
    /// whatever is in the field when the reply lands, is what was stored.
    saving: Option<String>,
    /// The editable body field, when the script is modifiable.
    body_field: Option<Entity>,
    /// The status text node (loading / saving / result), when present.
    status: Option<Entity>,
    /// The container the compile diagnostics list is rebuilt under.
    errors: Option<Entity>,
    /// The current run state of a task script (queried on open); `None` for an
    /// agent script or before the query is answered.
    running: Option<bool>,
    /// The Running toggle's glyph node, repainted when the query answers or the
    /// user toggles it.
    running_check: Option<Entity>,
    /// The `(object, item)` a `RequestScriptRunning` awaits a reply for.
    pending_running: Option<(ObjectKey, InventoryKey)>,
    /// The experience a task script was compiled under (asked on open), which
    /// a save names again; `None` for a script under none, for an agent
    /// script, and before the grid has answered.
    experience: Option<ExperienceKey>,
    /// The experience's name, once the grid has said it.
    experience_name: Option<String>,
    /// The line under the body that says which experience, hidden while
    /// there is none.
    experience_line: Option<Entity>,
}

/// The script editor floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn script_editor_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: "script-editor",
        title: "Script".to_owned(),
        position: Vec2::new(360.0, 90.0),
        // Content-driven, for the reason the notecard editor is: the window
        // used to open at a rect measured against the read-only block, the
        // editable body is taller than that, and the content slot clips — so
        // the Save & Compile row and the diagnostics under it were cut off the
        // bottom of the window. The field's declared lines size the window
        // instead. The grip resizes it from there, and the body **grows with
        // it**: the field fills, so the slot's spare height is the body's
        // (`ui_text_input`'s `fill`).
        default_size: None,
        min_size: Some(Vec2::new(300.0, 200.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// The [`FloaterKey`] of the window showing the script at `source`.
///
/// A task-held script is keyed by its **object and item**, not the item alone:
/// two rezzed copies of one object carry the same item ids, and they are two
/// different scripts.
fn script_key(source: ScriptSource) -> FloaterKey {
    match source {
        ScriptSource::Agent { item_id } => FloaterKey::subject(&item_id),
        ScriptSource::Task { task_id, item_id } => {
            FloaterKey::subject(&format!("{task_id}/{item_id}"))
        }
    }
}

/// Open a script **per script** (`viewer-keyed-floater-audit`): raise this
/// script's window when it is already up, and otherwise spawn one, hang its
/// state off it, fetch the source and (for a task script) query its run state.
///
/// Every open of the frame is honoured, not just the last. A window already up
/// is only raised — never re-fetched — because a re-fetch would replace the
/// resident's unsaved source with the grid's copy, which is the very thing
/// keying these windows is for.
fn open_script(
    mut opens: MessageReader<OpenScript>,
    mut floaters: KeyedFloaters,
    mut commands: Commands,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    for open in opens.read().cloned() {
        let opened = floaters.open(script_editor_floater_spec(), script_key(open.source));
        let KeyedFloaterOpen::Spawned(handle) = opened else {
            continue;
        };
        build_script_window(&mut commands, handle, &open);
        sl_commands.write(SlCommand(fetch_command(open.source, open.asset_id)));
        // A task script has a run state the save must preserve; query it so the
        // Running checkbox reflects reality rather than a guess.
        if let ScriptSource::Task { task_id, item_id } = open.source
            && open.editable
        {
            sl_commands.write(SlCommand(Command::RequestScriptRunning {
                object_id: task_id,
                item_id,
            }));
            // And an experience the save must name again.
            sl_commands.write(SlCommand(Command::RequestScriptExperience {
                task: task_id,
                item_id,
            }));
        }
    }
}

/// Furnish a freshly spawned script window: its title, a loading line, and the
/// [`ScriptEditorState`] the per-window systems find it by.
fn build_script_window(commands: &mut Commands, handle: FloaterHandle, open: &OpenScript) {
    // The title is the script's name (the title node carries no Fluent key, so
    // a direct text set is not fought by the translator).
    commands
        .entity(handle.title_text)
        .insert(Text::new(open.name.clone()));
    let status = spawn_status(commands, handle.content, "script-status-loading", DIM_COLOR);
    let pending_running = match open.source {
        ScriptSource::Task { task_id, item_id } if open.editable => Some((task_id, item_id)),
        ScriptSource::Task { .. } | ScriptSource::Agent { .. } => None,
    };
    commands.entity(handle.root).insert((
        UnsavedWork::default(),
        ScriptEditorState {
            content: handle.content,
            source: open.source,
            editable: open.editable,
            target: open.target,
            pending_load: true,
            saving: None,
            body_field: None,
            status: Some(status),
            errors: None,
            running: None,
            running_check: None,
            pending_running,
            experience: None,
            experience_name: None,
            experience_line: None,
        },
    ));
}

// ---------------------------------------------------------------------------
// Asset received → build the editor.
// ---------------------------------------------------------------------------

/// The fetch that reads the script at `source`: through the simulator, by the
/// item — `SimInvItem`, the agent's own inventory or the object's — as the
/// reference reads it (`LLPreviewLSL::loadAsset`,
/// `LLLiveLSLEditor::loadAsset`, both through `getInvItemAsset`). Second Life
/// lists a script's asset id as nil even to its owner
/// (`book/src/gridspec/lsl.md` § Compiling), so the id cannot be what is
/// asked for; the simulator finds the asset by the item, and a nil id is
/// passed on as it came, as the reference passes it.
fn fetch_command(source: ScriptSource, asset_id: Uuid) -> Command {
    let asset_id = AssetKey::from(asset_id);
    match source {
        ScriptSource::Agent { item_id } => Command::FetchInventoryItemAsset {
            item_id,
            asset_id,
            asset_type: AssetType::ScriptText,
        },
        ScriptSource::Task { task_id, item_id } => Command::FetchTaskItemAsset {
            task: task_id,
            item_id,
            asset_id,
            asset_type: AssetType::ScriptText,
        },
    }
}

/// What `event` says about the source awaited at `source`: its bytes
/// (`Ok`), its refusal (`Err`), or nothing.
fn load_of(event: &SlSessionEvent, source: ScriptSource) -> Option<Result<&[u8], ()>> {
    match (event, source) {
        (
            SlSessionEvent::InventoryItemAssetReceived { item, data, .. },
            ScriptSource::Agent { item_id },
        ) if *item == item_id => Some(Ok(data)),
        (
            SlSessionEvent::TaskItemAssetReceived {
                task, item, data, ..
            },
            ScriptSource::Task { task_id, item_id },
        ) if *task == task_id && *item == item_id => Some(Ok(data)),
        (
            SlSessionEvent::TransferFailed {
                item: Some(item), ..
            },
            ScriptSource::Agent { item_id } | ScriptSource::Task { item_id, .. },
        ) if *item == item_id => Some(Err(())),
        _ => None,
    }
}

/// Fold the fetched script source into the editor once it arrives: decode the
/// UTF-8 text, then build the read-only or editable body.
fn ingest_script_asset(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(Entity, &mut ScriptEditorState)>,
    children: Query<&Children>,
    translator: Translator,
    mut commands: Commands,
) {
    // Collected once and replayed per window: a reader is consumed by the first
    // pass over it, so with two scripts open the second would see nothing.
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for (window, mut state) in &mut windows {
        if !state.pending_load {
            continue;
        }
        let source = state.source;
        let Some(load) = frame.iter().find_map(|event| load_of(&event.0, source)) else {
            continue;
        };
        state.pending_load = false;
        let content = state.content;
        {
            let Ok(data) = load else {
                warn!("the grid refused the source of script {source:?}");
                tear_down(&mut commands, &children, content);
                state.status = Some(spawn_status(
                    &mut commands,
                    content,
                    "script-status-load-failed",
                    ERROR_COLOR,
                ));
                continue;
            };

            // Script source is plain UTF-8 text; a non-UTF-8 byte (a corrupt asset)
            // is shown lossily rather than refused, so the resident sees what is
            // there instead of an opaque error.
            let text = String::from_utf8_lossy(data).into_owned();

            let editable = state.editable;
            let running = state.running.unwrap_or(true);
            tear_down(&mut commands, &children, content);
            let built = populate_editor(
                &mut commands,
                content,
                EditorShape {
                    text: &text,
                    editable,
                    source,
                    running,
                    font_size: FONT_SIZE,
                },
            );
            state.body_field = built.body_field;
            state.status = built.status;
            state.errors = built.errors;
            state.running_check = built.running_check;
            state.experience_line = built.experience_line;
            // The answer may have come before the window had a line for it.
            if let Some(line) = state.experience_line {
                paint_experience(&mut commands, &translator, line, &state);
            }
            // The source as it arrived is the baseline the unsaved-work guard
            // measures against; a read-only window has no buffer to lose and so
            // never gets one.
            if let Some(field) = built.body_field {
                commands
                    .entity(window)
                    .insert(EditedText { field, saved: text });
            }
        }
    }
}

/// The entities [`populate_editor`] hands back to the live state.
#[derive(Debug, Default, Clone, Copy)]
struct BuiltEditor {
    /// The editable body field, when the script is modifiable.
    body_field: Option<Entity>,
    /// The status text node, when the editor offers a Save button.
    status: Option<Entity>,
    /// The compile-diagnostics container, when the editor offers a Save button.
    errors: Option<Entity>,
    /// The Running toggle's glyph node, when a task script is editable.
    running_check: Option<Entity>,
    /// The line that says which experience, when a task script is editable.
    experience_line: Option<Entity>,
}

/// What an editor's content is built from: the script itself, whether it may be
/// edited at all, what a save writes back to, whether the task script is
/// running, and the type size.
///
/// Named rather than passed positionally because two of the five are bare
/// `bool`s — at a call site `true, source, true, font` says nothing about which
/// switch is which.
#[derive(Debug, Clone, Copy)]
struct EditorShape<'a> {
    /// The script text the body starts at.
    text: &'a str,
    /// Whether our permissions allow editing; a `false` gets the read-only
    /// block and the note above it.
    editable: bool,
    /// What a save writes back to — an inventory item or a task script.
    source: ScriptSource,
    /// Whether the task script is running, which seeds the Running toggle.
    running: bool,
    /// The type size the body and chrome are laid out at.
    font_size: f32,
}

/// Build the editor's content under `content`: the body (editable field or
/// read-only block), the Running toggle (task scripts), a Save & Compile button
/// with a status line, and an empty diagnostics container.
fn populate_editor(
    commands: &mut Commands,
    content: Entity,
    shape: EditorShape<'_>,
) -> BuiltEditor {
    let EditorShape {
        text,
        editable,
        source,
        running,
        font_size,
    } = shape;
    if !editable {
        spawn_note(commands, content, "script-readonly-note", font_size);
    }

    // The outline sits over the editor, filled in once the highlighter has
    // read the script. Its labels are the script's own names, so they are
    // literal — a name read as a Fluent key could come out as a sentence — and
    // the prompt is translated where the names are filled in.
    let outline_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(8.0))
            },
            Name::new("script-outline-row"),
            ChildOf(content),
        ))
        .id();
    let outline = spawn_named_combo(
        commands,
        outline_row,
        &ComboSpec {
            element: "script-outline",
            labels: &["…".to_owned()],
            active: 0,
            tab_index: 1,
            font_size,
            translate_labels: false,
        },
        "script-outline-name",
    );

    // A no-modify script gets the same editor, read-only: it can still be
    // read, searched and copied.
    let editor = spawn_code_editor(
        commands,
        content,
        &CodeEditorSpec {
            initial: text.to_owned(),
            tab_index: 1,
            font_size,
            visible_lines: BODY_VISIBLE_LINES,
            read_only: !editable,
            name_key: Some("script-body-name"),
            ..CodeEditorSpec::new("script-body")
        },
    );
    let body_field = editable.then_some(editor.field);
    commands.entity(editor.field).insert(ScriptBody);
    commands.entity(outline).insert(ScriptOutline {
        field: editor.field,
        labels: Vec::new(),
        targets: Vec::new(),
    });

    let running_check = (editable && source.is_task())
        .then(|| spawn_run_controls(commands, content, running, font_size));
    // Hidden until the grid says the script is under an experience.
    let experience_line = (editable && source.is_task()).then(|| {
        commands
            .spawn((
                Text::default(),
                UiFont::Sans.at(font_size),
                text_role(DIM_COLOR),
                Node {
                    display: Display::None,
                    ..default()
                },
                Name::new("script-experience"),
                ChildOf(content),
            ))
            .id()
    });

    let (status, errors) = if editable {
        let bar = commands
            .spawn((
                Node {
                    align_items: AlignItems::Center,
                    ..row(Val::Px(8.0))
                },
                ChildOf(content),
            ))
            .id();
        let _save = spawn_save_button(commands, bar, "script-save", "script-save", font_size);
        // The reference's Edit menu entries for the two windows, as buttons:
        // the keys are the editor's own, these are for finding them.
        spawn_editor_button(commands, bar, editor.field, EditorButton::Find, font_size);
        spawn_editor_button(
            commands,
            bar,
            editor.field,
            EditorButton::GoToLine,
            font_size,
        );
        let status = commands
            .spawn((
                Text::default(),
                UiFont::Sans.at(font_size),
                text_role(DIM_COLOR),
                ChildOf(bar),
            ))
            .id();
        // The diagnostics list is rebuilt under this column on every compile.
        // Bounded and scrollable, because a failed compile hands back as many
        // rows as the script has errors: unbounded, the twentieth diagnostic
        // would push the list past the window's clipping content slot (and
        // squeeze the body field, which shrinks to fit, into nothing) — the
        // window's height is fixed, so this list's growth has to stop somewhere
        // reachable.
        // The list and its scrollbar share a row, which is what the height
        // bound applies to.
        let errors_row = commands
            .spawn((
                Node {
                    max_height: Val::Px(DIAGNOSTICS_HEIGHT),
                    ..row(Val::ZERO)
                },
                Name::new("script-diagnostics-row"),
                ChildOf(content),
            ))
            .id();
        let errors = commands
            .spawn((
                Node {
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    overflow: Overflow::scroll_y(),
                    ..column(Val::Px(2.0))
                },
                ScrollPosition::default(),
                Pickable::default(),
                Name::new("script-diagnostics"),
                ChildOf(errors_row),
            ))
            .id();
        spawn_scrollbar(
            commands,
            errors_row,
            ScrollTarget::Container(errors),
            Node::default(),
            "script-diagnostics-scrollbar",
        );
        commands.entity(errors).observe(on_diagnostics_scroll);
        (Some(status), Some(errors))
    } else {
        (None, None)
    };

    BuiltEditor {
        body_field,
        status,
        errors,
        running_check,
        experience_line,
    }
}

/// Upload one window's edited source over its `UpdateScript*` capability and
/// have the simulator compile it — the Save button's press, and equally the
/// "Save" answer to the unsaved-work confirmation, which is why this is a system
/// over [`SaveEditorWindow`] rather than an observer on the button.
///
/// The source sent is held on the window, not re-read when the reply lands: a
/// resident who keeps typing while the compile is in flight has not saved *that*
/// text, and clearing the unsaved-work mark against the buffer as it stands
/// afterwards would claim they had.
fn save_script(
    mut requests: MessageReader<SaveEditorWindow>,
    mut windows: Query<&mut ScriptEditorState>,
    fields: Query<&EditableText>,
    children: Query<&Children>,
    mut sl_commands: MessageWriter<SlCommand>,
    mut commands: Commands,
) {
    for request in requests.read() {
        let Ok(mut state) = windows.get_mut(request.window) else {
            continue;
        };
        let (Some(field_entity), true) = (state.body_field, state.editable) else {
            continue;
        };
        let Ok(field) = fields.get(field_entity) else {
            continue;
        };
        let source = field.value().to_string();
        let running = state.running.unwrap_or(true);
        sl_commands.write(SlCommand(Command::UploadScript {
            location: state.source.location(running, state.experience),
            target: state.target,
            source: source.clone().into_bytes(),
        }));
        state.saving = Some(source);
        // A fresh compile supersedes the previous run's diagnostics.
        if let Some(errors) = state.errors {
            tear_down(&mut commands, &children, errors);
        }
        if let Some(status) = state.status {
            set_status(&mut commands, status, "script-status-saving", DIM_COLOR);
        }
    }
}

// ---------------------------------------------------------------------------
// Run-state query reply.
// ---------------------------------------------------------------------------

/// Reflect a `RequestScriptRunning` reply into the Running toggle: record the run
/// state and repaint the checkbox glyph.
fn report_script_running(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<&mut ScriptEditorState>,
    mut commands: Commands,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for mut state in &mut windows {
        for event in &frame {
            let SlSessionEvent::ScriptRunning {
                object_id,
                item_id,
                running,
            } = &event.0
            else {
                continue;
            };
            if state.pending_running != Some((*object_id, *item_id)) {
                continue;
            }
            state.running = Some(*running);
            set_running_tick(&mut commands, state.running_check, *running);
        }
    }
}

// ---------------------------------------------------------------------------
// The script's experience.
// ---------------------------------------------------------------------------

/// Take the grid's answer to which experience a task script is under, ask for
/// that experience's name, and say both under the body.
fn report_script_experience(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<&mut ScriptEditorState>,
    translator: Translator,
    mut sl_commands: MessageWriter<SlCommand>,
    mut commands: Commands,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for mut state in &mut windows {
        let ScriptSource::Task { task_id, item_id } = state.source else {
            continue;
        };
        let mut changed = false;
        for event in &frame {
            match &event.0 {
                SlSessionEvent::ScriptExperience {
                    task,
                    item_id: item,
                    experience,
                } if *task == task_id && *item == item_id => {
                    state.experience = *experience;
                    state.experience_name = None;
                    changed = true;
                    if let Some(experience) = experience {
                        sl_commands.write(SlCommand(Command::RequestExperienceInfo {
                            experience_ids: vec![*experience],
                        }));
                    }
                }
                SlSessionEvent::ExperienceInfo(infos) => {
                    let name = infos
                        .iter()
                        .find(|info| Some(info.public_id) == state.experience && !info.missing)
                        .map(|info| info.name.clone());
                    if name.is_some() {
                        state.experience_name = name;
                        changed = true;
                    }
                }
                _other => {}
            }
        }
        if let (true, Some(line)) = (changed, state.experience_line) {
            paint_experience(&mut commands, &translator, line, &state);
        }
    }
}

/// Write the experience line of a window: the experience's name — its id
/// until the grid has said the name — or nothing at all for a script under
/// none.
fn paint_experience(
    commands: &mut Commands,
    translator: &Translator,
    line: Entity,
    state: &ScriptEditorState,
) {
    let Some(experience) = state.experience else {
        commands.entity(line).insert(Node {
            display: Display::None,
            ..default()
        });
        return;
    };
    let name = state
        .experience_name
        .clone()
        .unwrap_or_else(|| experience.to_string());
    commands.entity(line).insert((
        Text::new(translator.format("script-experience", &TransArgs::new().text("name", &name))),
        Node::default(),
    ));
}

// ---------------------------------------------------------------------------
// Save / compile result.
// ---------------------------------------------------------------------------

/// Report the outcome of an in-flight script save. A save is user-triggered one
/// at a time, so the next terminal upload event while `saving` is set is treated
/// as its result. A [`SlSessionEvent::ScriptUploaded`] carries the compile
/// outcome; an [`SlSessionEvent::AssetUploadFailed`] is a transport failure.
fn report_script_save(
    mut events: MessageReader<SlEvent>,
    mut windows: Query<(&mut ScriptEditorState, Option<&mut EditedText>)>,
    mut inventory: Option<ResMut<crate::inventory::InventoryModel>>,
    children: Query<&Children>,
    translator: Translator,
    mut commands: Commands,
) {
    let frame: Vec<&SlEvent> = events.read().collect();
    if frame.is_empty() {
        return;
    }
    for (mut state, mut edited) in &mut windows {
        for event in &frame {
            let Some(stored) = state.saving.clone() else {
                continue;
            };
            match &event.0 {
                SlSessionEvent::ScriptUploaded {
                    new_asset,
                    compiled,
                    errors,
                    ..
                } => {
                    state.saving = None;
                    // The source that went out is now what is stored, so it is
                    // the new baseline the unsaved-work guard measures against —
                    // and a window whose close was waiting on this save can now
                    // close. A *failed compile* still stored the source (the
                    // simulator saves and then compiles), so this is not gated
                    // on `compiled`.
                    let rows: Vec<(String, Option<ErrorTarget>)> = errors
                        .iter()
                        .map(|error| {
                            let target =
                                state
                                    .body_field
                                    .zip(error.line)
                                    .map(|(field, line)| ErrorTarget {
                                        field,
                                        line: usize::try_from(line).unwrap_or(usize::MAX),
                                        column: error
                                            .character_column(&stored)
                                            .and_then(|column| usize::try_from(column).ok())
                                            .unwrap_or(1),
                                    });
                            (error_line(&translator, error, &stored), target)
                        })
                        .collect();
                    if let Some(edited) = edited.as_mut() {
                        edited.saved = stored;
                    }
                    // Follow the item onto the asset the save wrote, or the
                    // next open of this script fetches the source as it was
                    // *before* — see the notecard editor for the same
                    // rebinding and why the reply's item id is not relied on.
                    if let (Some(new_asset), ScriptSource::Agent { item_id }) =
                        (new_asset, state.source)
                        && let Some(model) = inventory.as_mut()
                    {
                        let _folder = model.rebind_asset(item_id, *new_asset);
                    }
                    let (key, color) = if *compiled {
                        ("script-status-saved", DIM_COLOR)
                    } else {
                        ("script-status-compile-failed", ERROR_COLOR)
                    };
                    if let Some(status) = state.status {
                        set_status(&mut commands, status, key, color);
                    }
                    if let Some(container) = state.errors {
                        tear_down(&mut commands, &children, container);
                        for (row, target) in rows {
                            spawn_error_row(&mut commands, container, row, target, FONT_SIZE);
                        }
                    }
                }
                SlSessionEvent::AssetUploadFailed { reason } => {
                    warn!("script save failed: {reason}");
                    // Nothing was stored, so the baseline stands and the work is
                    // still unsaved — a window that was closing on this save
                    // stays up with the failure on screen.
                    state.saving = None;
                    if let Some(status) = state.status {
                        set_status(
                            &mut commands,
                            status,
                            "script-status-save-failed",
                            ERROR_COLOR,
                        );
                    }
                }
                _other => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Content builders.
// ---------------------------------------------------------------------------

/// The notice a run control raises when the script's object is not in the
/// scene — the reference's `CouldNotStartStopScript`, which its Running toggle
/// and its Reset both raise.
const COULD_NOT_START_STOP: &str = "CouldNotStartStopScript";

/// What a task script's run controls ask of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunControl {
    /// The Running toggle: run the script (`true`) or stop it.
    Run(bool),
    /// The Reset button: start the script over from its `state_entry`.
    Reset,
}

/// What becomes of a run control pressed in a script's window.
#[derive(Debug, Clone)]
enum RunControlOutcome {
    /// Send this to the grid.
    Send(Box<Command>),
    /// The script's object is not in the scene (out of range, or deleted):
    /// say so, and send nothing.
    ObjectMissing,
    /// The script is in the agent's inventory, which runs nothing.
    NotTask,
}

/// What a run control pressed on the script at `source` comes to, given
/// whether its object is in the scene — the reference's
/// `LLLiveLSLEditor::onRunningCheckboxClicked` and `onReset`, which send at
/// once rather than waiting for a save, and only for an object they can find.
fn run_control_outcome(
    source: ScriptSource,
    control: RunControl,
    in_scene: impl FnOnce(ObjectKey) -> bool,
) -> RunControlOutcome {
    let ScriptSource::Task { task_id, item_id } = source else {
        return RunControlOutcome::NotTask;
    };
    if !in_scene(task_id) {
        return RunControlOutcome::ObjectMissing;
    }
    RunControlOutcome::Send(Box::new(match control {
        RunControl::Run(running) => Command::SetScriptRunning {
            object_id: task_id,
            item_id,
            running,
        },
        RunControl::Reset => Command::ResetScript {
            object_id: task_id,
            item_id,
        },
    }))
}

/// What a run control reads and writes: the scene it finds the script's
/// object in (none in the gallery's specimen, where nothing is found), the
/// session it asks, and the notices it raises.
///
/// The two queues are optional because the observers holding this are
/// validated wherever their button is spawned, and an app that only lays
/// the editor out (the gallery, the UI contract sweep) registers neither.
#[derive(SystemParam)]
struct RunControlCx<'w> {
    /// The objects the viewer holds.
    objects: Option<Res<'w, ObjectState>>,
    /// The session's command queue.
    sl_commands: Option<ResMut<'w, Messages<SlCommand>>>,
    /// The notification queue.
    notify: Option<ResMut<'w, Messages<ShowNotification>>>,
}

impl RunControlCx<'_> {
    /// Carry out a run control on the script at `source`; whether it was
    /// sent. When the object is not in the scene the resident is told so.
    fn apply(&mut self, source: ScriptSource, control: RunControl) -> bool {
        let objects = self.objects.as_deref();
        let outcome = run_control_outcome(source, control, |task| {
            objects.is_some_and(|objects| !objects.scoped_by_full_id(task.uuid()).is_empty())
        });
        match outcome {
            RunControlOutcome::Send(command) => {
                let Some(queue) = self.sl_commands.as_mut() else {
                    warn!("no session to send {} to", command.name());
                    return false;
                };
                queue.write(SlCommand(*command));
                true
            }
            RunControlOutcome::ObjectMissing => {
                match self.notify.as_mut() {
                    Some(queue) => {
                        queue.write(ShowNotification::new(COULD_NOT_START_STOP));
                    }
                    None => warn!("the script's object is not in the scene"),
                }
                false
            }
            RunControlOutcome::NotTask => false,
        }
    }
}

/// Spawn a task script's run controls on one row: the Running toggle (the
/// shared checkbox widget) and the Reset button, as the reference sets them
/// side by side under its live script editor. Returns the checkbox, whose
/// `Checked` the run-state query moves.
fn spawn_run_controls(
    commands: &mut Commands,
    parent: Entity,
    running: bool,
    font_size: f32,
) -> Entity {
    let bar = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..row(Val::Px(8.0))
            },
            Name::new("script-run-controls"),
            ChildOf(parent),
        ))
        .id();
    let checkbox = spawn_checkbox(
        commands,
        bar,
        &CheckboxSpec {
            element: "script-running",
            label: "script-running".to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    let entity = checkbox.checkbox;
    if running {
        commands.entity(entity).insert(Checked);
    }
    commands.entity(entity).observe(on_running_toggle);
    let reset = ui_spawn::spawn_button(
        commands,
        bar,
        ButtonSpec::bordered(UiLabel::key("script-reset"), "script-reset")
            .tab_index(0)
            .colors(CONTROL_BACKGROUND, CONTROL_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size),
    )
    .button;
    commands.entity(reset).observe(on_reset_press);
    entity
}

/// The Running toggle was toggled: start or stop the script **now**, as the
/// reference does, and remember the state so the next Save carries it too (a
/// save is a recompile, which must not silently start or stop the script).
/// When the object is not in the scene the tick goes back and the resident is
/// told why.
fn on_running_toggle(
    change: On<ValueChange<bool>>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    mut windows: Query<&mut ScriptEditorState>,
    mut control: RunControlCx,
    mut commands: Commands,
) {
    // The toggle belongs to the window it sits in — with two scripts open,
    // this must not flip the other one's run state.
    let Some(window) = host_floater(change.source, &parents, &floaters) else {
        return;
    };
    let Ok(mut state) = windows.get_mut(window) else {
        return;
    };
    if control.apply(state.source, RunControl::Run(change.value)) {
        state.running = Some(change.value);
    } else {
        set_running_tick(&mut commands, state.running_check, !change.value);
    }
}

/// The Reset button was pressed: have the grid start the script over, as the
/// reference's Reset does, or say why it cannot.
fn on_reset_press(
    press: On<PointerPress>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    windows: Query<&ScriptEditorState>,
    mut control: RunControlCx,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Some(window) = host_floater(press.entity, &parents, &floaters) else {
        return;
    };
    let Ok(state) = windows.get(window) else {
        return;
    };
    let _sent = control.apply(state.source, RunControl::Reset);
}

/// Grey a window's Running toggle while its save is in flight, as the
/// reference does (`LLLiveLSLEditor::draw`, `setEnabled(!mIsSaving)`): the save
/// carries the run state the toggle showed when it went, and a toggle sent
/// while the grid compiles would race the state the compile applies.
fn hold_running_while_saving(
    windows: Query<&ScriptEditorState>,
    toggles: Query<Has<InteractionDisabled>>,
    mut commands: Commands,
) {
    for state in &windows {
        let Some(toggle) = state.running_check else {
            continue;
        };
        let Ok(disabled) = toggles.get(toggle) else {
            continue;
        };
        match (state.saving.is_some(), disabled) {
            (true, false) => {
                commands.entity(toggle).insert(InteractionDisabled);
            }
            (false, true) => {
                commands.entity(toggle).remove::<InteractionDisabled>();
            }
            (true, true) | (false, false) => {}
        }
    }
}

/// Put the Running toggle's tick where the run state says — for the grid's own
/// answer, which arrives long after the click that asked for it.
fn set_running_tick(commands: &mut Commands, checkbox: Option<Entity>, running: bool) {
    let Some(checkbox) = checkbox else {
        return;
    };
    if running {
        commands.entity(checkbox).insert(Checked);
    } else {
        commands.entity(checkbox).remove::<Checked>();
    }
}

/// One compile diagnostic's line: the position (when the grid gave one, a line
/// alone for a Luau error) plus the message, formatted for the active locale.
/// The column is put in characters of the `source` that was saved, whichever
/// unit the grid counted it in.
fn error_line(translator: &Translator, error: &ScriptCompileError, source: &str) -> String {
    match (error.line, error.character_column(source)) {
        (Some(line), Some(column)) => translator.format(
            "script-error-at",
            &TransArgs::new()
                .int("line", i64::from(line))
                .int("column", i64::from(column))
                .text("message", &error.message),
        ),
        // A Luau error names its line only.
        (Some(line), None) => translator.format(
            "script-error-at-line",
            &TransArgs::new()
                .int("line", i64::from(line))
                .text("message", &error.message),
        ),
        (None, _) => translator.format(
            "script-error-nopos",
            &TransArgs::new().text("message", &error.message),
        ),
    }
}

/// Where a compile diagnostic's row takes the caret: the editor's field and the
/// 1-based line and column the error names.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct ErrorTarget {
    /// The editor's field.
    field: Entity,
    /// The line the error is on.
    line: usize,
    /// The column, in characters; 1 when the grid gave none.
    column: usize,
}

/// Spawn one compile-diagnostic row showing `line` (see [`error_line`]) under
/// the diagnostics list `parent` — a row that, when the error names a line,
/// takes the caret there on a click.
fn spawn_error_row(
    commands: &mut Commands,
    parent: Entity,
    line: String,
    target: Option<ErrorTarget>,
    font_size: f32,
) {
    let mut row = commands.spawn((
        Text::new(line),
        UiFont::Mono.at(font_size),
        text_meaning(ERROR_COLOR, ERROR_TEXT_CLASS),
        ChildOf(parent),
    ));
    if let Some(target) = target {
        row.insert((target, Pickable::default()))
            .observe(on_error_row_press);
    }
}

/// A diagnostic row was clicked: put the caret where its error is.
fn on_error_row_press(
    press: On<PointerPress>,
    targets: Query<&ErrorTarget>,
    mut go_to: MessageWriter<CodeEditorGoTo>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(target) = targets.get(press.entity) else {
        return;
    };
    go_to.write(CodeEditorGoTo {
        field: target.field,
        line: target.line,
        column: target.column,
    });
}

/// Which of the editor's windows a bar button opens.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum EditorButton {
    /// Search / Replace.
    Find,
    /// Go to Line.
    GoToLine,
}

/// The field a bar button opens its window over.
#[derive(Component, Debug, Clone, Copy)]
struct EditorButtonField(Entity);

/// Spawn a bar button that opens one of the editor's windows over `field`.
fn spawn_editor_button(
    commands: &mut Commands,
    parent: Entity,
    field: Entity,
    which: EditorButton,
    font_size: f32,
) {
    let key = match which {
        EditorButton::Find => "script-find",
        EditorButton::GoToLine => "script-go-to-line",
    };
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(key), key)
            .tab_index(2)
            .colors(CONTROL_BACKGROUND, CONTROL_BORDER)
            .label_color(LABEL_COLOR)
            .font_size(font_size),
    )
    .button;
    commands
        .entity(button)
        .insert((which, EditorButtonField(field)))
        .observe(on_editor_button);
}

/// A bar button was pressed: open its window over the editor.
fn on_editor_button(
    press: On<PointerPress>,
    buttons: Query<(&EditorButton, &EditorButtonField)>,
    mut find: MessageWriter<OpenFindReplace>,
    mut go_to: MessageWriter<OpenGoToLine>,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok((which, field)) = buttons.get(press.entity) else {
        return;
    };
    match which {
        EditorButton::Find => {
            find.write(OpenFindReplace { field: field.0 });
        }
        EditorButton::GoToLine => {
            go_to.write(OpenGoToLine { field: field.0 });
        }
    }
}

/// Scroll the bounded diagnostics list with the mouse wheel (its own
/// [`ScrollPosition`]), matching the notecard reader and the result lists.
fn on_diagnostics_scroll(mut event: On<PointerScroll>, mut positions: Query<&mut ScrollPosition>) {
    /// Logical pixels one wheel notch scrolls.
    const LINE_SCROLL_PIXELS: f32 = 24.0;
    if let Ok(mut position) = positions.get_mut(event.entity) {
        position.0.y = (position.0.y - event.y * LINE_SCROLL_PIXELS).max(0.0);
    }
    event.propagate(false);
}

// ---------------------------------------------------------------------------
// Gallery specimen.
// ---------------------------------------------------------------------------

/// The sample LSL source the specimen's body shows.
const SPECIMEN_TEXT: &str = "default\n{\n    state_entry()\n    {\n        \
                             llSay(0, \"Hello, Avatar!\");\n    }\n}\n";

/// Spawn the script editor's content specimen: the live `populate_editor` for
/// an editable task script — its body, its (live) Running toggle, its Save &
/// Compile button — with one sample compile-error row drawn by the live
/// `spawn_error_row`, built with no floater / session so `crate::ui_test`
/// sweeps its layout across every script, scale and font.
///
/// The row's line is sample data rather than `error_line`'s output: that
/// formats through the `Translator`, which the element sweep does not stand up.
pub fn spawn_script_editor_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let col = commands
        .spawn((
            Node {
                ..column(Val::Px(6.0))
            },
            ChildOf(parent),
        ))
        .id();
    // A task source so the Running toggle is swept alongside the body.
    let source = ScriptSource::Task {
        task_id: ObjectKey::from(Uuid::from_u128(0)),
        item_id: InventoryKey::from(Uuid::from_u128(0)),
    };
    let built = populate_editor(
        commands,
        col,
        EditorShape {
            text: &cx.text(SPECIMEN_TEXT),
            editable: true,
            source,
            running: true,
            font_size: cx.font_size,
        },
    );
    // A representative diagnostic so the error-list layout is swept too.
    if let Some(errors) = built.errors {
        spawn_error_row(
            commands,
            errors,
            cx.text("Line 5, column 9: syntax error"),
            None,
            cx.font_size,
        );
    }
    col
}

#[cfg(test)]
mod tests {
    use crate::intents::ScriptSource;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::ScriptUploadLocation;
    use sl_client_bevy::{InventoryKey, ObjectKey, Uuid};

    /// A task upload carries the run state through as `is_script_running` and
    /// the experience the script is under; an agent upload has neither.
    #[test]
    fn task_location_carries_run_state_and_experience() {
        let item_id = InventoryKey::from(Uuid::from_u128(1));
        let task_id = ObjectKey::from(Uuid::from_u128(2));
        let experience = sl_client_bevy::ExperienceKey::from(Uuid::from_u128(3));

        let agent = ScriptSource::Agent { item_id }.location(true, Some(experience));
        assert_eq!(agent, ScriptUploadLocation::AgentInventory { item_id });

        for experience in [None, Some(experience)] {
            let task = ScriptSource::Task { task_id, item_id }.location(false, experience);
            assert_eq!(
                task,
                ScriptUploadLocation::TaskInventory {
                    task_id,
                    item_id,
                    running: false,
                    experience,
                }
            );
        }
    }

    /// The run controls send at once, for a task script whose object is in
    /// the scene: Running as `SetScriptRunning`, Reset as `ScriptReset`.
    #[test]
    fn run_controls_send_for_a_task_script_in_the_scene() -> Result<(), Box<dyn core::error::Error>>
    {
        use super::{RunControl, RunControlOutcome, run_control_outcome};
        use sl_client_bevy::Command;
        let object_id = ObjectKey::from(Uuid::from_u128(4));
        let item_id = InventoryKey::from(Uuid::from_u128(5));
        let task = ScriptSource::Task {
            task_id: object_id,
            item_id,
        };
        for running in [false, true] {
            let outcome =
                run_control_outcome(task, RunControl::Run(running), |asked| asked == object_id);
            let RunControlOutcome::Send(ref command) = outcome else {
                return Err(format!("Running {running} came to {outcome:?}").into());
            };
            assert!(
                matches!(
                    **command,
                    Command::SetScriptRunning {
                        object_id: sent_object,
                        item_id: sent_item,
                        running: sent_running,
                    } if sent_object == object_id && sent_item == item_id && sent_running == running
                ),
                "Running {running} came to {outcome:?}"
            );
        }
        let outcome = run_control_outcome(task, RunControl::Reset, |asked| asked == object_id);
        let RunControlOutcome::Send(ref command) = outcome else {
            return Err(format!("Reset came to {outcome:?}").into());
        };
        assert!(
            matches!(
                **command,
                Command::ResetScript {
                    object_id: sent_object,
                    item_id: sent_item,
                } if sent_object == object_id && sent_item == item_id
            ),
            "Reset came to {outcome:?}"
        );
        Ok(())
    }

    /// The Running toggle is greyed while a save is in flight and given back
    /// when its reply has come.
    #[test]
    fn running_is_held_while_a_save_is_in_flight() {
        use super::{ScriptEditorState, hold_running_while_saving};
        use bevy::prelude::*;
        use bevy::ui::InteractionDisabled;
        use sl_client_bevy::ScriptTarget;

        let mut app = App::new();
        app.add_systems(Update, hold_running_while_saving);
        let toggle = app.world_mut().spawn_empty().id();
        let content = app.world_mut().spawn_empty().id();
        let window = app
            .world_mut()
            .spawn(ScriptEditorState {
                content,
                source: ScriptSource::Task {
                    task_id: ObjectKey::from(Uuid::from_u128(4)),
                    item_id: InventoryKey::from(Uuid::from_u128(5)),
                },
                editable: true,
                target: ScriptTarget::Mono,
                pending_load: false,
                saving: None,
                body_field: None,
                status: None,
                errors: None,
                running: Some(true),
                running_check: Some(toggle),
                pending_running: None,
                experience: None,
                experience_name: None,
                experience_line: None,
            })
            .id();
        let held = |app: &App| app.world().entity(toggle).contains::<InteractionDisabled>();

        app.update();
        assert!(!held(&app), "no save is in flight");
        if let Some(mut state) = app.world_mut().get_mut::<ScriptEditorState>(window) {
            state.saving = Some("default {}".to_owned());
        }
        app.update();
        assert!(held(&app), "a save is in flight");
        if let Some(mut state) = app.world_mut().get_mut::<ScriptEditorState>(window) {
            state.saving = None;
        }
        app.update();
        assert!(!held(&app), "the save has been answered");
    }

    /// With the object out of the scene nothing is sent and the resident is
    /// told; an agent-inventory script has no run state to control.
    #[test]
    fn run_controls_send_nothing_without_the_object() {
        use super::{RunControl, RunControlOutcome, run_control_outcome};
        let task = ScriptSource::Task {
            task_id: ObjectKey::from(Uuid::from_u128(4)),
            item_id: InventoryKey::from(Uuid::from_u128(5)),
        };
        for control in [
            RunControl::Run(true),
            RunControl::Run(false),
            RunControl::Reset,
        ] {
            let outcome = run_control_outcome(task, control, |_asked| false);
            assert!(
                matches!(outcome, RunControlOutcome::ObjectMissing),
                "{control:?} without the object came to {outcome:?}"
            );
            let agent = ScriptSource::Agent {
                item_id: InventoryKey::from(Uuid::from_u128(5)),
            };
            let outcome = run_control_outcome(agent, control, |_asked| true);
            assert!(
                matches!(outcome, RunControlOutcome::NotTask),
                "{control:?} on an agent script came to {outcome:?}"
            );
        }
    }

    /// The editor's table: Second Life's served document plus the functions it
    /// compiles and leaves out, so a call to one is not undefined; OpenSim's
    /// document alone; nothing before a document is served.
    mod grid_table {
        use super::super::{GridLslSyntax, LslSyntaxSources, track_grid_lsl_syntax};
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{OpenSimExtras, SimulatorFeatures, SlEvent, SlSessionEvent};
        use sl_lsl::ast::TypeName;
        use sl_lsl::{DiagnosticKind, LslArgument, LslFunction, LslSyntax, analyze, parse};

        /// A served table holding `llSay` alone.
        fn served() -> LslSyntax {
            let mut syntax = LslSyntax::default();
            let _prev = syntax.functions.insert(
                "llSay".to_owned(),
                LslFunction {
                    arguments: vec![
                        LslArgument {
                            name: "channel".to_owned(),
                            arg_type: Some(TypeName::Integer),
                            tooltip: None,
                        },
                        LslArgument {
                            name: "msg".to_owned(),
                            arg_type: Some(TypeName::String),
                            tooltip: None,
                        },
                    ],
                    ..LslFunction::default()
                },
            );
            syntax
        }

        /// The functions `source` calls that `syntax` reports undefined.
        fn undefined(source: &str, syntax: &LslSyntax) -> Vec<String> {
            analyze(&parse(source).script, syntax)
                .into_iter()
                .filter_map(|diagnostic| match diagnostic.kind {
                    DiagnosticKind::UndefinedFunction { name } => Some(name),
                    _ => None,
                })
                .collect()
        }

        /// A script calling one served and one unserved function.
        const SCRIPT: &str = "default { state_entry() { llSay(0, \"hi\"); \
                              llPointAt(<1.0, 2.0, 3.0>); llStopPointAt(); } }";

        /// An app running the tracker alone.
        fn tracker_app() -> App {
            let mut app = App::new();
            app.add_message::<SlEvent>()
                .init_resource::<GridLslSyntax>()
                .init_resource::<LslSyntaxSources>()
                .add_systems(Update, track_grid_lsl_syntax);
            app
        }

        /// Deliver `event` and run a frame.
        fn deliver(app: &mut App, event: SlSessionEvent) {
            app.world_mut().write_message(SlEvent(event));
            app.update();
        }

        /// The table the editor holds now.
        fn table(app: &App) -> LslSyntax {
            (*app.world().resource::<GridLslSyntax>().0).clone()
        }

        /// On Second Life the five unserved functions are in the table, so
        /// the semantic pass leaves a call to one alone; the served table
        /// alone flags it, which is the bug.
        #[test]
        fn second_life_accepts_the_unserved_functions() {
            assert_eq!(undefined(SCRIPT, &served()), ["llPointAt", "llStopPointAt"]);
            let mut app = tracker_app();
            deliver(&mut app, SlSessionEvent::LslSyntax(Box::new(served())));
            let table = table(&app);
            assert_eq!(undefined(SCRIPT, &table), Vec::<String>::new());
            assert_eq!(table.functions.len(), 6);
            // A call that is in neither stays undefined.
            assert_eq!(
                undefined("default { state_entry() { llNoSuch(); } }", &table),
                ["llNoSuch"]
            );
        }

        /// On OpenSim the table is the served one, whichever of the two
        /// arrives first.
        #[test]
        fn opensim_keeps_its_own_document() {
            let opensim = SimulatorFeatures {
                open_sim_extras: Some(OpenSimExtras::default()),
                ..SimulatorFeatures::default()
            };
            let mut app = tracker_app();
            deliver(&mut app, SlSessionEvent::LslSyntax(Box::new(served())));
            deliver(
                &mut app,
                SlSessionEvent::SimulatorFeatures(Box::new(opensim.clone())),
            );
            assert_eq!(table(&app), served());

            let mut app = tracker_app();
            deliver(
                &mut app,
                SlSessionEvent::SimulatorFeatures(Box::new(opensim)),
            );
            deliver(&mut app, SlSessionEvent::LslSyntax(Box::new(served())));
            assert_eq!(table(&app), served());

            // Back on Second Life, the supplement returns.
            deliver(&mut app, SlSessionEvent::SimulatorFeatures(Box::default()));
            assert_eq!(table(&app).functions.len(), 6);
        }

        /// Before a document is served the table stays empty, which keeps
        /// the semantic pass from checking symbols at all.
        #[test]
        fn nothing_served_stays_empty() {
            let mut app = tracker_app();
            deliver(&mut app, SlSessionEvent::SimulatorFeatures(Box::default()));
            assert!(table(&app).is_empty());
            assert_eq!(undefined(SCRIPT, &table(&app)), Vec::<String>::new());
        }
    }

    /// **One window per script** (`viewer-keyed-floater-audit`): the open path,
    /// driven by the message an object-contents row writes.
    ///
    /// The reference opens several scripts at once, and each window's unsaved
    /// source is its own — which the singleton editor could not hold.
    mod instances {
        use super::super::{ScriptEditorState, open_script, script_key};
        use crate::floater::{Floater, FloaterCommand, FloaterOp, FloaterPlugin};
        use crate::intents::{OpenScript, ScriptSource};
        use crate::ui::UiRoot;
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{Command, InventoryKey, ObjectKey, ScriptTarget, SlCommand, Uuid};

        /// A boxed error so tests can use `?` rather than the disallowed
        /// `unwrap` / `expect`.
        type TestError = Box<dyn core::error::Error>;

        /// Two scripts: one in the agent's inventory, one inside an object.
        fn scripts() -> (ScriptSource, ScriptSource) {
            (
                ScriptSource::Agent {
                    item_id: InventoryKey::from(Uuid::from_u128(0xC3)),
                },
                ScriptSource::Task {
                    task_id: ObjectKey::from(Uuid::from_u128(0xD4)),
                    item_id: InventoryKey::from(Uuid::from_u128(0xE5)),
                },
            )
        }

        /// An app with the floater manager and this module's open path.
        fn editor_app() -> App {
            let mut app = App::new();
            app.add_message::<SlCommand>()
                .add_message::<OpenScript>()
                .init_resource::<UiScale>()
                .init_resource::<ButtonInput<KeyCode>>()
                .add_plugins(FloaterPlugin)
                .add_systems(Update, open_script);
            let root = app.world_mut().spawn(Node::default()).id();
            app.insert_resource(UiRoot(root));
            app.update();
            app
        }

        /// Open a script the way every caller does — by writing the message.
        fn open(app: &mut App, source: ScriptSource, asset: u128) {
            app.world_mut().write_message(OpenScript {
                name: "A script".to_owned(),
                asset_id: Uuid::from_u128(asset),
                editable: true,
                source,
                target: ScriptTarget::Mono,
            });
            app.update();
        }

        /// Every live script window, as (entity, source) pairs.
        fn windows(app: &mut App) -> Vec<(Entity, ScriptSource)> {
            app.world_mut()
                .query::<(Entity, &ScriptEditorState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.source))
                .collect()
        }

        /// How many asset fetches the session was asked for this frame.
        fn fetches(app: &App) -> usize {
            app.world()
                .resource::<Messages<SlCommand>>()
                .iter_current_update_messages()
                .filter(|command| {
                    matches!(
                        command.0,
                        Command::FetchInventoryItemAsset { .. }
                            | Command::FetchTaskItemAsset { .. }
                    )
                })
                .count()
        }

        /// Two scripts are two windows, each with its own source and content
        /// column — including a task script, which is keyed by object *and*
        /// item so two rezzed copies of one object stay apart.
        #[test]
        fn two_scripts_open_two_windows() -> Result<(), TestError> {
            let (agent_script, task_script) = scripts();
            let mut app = editor_app();
            open(&mut app, agent_script, 0xC3_00);
            open(&mut app, task_script, 0xE5_00);

            let open_windows = windows(&mut app);
            assert_eq!(
                open_windows.len(),
                2,
                "the second script reused the first window"
            );
            let world = app.world();
            let contents: Vec<Entity> = open_windows
                .iter()
                .filter_map(|(window, _source)| world.get::<ScriptEditorState>(*window))
                .map(|state| state.content)
                .collect();
            assert!(
                contents.first() != contents.get(1),
                "both windows build into one content column"
            );
            let keys: Vec<Option<&crate::floater::FloaterKey>> = open_windows
                .iter()
                .map(|(window, _source)| world.get::<Floater>(*window).and_then(Floater::key))
                .collect();
            assert!(keys.contains(&Some(&script_key(agent_script))));
            assert!(keys.contains(&Some(&script_key(task_script))));
            // The task key names the object as well as the item.
            assert!(
                script_key(task_script).as_str().contains('/'),
                "a task script must be keyed by its object and item"
            );
            Ok(())
        }

        /// **Re-opening a script that is already up never re-fetches it** — the
        /// unsaved-source guarantee.
        #[test]
        fn reopening_a_script_does_not_refetch_it() -> Result<(), TestError> {
            let (agent_script, _task) = scripts();
            let mut app = editor_app();
            open(&mut app, agent_script, 0xC3_00);
            assert_eq!(fetches(&app), 1, "the first open must fetch the source");

            open(&mut app, agent_script, 0xC3_00);
            assert_eq!(
                fetches(&app),
                0,
                "a re-open re-fetched the source, which would discard unsaved edits"
            );
            assert_eq!(windows(&mut app).len(), 1);
            Ok(())
        }

        /// Closing one script ends that window and leaves the other open.
        #[test]
        fn closing_one_script_leaves_the_other() -> Result<(), TestError> {
            let (agent_script, task_script) = scripts();
            let mut app = editor_app();
            open(&mut app, agent_script, 0xC3_00);
            open(&mut app, task_script, 0xE5_00);
            let target = windows(&mut app)
                .into_iter()
                .find_map(|(window, source)| (source == agent_script).then_some(window))
                .ok_or("the agent script has no window")?;

            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: target,
                    op: FloaterOp::Close,
                });
            app.update();

            let left = windows(&mut app);
            assert_eq!(left.len(), 1);
            assert_eq!(
                left.first().map(|(_window, source)| *source),
                Some(task_script)
            );
            Ok(())
        }
    }
}
