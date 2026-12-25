//! The **Money Tracker** (Firestorm's `money_tracker`): who paid the agent and
//! whom the agent paid this session, with the running totals.
//!
//! Every balance reply that reports a successful transaction
//! ([`tracked_payment`]) adds a row: the time (in SLT, as the reference's
//! `TimeHour` / `TimeMin` / `TimeSec` read), the other party (the payee of a
//! payment the agent made, the payer of one it received) and the amount, green
//! when received and red, negative, when paid; the line under the list sums
//! both. Payments are tracked while the window is open (or minimized), or
//! always when **Track when closed** (`FSAlwaysTrackPayments`) is ticked;
//! without it, closing the window clears it, as the reference's `onClose`
//! does. **Clear** clears it either way, and the rows' context menu copies the
//! selected rows as `time;name;amount` lines or deletes them (deleting a row
//! does not change the totals, as in the reference).
//!
//! # Where we depart from the reference, on purpose
//!
//! - **The newest row is last and the list is sorted by time only** until a
//!   column header is clicked; the reference sorts by a hidden date column the
//!   same way.
//!
//! Reference (Firestorm, read-only): `fsmoneytracker.{h,cpp}`,
//! `floater_fs_money_tracker.xml`, `menu_fs_moneytracker_list.xml`,
//! `process_money_balance_reply` (`llviewermessage.cpp`).

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AgentKey, GroupKey, MoneyBalance, OwnerKey, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_settings::SettingValue;
use sl_viewer_kit::slt::{current_slt, now_unix};
use sl_viewer_settings::ViewerSettings;
use sl_viewer_social::groups::GroupsModel;
use sl_viewer_ui_core::i18n::{TransArgs, Translated, Translator};
use sl_viewer_ui_core::skin::{SELECTED_CLASS, set_state_class, text_role};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column};
use sl_viewer_ui_core::ui_element::{ElementCx, UiAction};
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_core::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use sl_viewer_ui_core::virtual_list::{VirtualList, VirtualRow, layout_virtual_lists};
use sl_viewer_ui_widgets::floater::{Floater, FloaterCaps, FloaterSpec, spawn_floater};
use sl_viewer_ui_widgets::menu::{MenuCommand, MenuDef, MenuItemDef, OpenContextMenu};
use sl_viewer_ui_widgets::settings_binding::{SettingBinding, bound_checkbox};
use sl_viewer_ui_widgets::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use sl_viewer_ui_widgets::ui_table::{
    SpecimenTable, TableAlign, TableColumn, TableColumnKind, TableColumnWidth, TableRowCells,
    TableSelectionMode, TableSortDefault, TableSpec, TableState, order_by_sort_keys,
    register_table_settings, set_table_cell, spawn_specimen_table_rows, spawn_table,
    spawn_table_row,
};
use sl_viewer_world_api::AvatarState;

/// The Money Tracker window's stable id.
pub const MONEY_TRACKER_FLOATER_ID: &str = "money-tracker";

/// Whether payments are tracked while the window is closed (Firestorm's, off
/// by default).
pub const SETTING_ALWAYS_TRACK: &str = "FSAlwaysTrackPayments";

/// The settings section the tracker's settings are kept under.
const TRACKER_SECTION: &[&str] = &["money_tracker"];

/// The element the rows' context menu attributes its actions to.
const TRACKER_ELEMENT: &str = "money-tracker";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// One table row's height, in logical pixels.
const ROW_HEIGHT: f32 = 18.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The headers' colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A received amount (`MoneyTrackerIncrease`, the reference's green).
const INCREASE_COLOR: Color = Color::srgb(0.0, 0.8, 0.0);

/// A paid amount (`MoneyTrackerDecrease`, the reference's red).
const DECREASE_COLOR: Color = Color::srgb(0.9, 0.1, 0.1);

/// The rows' context menu (`menu_fs_moneytracker_list.xml`).
static TRACKER_MENU: MenuDef = MenuDef {
    label_key: "money-tracker-title",
    items: &[
        MenuItemDef::Command(MenuCommand::new("money-tracker-copy", "copy")),
        MenuItemDef::Command(MenuCommand::new("money-tracker-delete", "delete")),
    ],
};

// ---------------------------------------------------------------------------
// The record, pure
// ---------------------------------------------------------------------------

/// A payment the tracker records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackedPayment {
    /// The other party: the payee of a payment the agent made, the payer of
    /// one it received.
    pub other: OwnerKey,
    /// The amount, in L$.
    pub amount: u64,
    /// Whether the agent received it.
    pub incoming: bool,
}

/// The payment a balance reply reports, if any (`process_money_balance_reply`):
/// none for a failed transaction or a plain balance update, the payee when the
/// agent paid (`you_paid_someone`), the payer otherwise.
#[must_use]
pub fn tracked_payment(money: &MoneyBalance, me: AgentKey) -> Option<TrackedPayment> {
    let transaction = money.transaction.as_ref()?;
    if !money.success {
        return None;
    }
    let paid = transaction.source == OwnerKey::Agent(me);
    let other = if paid {
        transaction.dest
    } else {
        transaction.source
    };
    if other.uuid().is_nil() && (paid || transaction.dest.uuid().is_nil()) {
        // A pure balance update, or a fee to nobody.
        return None;
    }
    Some(TrackedPayment {
        other,
        amount: transaction.amount.0,
        incoming: !paid,
    })
}

/// One recorded row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackedRow {
    /// When it arrived, a Unix second.
    pub at: i64,
    /// What was paid.
    pub payment: TrackedPayment,
    /// The row's stable id, so a selection survives a re-sort.
    pub id: u64,
}

/// The session's tracked payments and their totals.
#[derive(Resource, Debug, Default)]
pub struct MoneyTrackerLog {
    /// The rows, oldest first.
    rows: Vec<TrackedRow>,
    /// The total paid since the last clear.
    paid: u64,
    /// The total received since the last clear.
    received: u64,
    /// The next row id.
    next_id: u64,
    /// Bumped on every change.
    revision: u64,
}

impl MoneyTrackerLog {
    /// Record `payment` at `at` (`addPayment`).
    pub fn add(&mut self, payment: TrackedPayment, at: i64) {
        self.rows.push(TrackedRow {
            at,
            payment,
            id: self.next_id,
        });
        self.next_id = self.next_id.wrapping_add(1);
        if payment.incoming {
            self.received = self.received.saturating_add(payment.amount);
        } else {
            self.paid = self.paid.saturating_add(payment.amount);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Forget every row and both totals (`clear`).
    pub fn clear(&mut self) {
        self.rows.clear();
        self.paid = 0;
        self.received = 0;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Delete the rows `ids` names; the totals stay, as the reference's
    /// `OP_DELETE` leaves them.
    pub fn delete(&mut self, ids: &[u64]) {
        self.rows.retain(|row| !ids.contains(&row.id));
        self.revision = self.revision.wrapping_add(1);
    }

    /// The rows, oldest first.
    #[must_use]
    pub fn rows(&self) -> &[TrackedRow] {
        &self.rows
    }

    /// The totals paid and received.
    #[must_use]
    pub const fn totals(&self) -> (u64, u64) {
        (self.paid, self.received)
    }

    /// The change counter.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }
}

/// A Unix second as the reference's `HH:MM:SS`, in SLT.
#[must_use]
pub fn clock_text(unix: i64) -> String {
    let slt = current_slt(unix);
    format!("{:02}:{:02}:{:02}", slt.hour, slt.minute, slt.second)
}

/// The amount cell: received positive, paid negative (`incoming ? amount :
/// -amount`).
#[must_use]
pub fn amount_text(payment: &TrackedPayment) -> String {
    if payment.incoming {
        payment.amount.to_string()
    } else {
        format!("-{}", payment.amount)
    }
}

/// The selected rows as the reference's Copy writes them: one
/// `time;name;amount` line each.
#[must_use]
pub fn copy_text(rows: &[(String, String, String)]) -> String {
    rows.iter()
        .map(|(time, name, amount)| format!("{time};{name};{amount}"))
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

/// Column index of the time.
const COL_TIME: usize = 0;
/// Column index of the name.
const COL_NAME: usize = 1;
/// Column index of the amount.
const COL_AMOUNT: usize = 2;

/// The payment list (`payment_list`): time, name, amount, oldest first.
static TRACKER_TABLE: TableSpec = TableSpec {
    element: "money-tracker",
    selection: TableSelectionMode::Multi,
    columns: &[
        TableColumn {
            header_key: "money-tracker-col-time",
            token: "time",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 56.0 },
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "money-tracker-col-name",
            token: "name",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Flex(1.0),
            align: TableAlign::Start,
            sortable: true,
        },
        TableColumn {
            header_key: "money-tracker-col-amount",
            token: "amount",
            kind: TableColumnKind::Text,
            width: TableColumnWidth::Fixed { default: 63.0 },
            align: TableAlign::End,
            sortable: true,
        },
    ],
    default_sort: &[TableSortDefault {
        column: COL_TIME,
        ascending: true,
    }],
    builtin_sort: true,
    row_height: ROW_HEIGHT,
    font_size: FONT_SIZE,
    header_color: DIM_LABEL_COLOR,
    cell_color: LABEL_COLOR,
    column_gap: 4.0,
    row_padding: 4.0,
    sort_setting: Some("MoneyTrackerSortOrder"),
    widths_setting: Some("MoneyTrackerColumnWidths"),
};

/// The rows as the table shows them, in its order.
#[derive(Resource, Debug, Default)]
struct TrackerView {
    /// The log revision, names revision and sort the view was built at.
    built: Option<(u64, u64, u64)>,
    /// The rows: id and the three cells.
    rows: Vec<ViewRow>,
}

/// One shown row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ViewRow {
    /// The log row's id.
    id: u64,
    /// When, for sorting.
    at: i64,
    /// The time cell.
    time: String,
    /// The name cell.
    name: String,
    /// The signed amount, for sorting.
    signed: i128,
    /// The amount cell.
    amount: String,
    /// Whether it was received.
    incoming: bool,
}

/// The window's controls.
#[derive(Resource, Debug, Clone, Copy)]
struct TrackerUi {
    /// The window root.
    root: Entity,
    /// The table root.
    table: Entity,
    /// Its scrolling viewport.
    viewport: Entity,
    /// The totals line.
    summary: Entity,
}

/// Which log row a pooled table row shows.
#[derive(Component, Debug, Clone, Copy)]
struct BoundRow(Option<u64>);

/// The Clear button.
#[derive(Component, Debug, Clone, Copy)]
struct ClearButton;

/// Registers the tracker, its record and its window.
#[derive(Debug, Clone, Copy, Default)]
pub struct MoneyTrackerPlugin;

impl Plugin for MoneyTrackerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MoneyTrackerLog>()
            .init_resource::<TrackerView>()
            .add_message::<OpenContextMenu>()
            .add_message::<UiAction>()
            .add_systems(
                Startup,
                (
                    register_tracker_table,
                    spawn_tracker_floater.after(UiScaffoldSystems::SpawnRoot),
                ),
            )
            .add_systems(
                Update,
                (
                    record_payments,
                    clear_on_close,
                    rebuild_tracker_view.before(layout_virtual_lists),
                    handle_tracker_actions,
                ),
            )
            .add_systems(
                Update,
                (populate_tracker_rows, bind_tracker_rows, draw_summary)
                    .chain()
                    .after(layout_virtual_lists),
            );
    }
}

/// Register the tracker's settings.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        TRACKER_SECTION,
        SETTING_ALWAYS_TRACK,
        SettingValue::Bool(false),
        "setting-desc-FSAlwaysTrackPayments",
    );
}

/// Register the table's sort / width persistence.
fn register_tracker_table(settings: Option<ResMut<ViewerSettings>>) {
    if let Some(mut settings) = settings {
        register_table_settings(&mut settings, TRACKER_SECTION, &TRACKER_TABLE);
    }
}

/// Whether payments are always tracked.
fn always_track(settings: Option<&ViewerSettings>) -> bool {
    settings.is_some_and(|settings| {
        settings
            .store()
            .get_bool(SETTING_ALWAYS_TRACK)
            .unwrap_or(false)
    })
}

/// Whether the window is open (a minimized one is still open).
fn tracker_open(floaters: &Query<(&Floater, &UiPanelShown)>) -> bool {
    floaters
        .iter()
        .any(|(floater, shown)| floater.id == MONEY_TRACKER_FLOATER_ID && shown.0)
}

/// Record each successful transaction a balance reply reports, while the
/// window is open or tracking is always on.
fn record_payments(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    settings: Option<Res<ViewerSettings>>,
    floaters: Query<(&Floater, &UiPanelShown)>,
    mut log: ResMut<MoneyTrackerLog>,
) {
    let Some(me) = identity.agent_id else {
        events.clear();
        return;
    };
    let tracking = always_track(settings.as_deref()) || tracker_open(&floaters);
    for event in events.read() {
        let SlSessionEvent::MoneyBalance(money) = &event.0 else {
            continue;
        };
        if tracking && let Some(payment) = tracked_payment(money, me) {
            log.add(payment, now_unix());
        }
    }
}

/// Clear the record when the window closes, unless tracking is always on.
fn clear_on_close(
    ui: Option<Res<TrackerUi>>,
    panels: Query<&UiPanelShown, Changed<UiPanelShown>>,
    settings: Option<Res<ViewerSettings>>,
    mut log: ResMut<MoneyTrackerLog>,
) {
    let Some(ui) = ui else {
        return;
    };
    if panels.get(ui.root).is_ok_and(|shown| !shown.0)
        && !always_track(settings.as_deref())
        && !log.rows().is_empty()
    {
        log.clear();
    }
}

/// What the view rebuild reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct TrackerSources<'w> {
    /// The record.
    log: Res<'w, MoneyTrackerLog>,
    /// Avatar names.
    avatars: Option<ResMut<'w, AvatarState>>,
    /// Group names.
    groups: Option<Res<'w, GroupsModel>>,
    /// The "loading" text.
    translator: Translator<'w>,
}

impl TrackerSources<'_> {
    /// The name shown for `other`, asking for it when it is not known.
    fn name_of(&mut self, other: OwnerKey) -> Option<String> {
        match other {
            OwnerKey::Agent(agent) => {
                let avatars = self.avatars.as_mut()?;
                let name = avatars.shown_name_of(agent).map(str::to_owned);
                if name.is_none() {
                    avatars.request_name(agent);
                }
                name
            }
            OwnerKey::Group(group) => self.group_name(group),
        }
    }

    /// A group's name, if known.
    fn group_name(&self, group: GroupKey) -> Option<String> {
        self.groups
            .as_ref()
            .and_then(|groups| groups.group_name(group))
            .map(str::to_owned)
    }
}

/// Rebuild the shown rows when the record, a name or the sort moved.
fn rebuild_tracker_view(
    mut sources: TrackerSources,
    mut view: ResMut<TrackerView>,
    ui: Option<Res<TrackerUi>>,
    tables: Query<&TableState>,
    mut lists: Query<&mut VirtualList>,
) {
    let Some(ui) = ui else {
        return;
    };
    let (sort_revision, keys) = tables
        .get(ui.table)
        .map(TableState::sort_stamp)
        .unwrap_or_default();
    let names = sources
        .avatars
        .as_ref()
        .map_or(0, |avatars| avatars.names_revision());
    let stamp = (sources.log.revision(), names, sort_revision);
    if view.built == Some(stamp) {
        return;
    }
    view.built = Some(stamp);
    let waiting = sources.translator.get("money-tracker-name-waiting");
    let tracked: Vec<TrackedRow> = sources.log.rows().to_vec();
    let mut rows: Vec<ViewRow> = tracked
        .iter()
        .map(|row| ViewRow {
            id: row.id,
            at: row.at,
            time: clock_text(row.at),
            name: sources
                .name_of(row.payment.other)
                .unwrap_or_else(|| waiting.clone()),
            signed: if row.payment.incoming {
                i128::from(row.payment.amount)
            } else {
                i128::from(row.payment.amount).saturating_neg()
            },
            amount: amount_text(&row.payment),
            incoming: row.payment.incoming,
        })
        .collect();
    order_by_sort_keys(
        &mut rows,
        &keys,
        |token, left, right| match *token {
            "name" => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
            "amount" => left.signed.cmp(&right.signed),
            _time => left.at.cmp(&right.at),
        },
        |left, right| left.id.cmp(&right.id),
    );
    view.rows = rows;
    if let Ok(mut list) = lists.get_mut(ui.viewport) {
        list.item_count = view.rows.len();
    }
}

/// Build the cells of each freshly-pooled row and attach the press observer.
fn populate_tracker_rows(
    mut commands: Commands,
    ui: Option<Res<TrackerUi>>,
    new_rows: Query<(Entity, &ChildOf), Added<VirtualRow>>,
) {
    let Some(ui) = ui else {
        return;
    };
    for (row_entity, child_of) in &new_rows {
        if child_of.parent() != ui.viewport {
            continue;
        }
        let _cells = spawn_table_row(&mut commands, row_entity, ui.table, &TRACKER_TABLE);
        commands
            .entity(row_entity)
            .insert(BoundRow(None))
            .observe(on_tracker_row_press);
    }
}

/// A secondary press on a row opens the Copy / Delete menu (the table's own
/// selection click handles the primary press).
fn on_tracker_row_press(
    press: On<PointerPress>,
    rows: Query<&BoundRow>,
    ui: Res<TrackerUi>,
    mut focus: ResMut<InputFocus>,
    mut menus: MessageWriter<OpenContextMenu>,
) {
    if press.button != PointerButton::Secondary
        || !matches!(rows.get(press.entity), Ok(BoundRow(Some(_))))
    {
        return;
    }
    focus.set(ui.viewport, FocusCause::Navigated);
    menus.write(OpenContextMenu {
        menu: &TRACKER_MENU,
        at: press.pointer.position,
        element: TRACKER_ELEMENT,
        conditions: Vec::new(),
    });
}

/// The cells one table row is painted into, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct TrackerCells<'w, 's> {
    /// The virtual rows and what each is currently bound to.
    rows: Query<
        'w,
        's,
        (
            Entity,
            Ref<'static, VirtualRow>,
            &'static ChildOf,
            &'static TableRowCells,
            &'static mut BoundRow,
        ),
    >,
    /// Each row's selection class (`Without<Text>`: disjoint from the cells').
    classes: Query<'w, 's, &'static mut ClassList, Without<Text>>,
    /// The cell texts.
    texts: Query<
        'w,
        's,
        (
            &'static mut Text,
            &'static mut TextColor,
            Option<&'static mut ClassList>,
        ),
    >,
}

/// Bind each pooled row to the record row it now presents.
fn bind_tracker_rows(
    view: Res<TrackerView>,
    ui: Option<Res<TrackerUi>>,
    tables: Query<Ref<TableState>>,
    mut cells: TrackerCells,
) {
    let Some(ui) = ui else {
        return;
    };
    let Ok(table) = tables.get(ui.table) else {
        return;
    };
    let refresh_all = view.is_changed() || table.is_changed();
    for (row_entity, row, child_of, row_cells, mut bound) in &mut cells.rows {
        if child_of.parent() != ui.viewport || (!refresh_all && !row.is_changed()) {
            continue;
        }
        let data = row.index.and_then(|index| view.rows.get(index));
        bound.0 = data.map(|data| data.id);
        let values: [(usize, String, Color); 3] = data.map_or_else(
            || {
                [
                    (COL_TIME, String::new(), LABEL_COLOR),
                    (COL_NAME, String::new(), LABEL_COLOR),
                    (COL_AMOUNT, String::new(), LABEL_COLOR),
                ]
            },
            |data| {
                [
                    (COL_TIME, data.time.clone(), LABEL_COLOR),
                    (COL_NAME, data.name.clone(), LABEL_COLOR),
                    (
                        COL_AMOUNT,
                        data.amount.clone(),
                        if data.incoming {
                            INCREASE_COLOR
                        } else {
                            DECREASE_COLOR
                        },
                    ),
                ]
            },
        );
        for (column, value, color) in values {
            if let Some(cell) = row_cells.cell(column) {
                set_table_cell(&mut cells.texts, cell, &value, color);
            }
        }
        if let (Some(index), Ok(mut classes)) = (row.index, cells.classes.get_mut(row_entity)) {
            set_state_class(
                &mut classes,
                SELECTED_CLASS,
                table.selected().contains(&index),
            );
        }
    }
}

/// Keep the totals line current.
fn draw_summary(
    log: Res<MoneyTrackerLog>,
    ui: Option<Res<TrackerUi>>,
    translator: Translator,
    mut texts: Query<&mut Text>,
    mut drawn: Local<Option<String>>,
) {
    let Some(ui) = ui else {
        return;
    };
    let (paid, received) = log.totals();
    let line = translator.format(
        "money-tracker-summary",
        &TransArgs::new()
            .int("paid", i64::try_from(paid).unwrap_or(i64::MAX))
            .int("received", i64::try_from(received).unwrap_or(i64::MAX)),
    );
    if drawn.as_ref() == Some(&line) {
        return;
    }
    if let Ok(mut text) = texts.get_mut(ui.summary) {
        line.clone_into(&mut text.0);
    }
    *drawn = Some(line);
}

/// The context menu's Copy and Delete, on the selected rows.
fn handle_tracker_actions(
    mut actions: MessageReader<UiAction>,
    ui: Option<Res<TrackerUi>>,
    view: Res<TrackerView>,
    mut tables: Query<&mut TableState>,
    mut log: ResMut<MoneyTrackerLog>,
    mut clipboard: Option<ResMut<Clipboard>>,
) {
    let Some(ui) = ui else {
        actions.clear();
        return;
    };
    for action in actions.read() {
        if action.element != TRACKER_ELEMENT {
            continue;
        }
        let Ok(mut table) = tables.get_mut(ui.table) else {
            continue;
        };
        let selected: Vec<&ViewRow> = table
            .selected()
            .iter()
            .filter_map(|index| view.rows.get(*index))
            .collect();
        match action.action {
            "copy" => {
                let lines: Vec<(String, String, String)> = selected
                    .iter()
                    .map(|row| (row.time.clone(), row.name.clone(), row.amount.clone()))
                    .collect();
                let text = copy_text(&lines);
                if !text.is_empty()
                    && let Some(clipboard) = clipboard.as_mut()
                    && let Err(error) = clipboard.set_text(text)
                {
                    warn!("money tracker: could not copy to the clipboard: {error}");
                }
            }
            "delete" => {
                let ids: Vec<u64> = selected.iter().map(|row| row.id).collect();
                table.clear_selection();
                log.delete(&ids);
            }
            _other => {}
        }
    }
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

/// The tracker's [`FloaterSpec`] (`floater_fs_money_tracker.xml`: 200 × 220,
/// at least 175 × 175, resizable).
#[must_use]
pub fn money_tracker_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: MONEY_TRACKER_FLOATER_ID,
        title: "Money Tracker".to_owned(),
        position: Vec2::new(360.0, 200.0),
        default_size: Some(Vec2::new(200.0, 220.0)),
        min_size: Some(Vec2::new(175.0, 175.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: the window and its content.
fn spawn_tracker_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, money_tracker_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("money-tracker-title"));
    let parts = spawn_tracker_content(&mut commands, handle.content, FONT_SIZE, true);
    commands.insert_resource(TrackerUi {
        root: handle.root,
        table: parts.table,
        viewport: parts.viewport,
        summary: parts.summary,
    });
}

/// The content's parts.
struct TrackerParts {
    /// The table root.
    table: Entity,
    /// Its viewport.
    viewport: Entity,
    /// The totals line.
    summary: Entity,
}

/// Build the content: the list over the totals, the Track when closed box and
/// Clear. Shared with the specimen; `translate` is false there.
fn spawn_tracker_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    translate: bool,
) -> TrackerParts {
    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                ..column(Val::Px(4.0))
            },
            Name::new("money-tracker-body"),
            ChildOf(parent),
        ))
        .id();
    let table = spawn_table(commands, body, &TRACKER_TABLE, font_size);
    commands.entity(table.viewport).insert(TabIndex(0));
    commands.entity(table.root).insert(Node {
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        ..column(Val::Px(0.0))
    });
    let summary = commands
        .spawn((
            Text::new(if translate {
                String::new()
            } else {
                "Paid: L$ 20 - Received: L$ 150".to_owned()
            }),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            Name::new("money-tracker-summary"),
            ChildOf(body),
        ))
        .id();
    let always = spawn_checkbox(
        commands,
        body,
        &CheckboxSpec {
            element: "money-tracker-always-track",
            label: if translate {
                "money-tracker-always-track".to_owned()
            } else {
                "Track when closed".to_owned()
            },
            tab_index: 1,
            font_size,
            translate_label: translate,
        },
    );
    commands
        .entity(always.checkbox)
        .insert(bound_checkbox(SettingBinding::global(SETTING_ALWAYS_TRACK)));
    let clear = ui_spawn::spawn_button(
        commands,
        body,
        ButtonSpec::bordered(
            if translate {
                UiLabel::key("money-tracker-clear")
            } else {
                UiLabel::Literal("Clear".to_owned())
            },
            "money-tracker-button:clear",
        )
        .kind(ButtonKind::Headless)
        .tab_index(2)
        .label_color(LABEL_COLOR)
        .font_size(font_size),
    );
    commands.entity(clear.button).insert(ClearButton).observe(
        |_activate: On<Activate>, log: Option<ResMut<MoneyTrackerLog>>| {
            // Absent only in the gallery, whose specimen tracks nothing.
            if let Some(mut log) = log {
                log.clear();
            } else {
                warn!("money tracker: no record to clear");
            }
        },
    );
    TrackerParts {
        table: table.root,
        viewport: table.viewport,
        summary,
    }
}

/// The tracker's specimen: a gift received, a payment made and a group's, in
/// the table's order.
pub fn spawn_money_tracker_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let parts = spawn_tracker_content(commands, parent, cx.font_size, false);
    let table = SpecimenTable {
        root: parts.table,
        viewport: parts.viewport,
    };
    let values: Vec<Vec<(String, Color)>> = [
        ("09:41:07", "Resident One", "150", INCREASE_COLOR),
        ("09:52:30", "Tip jar owner", "-20", DECREASE_COLOR),
        ("10:03:12", "Sample Group", "25", INCREASE_COLOR),
    ]
    .into_iter()
    .map(|(time, name, amount, color)| {
        vec![
            (time.to_owned(), LABEL_COLOR),
            (cx.text(name), LABEL_COLOR),
            (amount.to_owned(), color),
        ]
    })
    .collect();
    let _bound = spawn_specimen_table_rows(commands, table, &TRACKER_TABLE, &values);
    parent
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{LandArea, LindenAmount, MoneyTransaction, Uuid};

    /// The agent the tests are.
    fn me() -> AgentKey {
        AgentKey::from(Uuid::from_u128(1))
    }

    /// A balance reply reporting `source` paying `dest` `amount`.
    fn reply(source: OwnerKey, dest: OwnerKey, amount: u64, success: bool) -> MoneyBalance {
        MoneyBalance {
            agent_id: me(),
            transaction_id: Uuid::from_u128(9),
            success,
            balance: LindenAmount(100),
            square_meters_credit: LandArea(0),
            square_meters_committed: LandArea(0),
            description: String::new(),
            transaction: Some(MoneyTransaction {
                transaction_type: 5001,
                source,
                dest,
                amount: LindenAmount(amount),
                item_description: String::new(),
            }),
        }
    }

    /// The payee of a payment made, the payer of one received; nothing for a
    /// failure or a plain balance update.
    #[test]
    fn a_balance_reply_names_the_other_party() {
        let other = OwnerKey::Agent(AgentKey::from(Uuid::from_u128(2)));
        let group = OwnerKey::Group(GroupKey::from(Uuid::from_u128(3)));
        let mine = OwnerKey::Agent(me());
        assert_eq!(
            tracked_payment(&reply(mine, other, 20, true), me()),
            Some(TrackedPayment {
                other,
                amount: 20,
                incoming: false,
            })
        );
        assert_eq!(
            tracked_payment(&reply(other, mine, 150, true), me()),
            Some(TrackedPayment {
                other,
                amount: 150,
                incoming: true,
            })
        );
        assert_eq!(
            tracked_payment(&reply(mine, group, 5, true), me()),
            Some(TrackedPayment {
                other: group,
                amount: 5,
                incoming: false,
            })
        );
        assert_eq!(tracked_payment(&reply(mine, other, 20, false), me()), None);
        let nobody = OwnerKey::Agent(AgentKey::from(Uuid::nil()));
        assert_eq!(tracked_payment(&reply(nobody, nobody, 0, true), me()), None);
        let mut plain = reply(mine, other, 20, true);
        plain.transaction = None;
        assert_eq!(tracked_payment(&plain, me()), None);
    }

    /// The totals sum what was added; a delete keeps them, a clear zeroes
    /// them.
    #[test]
    fn the_totals_follow_the_reference() {
        let other = OwnerKey::Agent(AgentKey::from(Uuid::from_u128(2)));
        let mut log = MoneyTrackerLog::default();
        log.add(
            TrackedPayment {
                other,
                amount: 150,
                incoming: true,
            },
            10,
        );
        log.add(
            TrackedPayment {
                other,
                amount: 20,
                incoming: false,
            },
            20,
        );
        assert_eq!(log.totals(), (20, 150));
        let first = log.rows().first().map(|row| row.id);
        log.delete(&first.into_iter().collect::<Vec<_>>());
        assert_eq!(log.rows().len(), 1);
        assert_eq!(log.totals(), (20, 150));
        log.clear();
        assert_eq!(log.totals(), (0, 0));
        assert!(log.rows().is_empty());
    }

    /// The cells read as the reference's: SLT time, a signed amount, and Copy
    /// joins `time;name;amount` lines.
    #[test]
    fn the_rows_read_as_the_references() {
        // 2026-01-15 18:30:05 UTC is 10:30:05 PST.
        assert_eq!(clock_text(1_768_501_805), "10:30:05");
        let other = OwnerKey::Agent(AgentKey::from(Uuid::from_u128(2)));
        assert_eq!(
            amount_text(&TrackedPayment {
                other,
                amount: 7,
                incoming: false,
            }),
            "-7"
        );
        assert_eq!(
            copy_text(&[
                ("10:30:05".to_owned(), "A".to_owned(), "7".to_owned()),
                ("10:31:00".to_owned(), "B".to_owned(), "-2".to_owned()),
            ]),
            "10:30:05;A;7\n10:31:00;B;-2"
        );
    }
}
