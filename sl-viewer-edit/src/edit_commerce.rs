//! The Build floater's commerce and behaviour controls: the General tab's
//! **Click to:** combo, its **For Sale** block (the checkbox, the sale type,
//! the price and **Apply**) and **Show in search**, and the Object tab's
//! **Locked** checkbox — the reference's `llpanelpermissions` sale and search
//! controls and `llpanelobject`'s lock (`floater_tools.xml`).
//!
//! Like the rest of the parameter tabs ([`crate::edit_params`]) they show and
//! edit the primary selection. Each control writes a `CommerceInput`, which
//! `apply_commerce_inputs` turns into the wire edits through the pure
//! `sale_edits` and `click_action_edit`, so what a press sends is decided
//! where a unit test can read it.
//!
//! The reference's rules, which these follow:
//!
//! - Ticking **For Sale** only makes the sale type and the price editable and
//!   lights **Apply** (Firestorm's default, `FSCommitForSaleOnChange` off, the
//!   fix for STORM-1453: a sale never starts on a stray click); a changed sale
//!   type waits for Apply too. Unticking takes the object off sale at once, and
//!   committing a price while the box is ticked applies everything. The
//!   pending choice is a `SaleDraft`, which the controls show until it is
//!   applied or the selection moves on.
//! - Putting an object up for sale whose click action is Touch makes it Buy,
//!   and taking it off sale makes a Buy action Touch again — only on an object
//!   the agent may modify (Firestorm's FIRE-5273), and never over any other
//!   action (`setAllSaleInfo`).
//! - A Buy click action on an object not for sale is refused with
//!   `CantSetBuyObject`, and a Pay action on an object without a `money()`
//!   handler is set but warned about with `ClickActionNotPayable`
//!   (`onCommitClickAction`).
//! - The sale and the search flag are the owner's (or a group member's with
//!   the *Set group owned object for sale* power); the sale also needs the
//!   owner mask's transfer bit and an object the agent may transfer, though an
//!   old object for sale that cannot be sold may still be taken off sale. The
//!   click action wants modify. Neither applies to an attachment's sale.
//! - **Locked** is the owner mask without move (and modify): it is only the
//!   owner's to set, and is sent as the reference sends it,
//!   `ObjectPermissions` on the owner mask, clearing or setting move and
//!   modify together. OpenSim leaves an owner's own mask alone whatever is
//!   sent (`book/src/gridspec/building.md` § Editing).
//!
//! Second Life answers a click action and the search flag with a full
//! `ObjectUpdate`; OpenSim stores each and tells nobody, so both are echoed
//! locally the moment they are sent. A sale and a lock are echoed onto the
//! selection's record and the record asked for again, as the permission
//! checkboxes are, so the grid's answer replaces the echo.

use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::{EditableText, FontCx, LayoutCx};
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::{Activate, ValueChange};
use sl_client_bevy::{
    AgentKey, ClickAction, Command, GroupKey, LindenAmount, OwnerKey, PermissionField, Permissions,
    SaleType, ScopedObjectId, SlCommand, SlIdentity, group_powers, pcode, prim_flags,
};
use sl_viewer_kit::grid_currency::GridCurrency;
use sl_viewer_notifications::ShowNotification;
use sl_viewer_ui_core::skin_palette::SkinPalette;

use crate::edit_tool::VALUE_CLASS;
use crate::social::GroupsModel;
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_combo::{ComboChanged, ComboSelection, ComboSpec, spawn_combo};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::ui_spinner::{FieldCommits, SpinStep, SpinnerSpec, spawn_spinner};
use crate::ui_text::set_editor_text;
use crate::ui_text_input::{TextInputKind, TextInputSpec, TextInputValue};
use crate::world_api::{EditToolState, FLAGS_OBJECT_TRANSFER, ObjectState, SelectionSet};

/// The highest price the reference's spinner takes (`Edit Cost`'s `max_val`).
const MAX_PRICE: u64 = 999_999_999;

/// [`MAX_PRICE`] as the price spinner's ceiling.
const MAX_PRICE_STEP: f64 = 999_999_999.0;

/// The click actions the combo offers, in the reference's order, with their
/// Fluent keys. *Play* and *Open media* are not offered, and an object set to
/// one shows as Touch, as the reference's `click_action_to_string_value` does.
const CLICK_ACTIONS: [(ClickAction, &str); 8] = [
    (ClickAction::Touch, "build-click-touch"),
    (ClickAction::Sit, "build-click-sit"),
    (ClickAction::Buy, "build-click-buy"),
    (ClickAction::Pay, "build-click-pay"),
    (ClickAction::Open, "build-click-open"),
    (ClickAction::Zoom, "build-click-zoom"),
    (ClickAction::Ignore, "build-click-ignore"),
    (ClickAction::Disabled, "build-click-none"),
];

/// The sale types the combo offers, in the reference's order.
const SALE_TYPES: [(SaleType, &str); 3] = [
    (SaleType::Copy, "build-sale-copy"),
    (SaleType::Contents, "build-sale-contents"),
    (SaleType::Original, "build-sale-original"),
];

/// The combo index showing `action`: Touch for an action the combo does not
/// offer.
fn click_action_index(action: ClickAction) -> usize {
    CLICK_ACTIONS
        .iter()
        .position(|(entry, _key)| *entry == action)
        .unwrap_or(0)
}

/// The combo index showing `sale`: Copy for "not for sale", the reference's
/// safest default.
fn sale_type_index(sale: SaleType) -> usize {
    SALE_TYPES
        .iter()
        .position(|(entry, _key)| *entry == sale)
        .unwrap_or(0)
}

/// A checkbox among the commerce controls.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum CommerceToggle {
    /// **For Sale**.
    ForSale,
    /// **Show in search** (`FLAGS_INCLUDE_IN_SEARCH`).
    IncludeInSearch,
    /// **Locked** (the owner mask without move).
    Locked,
}

/// A combo among the commerce controls.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum CommerceCombo {
    /// The sale type ([`SALE_TYPES`]).
    SaleType,
    /// The click action ([`CLICK_ACTIONS`]).
    ClickAction,
}

/// Marks the price field, with the text it last showed, so a blur commits
/// only an edit (as [`crate::edit_params`]'s fields do).
#[derive(Component, Debug, Default)]
struct SalePriceField {
    /// What the sync last wrote, or a commit left.
    shown: String,
}

/// Marks the text after the price field that names the grid's currency.
#[derive(Component, Debug, Clone, Copy)]
struct PriceCurrency;

/// What must hold for a commerce control to be live. A control gated off
/// stays visible, greyed, as the rest of the floater's are.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum CommerceGate {
    /// The For Sale checkbox.
    ForSale,
    /// The sale type combo.
    SaleType,
    /// The price field.
    Price,
    /// The Apply button: a pending sale.
    Apply,
    /// Show in search.
    Search,
    /// The click action combo.
    ClickAction,
    /// Locked.
    Lock,
}

/// What one commerce control asked for, read by [`apply_commerce_inputs`].
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
enum CommerceInput {
    /// For Sale was ticked (`true`) or cleared.
    ForSale(bool),
    /// The sale type combo picked this entry of [`SALE_TYPES`].
    SaleType(usize),
    /// A price was committed (`None`: the field held nothing parsable).
    Price(Option<u64>),
    /// Apply was pressed.
    Apply,
    /// Show in search was ticked or cleared.
    Search(bool),
    /// The click action combo picked this entry of [`CLICK_ACTIONS`].
    ClickAction(usize),
    /// Locked was ticked or cleared.
    Locked(bool),
}

/// A sale chosen but not yet applied: For Sale ticked, a sale type picked, or
/// a price typed while the box was clear. Kept for one object; a selection
/// that moves on drops it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SaleDraft {
    /// The object it was chosen for.
    scoped: ScopedObjectId,
    /// Whether For Sale is ticked.
    for_sale: bool,
    /// The sale type (never [`SaleType::NotForSale`]).
    sale_type: SaleType,
    /// The price, in the grid's currency.
    price: u64,
}

/// The pending [`SaleDraft`], if any.
#[derive(Resource, Debug, Default)]
struct PendingSale(Option<SaleDraft>);

/// The facts about the primary selection the commerce controls show and gate
/// on, read by [`commerce_facts`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one object, each read by its own reference rule"
)]
struct CommerceFacts {
    /// The primary selection.
    scoped: ScopedObjectId,
    /// The object's record, once the properties reply landed.
    record: Option<CommerceRecord>,
    /// Whether the agent may modify it.
    can_modify: bool,
    /// Whether the agent may transfer it (the agent-relative flag).
    can_transfer: bool,
    /// Its `PrimFlags` bits.
    update_flags: u32,
    /// Its click action.
    click_action: ClickAction,
    /// Whether it is a volume prim (`LL_PCODE_VOLUME`): only those take a
    /// click action or the search flag.
    volume: bool,
    /// Whether it is worn.
    attachment: bool,
    /// Whether it, or its parent, has a `money()` handler (`FLAGS_TAKES_MONEY`).
    takes_money: bool,
}

/// What the object's record says, for the sale and the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommerceRecord {
    /// Whether the agent owns it.
    self_owned: bool,
    /// Whether the agent may change its sale and search flag: its owner, or a
    /// member of the group that owns it with the set-for-sale power (the
    /// reference's `has_change_sale_ability`).
    may_set_sale: bool,
    /// The owner mask.
    owner_mask: Permissions,
    /// How it is sold.
    sale_type: SaleType,
    /// Its price, while it is for sale.
    sale_price: Option<u64>,
}

impl CommerceRecord {
    /// Whether it is for sale.
    fn for_sale(&self) -> bool {
        self.sale_type != SaleType::NotForSale
    }
}

/// What the commerce controls show, worked out by [`commerce_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct CommerceView {
    /// For Sale ticked.
    for_sale: bool,
    /// The sale type combo's entry.
    sale_type: usize,
    /// The price field's text (empty with nothing selected).
    price: String,
    /// The click action combo's entry.
    click_action: usize,
    /// Show in search ticked.
    include_in_search: bool,
    /// Locked ticked.
    locked: bool,
    /// Which gates are open.
    enabled: CommerceGates,
}

/// Which of the controls are live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per control, each a reference getState rule of its own"
)]
struct CommerceGates {
    /// For Sale.
    for_sale: bool,
    /// The sale type.
    sale_type: bool,
    /// The price.
    price: bool,
    /// Apply.
    apply: bool,
    /// Show in search.
    search: bool,
    /// The click action.
    click_action: bool,
    /// Locked.
    lock: bool,
}

impl CommerceGates {
    /// Whether `gate` is open.
    const fn open(&self, gate: CommerceGate) -> bool {
        match gate {
            CommerceGate::ForSale => self.for_sale,
            CommerceGate::SaleType => self.sale_type,
            CommerceGate::Price => self.price,
            CommerceGate::Apply => self.apply,
            CommerceGate::Search => self.search,
            CommerceGate::ClickAction => self.click_action,
            CommerceGate::Lock => self.lock,
        }
    }
}

/// The sale the controls show for `facts`: the draft for this object if one
/// is pending, else the object's own — `(for sale, sale type, price)`, the
/// sale type never "not for sale".
fn shown_sale(facts: &CommerceFacts, draft: Option<&SaleDraft>) -> (bool, SaleType, u64) {
    if let Some(draft) = draft.filter(|draft| draft.scoped == facts.scoped) {
        return (draft.for_sale, draft.sale_type, draft.price);
    }
    facts.record.map_or((false, SaleType::Copy, 0), |record| {
        let sale_type = if record.for_sale() {
            record.sale_type
        } else {
            SaleType::Copy
        };
        (record.for_sale(), sale_type, record.sale_price.unwrap_or(0))
    })
}

/// What the controls show for the primary selection `facts` (`None`: nothing
/// selected) with `draft` pending — the reference's `getState` rules.
fn commerce_view(facts: Option<&CommerceFacts>, draft: Option<&SaleDraft>) -> CommerceView {
    let Some(facts) = facts else {
        return CommerceView {
            for_sale: false,
            sale_type: 0,
            price: String::new(),
            click_action: 0,
            include_in_search: false,
            locked: false,
            enabled: CommerceGates::default(),
        };
    };
    let (for_sale, sale_type, price) = shown_sale(facts, draft);
    let record = facts.record;
    let may_set_sale = record.is_some_and(|record| record.may_set_sale);
    let owner_transfers =
        record.is_some_and(|record| record.owner_mask.contains(Permissions::TRANSFER));
    let already_for_sale = record.is_some_and(|record| record.for_sale());
    let can_sell = owner_transfers && facts.can_transfer;
    let sale_open = may_set_sale && !facts.attachment;
    let pending = draft.is_some_and(|draft| draft.scoped == facts.scoped);
    CommerceView {
        for_sale,
        sale_type: sale_type_index(sale_type),
        price: price.to_string(),
        click_action: click_action_index(facts.click_action),
        include_in_search: facts.update_flags & prim_flags::INCLUDE_IN_SEARCH != 0,
        locked: record.is_some_and(|record| !record.owner_mask.contains(Permissions::MOVE)),
        enabled: CommerceGates {
            // An old object for sale that can no longer be sold may still be
            // taken off sale (the reference's "HACK" in `getState`).
            for_sale: sale_open && (can_sell || already_for_sale),
            sale_type: sale_open && can_sell && for_sale,
            price: sale_open && can_sell,
            apply: sale_open && pending,
            search: may_set_sale && facts.volume,
            click_action: facts.can_modify && facts.volume,
            lock: record.is_some_and(|record| record.self_owned),
        },
    }
}

/// Read the commerce facts of the primary selection, or `None` with nothing
/// selected or the object not tracked.
fn commerce_facts(
    selection: &SelectionSet,
    objects: &ObjectState,
    agent: Option<AgentKey>,
    groups: &GroupsModel,
) -> Option<CommerceFacts> {
    let primary = selection.primary()?;
    let scoped = primary.scoped;
    let data = objects.edit_data(&scoped)?;
    let agent_flags = objects.agent_flags(&scoped).unwrap_or(data.update_flags);
    let parent_takes_money = objects
        .linkset_root_of(&scoped)
        .filter(|root| *root != scoped)
        .and_then(|root| objects.edit_data(&root))
        .is_some_and(|root| root.update_flags & prim_flags::TAKES_MONEY != 0);
    let record = primary.properties.as_deref().map(|properties| {
        let self_owned = agent.is_some_and(|agent| properties.owner == OwnerKey::Agent(agent));
        let group_may_sell =
            |group: GroupKey| groups.has_power(group, group_powers::OBJECT_SET_SALE);
        let may_set_sale = self_owned
            || matches!(properties.owner, OwnerKey::Group(group) if group_may_sell(group));
        CommerceRecord {
            self_owned,
            may_set_sale,
            owner_mask: properties.permissions.owner,
            sale_type: SaleType::from_code(properties.sale_type),
            sale_price: properties.sale_price.as_ref().map(|price| price.0),
        }
    });
    Some(CommerceFacts {
        scoped,
        record,
        can_modify: objects.agent_can_modify(&scoped),
        can_transfer: agent_flags & FLAGS_OBJECT_TRANSFER != 0,
        update_flags: data.update_flags,
        click_action: ClickAction::from_code(data.click_action),
        volume: data.pcode == pcode::PRIMITIVE,
        attachment: objects.attachment_point_of(scoped).is_some(),
        takes_money: data.update_flags & prim_flags::TAKES_MONEY != 0 || parent_takes_money,
    })
}

/// The wire edits that putting `facts`' object on the sale `(for_sale,
/// sale_type, price)` makes (`setAllSaleInfo`): the sale itself, and the
/// click action the sale changes — Touch to Buy when it goes on sale, Buy to
/// Touch when it comes off, on an object the agent may modify, and only when
/// the sale's state changes.
fn sale_edits(
    facts: &CommerceFacts,
    for_sale: bool,
    sale_type: SaleType,
    price: u64,
) -> Vec<Command> {
    let sale_type = if for_sale {
        sale_type
    } else {
        SaleType::NotForSale
    };
    let mut edits = vec![Command::SetObjectForSale {
        local_id: facts.scoped,
        sale_type,
        sale_price: for_sale.then_some(LindenAmount(price)),
    }];
    let was_for_sale = facts.record.is_some_and(|record| record.for_sale());
    let default_action = matches!(facts.click_action, ClickAction::Touch | ClickAction::Buy);
    if facts.can_modify && default_action && was_for_sale != for_sale {
        let action = if for_sale {
            ClickAction::Buy
        } else {
            ClickAction::Touch
        };
        if action != facts.click_action {
            edits.push(Command::SetObjectClickAction {
                local_id: facts.scoped,
                action,
            });
        }
    }
    edits
}

/// What picking a click action does (`onCommitClickAction`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClickActionEdit {
    /// Refused: Buy on an object not for sale (`CantSetBuyObject`).
    Refused,
    /// Sent, with a warning: Pay on an object nothing pays
    /// (`ClickActionNotPayable`).
    Warned(ClickAction),
    /// Sent.
    Set(ClickAction),
}

/// What picking `action` for `facts`' object does.
fn click_action_edit(facts: &CommerceFacts, action: ClickAction) -> ClickActionEdit {
    match action {
        ClickAction::Buy if !facts.record.is_some_and(|record| record.for_sale()) => {
            ClickActionEdit::Refused
        }
        ClickAction::Pay if !facts.takes_money => ClickActionEdit::Warned(action),
        _other => ClickActionEdit::Set(action),
    }
}

/// The plugin wiring the commerce controls: the pending sale, the input
/// message, the sync and the input handler.
#[derive(Debug, Clone, Copy, Default)]
pub struct EditCommercePlugin;

impl Plugin for EditCommercePlugin {
    /// Register the pending sale, the input message, and the systems.
    fn build(&self, app: &mut App) {
        app.init_resource::<PendingSale>()
            .init_resource::<ShownCommerce>()
            .add_message::<CommerceInput>()
            .add_message::<ComboChanged>()
            .add_message::<ShowNotification>()
            .add_systems(
                Update,
                (
                    read_commerce_combos,
                    commit_sale_price,
                    apply_commerce_inputs,
                    sync_commerce_widgets,
                )
                    .chain()
                    .run_if(crate::edit_tool::edit_tool_active_or_settling),
            );
    }
}

/// Spawn one commerce checkbox, writing its input on a change.
fn spawn_commerce_toggle(
    commands: &mut Commands,
    parent: Entity,
    toggle: CommerceToggle,
    gate: CommerceGate,
    label_key: &'static str,
    tab_index: &mut i32,
    font_size: f32,
) {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index: index,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert((toggle, gate))
        .observe(
            move |change: On<ValueChange<bool>>, inputs: Option<MessageWriter<CommerceInput>>| {
                // Absent only in the gallery, whose specimen edits nothing.
                let Some(mut inputs) = inputs else {
                    return;
                };
                inputs.write(match toggle {
                    CommerceToggle::ForSale => CommerceInput::ForSale(change.value),
                    CommerceToggle::IncludeInSearch => CommerceInput::Search(change.value),
                    CommerceToggle::Locked => CommerceInput::Locked(change.value),
                });
            },
        );
}

/// Spawn one commerce combo with its entries' keys.
fn spawn_commerce_combo(
    commands: &mut Commands,
    parent: Entity,
    combo: CommerceCombo,
    tab_index: &mut i32,
    font_size: f32,
) {
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let (element, gate, labels): (&'static str, CommerceGate, Vec<String>) = match combo {
        CommerceCombo::SaleType => (
            "build-sale-type",
            CommerceGate::SaleType,
            SALE_TYPES
                .iter()
                .map(|(_sale, key)| (*key).to_owned())
                .collect(),
        ),
        CommerceCombo::ClickAction => (
            "build-click-action",
            CommerceGate::ClickAction,
            CLICK_ACTIONS
                .iter()
                .map(|(_action, key)| (*key).to_owned())
                .collect(),
        ),
    };
    let anchor = spawn_combo(
        commands,
        parent,
        &ComboSpec {
            element,
            labels: &labels,
            active: 0,
            tab_index: index,
            font_size,
            translate_labels: true,
        },
    );
    commands.entity(anchor).insert((combo, gate));
}

/// Spawn the General tab's commerce rows into `general`: the click action, the
/// For Sale block and Show in search, below the permissions.
pub(crate) fn spawn_general_commerce(
    commands: &mut Commands,
    general: Entity,
    tab_index: &mut i32,
    font_size: f32,
) {
    let click_row = crate::edit_params::spawn_param_row(
        commands,
        general,
        "build-click-action-label",
        font_size,
    );
    spawn_commerce_combo(
        commands,
        click_row,
        CommerceCombo::ClickAction,
        tab_index,
        font_size,
    );

    // For Sale and its type on one line, the price and Apply on the next.
    let sale_row = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                ..crate::ui::row(Val::Px(8.0))
            },
            ChildOf(general),
        ))
        .id();
    spawn_commerce_toggle(
        commands,
        sale_row,
        CommerceToggle::ForSale,
        CommerceGate::ForSale,
        "build-for-sale",
        tab_index,
        font_size,
    );
    spawn_commerce_combo(
        commands,
        sale_row,
        CommerceCombo::SaleType,
        tab_index,
        font_size,
    );

    let price_row =
        crate::edit_params::spawn_param_row(commands, general, "build-sale-price-label", font_size);
    let index = *tab_index;
    *tab_index = tab_index.saturating_add(1);
    let price = spawn_spinner(
        commands,
        price_row,
        &SpinnerSpec {
            input: TextInputSpec {
                font_size,
                width_glyphs: 9.0,
                tab_index: index,
                ..TextInputSpec::new("build-sale-price", TextInputKind::NonNegativeInteger)
            },
            step: SpinStep::new(1.0, 0.0, MAX_PRICE_STEP, 0),
        },
    )
    .field;
    commands
        .entity(price)
        .insert((SalePriceField::default(), CommerceGate::Price));
    commands.spawn((
        Text::new("L$"),
        UiFont::Sans.at(font_size),
        // The colour `.sk-build-value` paints — see [`VALUE_CLASS`].
        TextColor(SkinPalette::FALLBACK.text_primary),
        bevy_flair::style::components::ClassList::new_with_classes([VALUE_CLASS]),
        PriceCurrency,
        ChildOf(price_row),
    ));
    let apply = ui_spawn::spawn_button(
        commands,
        price_row,
        ButtonSpec::bordered(UiLabel::key("build-sale-apply"), "build-sale-apply")
            .kind(ButtonKind::Headless)
            .tab_from(tab_index)
            .padding(10.0, 2.0)
            .colors(
                Color::srgba(0.18, 0.18, 0.2, 1.0),
                Color::srgba(0.4, 0.4, 0.45, 1.0),
            )
            .label_color(Color::WHITE)
            .font_size(font_size)
            .label_class(VALUE_CLASS),
    )
    .button;
    commands.entity(apply).insert(CommerceGate::Apply).observe(
        |_activate: On<Activate>, inputs: Option<MessageWriter<CommerceInput>>| {
            if let Some(mut inputs) = inputs {
                inputs.write(CommerceInput::Apply);
            }
        },
    );

    spawn_commerce_toggle(
        commands,
        general,
        CommerceToggle::IncludeInSearch,
        CommerceGate::Search,
        "build-include-in-search",
        tab_index,
        font_size,
    );
}

/// Spawn the Object tab's Locked checkbox into `flags_row`, beside the
/// physics flags as the reference has it.
pub(crate) fn spawn_object_lock(
    commands: &mut Commands,
    flags_row: Entity,
    tab_index: &mut i32,
    font_size: f32,
) {
    spawn_commerce_toggle(
        commands,
        flags_row,
        CommerceToggle::Locked,
        CommerceGate::Lock,
        "build-flag-locked",
        tab_index,
        font_size,
    );
}

/// Turn a pick in a commerce combo into its input.
fn read_commerce_combos(
    mut changes: MessageReader<ComboChanged>,
    combos: Query<&CommerceCombo>,
    mut inputs: MessageWriter<CommerceInput>,
) {
    for change in changes.read() {
        let Ok(combo) = combos.get(change.combo) else {
            continue;
        };
        inputs.write(match combo {
            CommerceCombo::SaleType => CommerceInput::SaleType(change.active),
            CommerceCombo::ClickAction => CommerceInput::ClickAction(change.active),
        });
    }
}

/// Turn a committed price (`Enter`, a step, or a blur after an edit) into its
/// input.
fn commit_sale_price(
    mut commits: FieldCommits,
    mut fields: Query<(&EditableText, &mut SalePriceField)>,
    mut inputs: MessageWriter<CommerceInput>,
) {
    for commit in commits.take(|entity| fields.contains(entity)) {
        let Ok((editor, mut field)) = fields.get_mut(commit.field) else {
            continue;
        };
        let text = commit.text(editor);
        if !commit.is_explicit() && field.shown == text {
            continue;
        }
        text.clone_into(&mut field.shown);
        let price = match TextInputKind::NonNegativeInteger.parse(text.trim()) {
            Some(TextInputValue::Unsigned(price)) => Some(price.min(MAX_PRICE)),
            _unparsable => None,
        };
        inputs.write(CommerceInput::Price(price));
    }
}

/// The state [`apply_commerce_inputs`] reads and edits, bundled.
#[derive(bevy::ecs::system::SystemParam)]
struct CommerceEdit<'w> {
    /// The selection, whose primary record takes the sale and lock echoes.
    selection: ResMut<'w, SelectionSet>,
    /// The objects, which take the click action and search flag echoes.
    objects: ResMut<'w, ObjectState>,
    /// Who we are, for whether we own the object.
    identity: Option<Res<'w, SlIdentity>>,
    /// The group powers, for a group-owned object's sale.
    groups: Res<'w, GroupsModel>,
    /// The sale chosen and not yet applied.
    pending: ResMut<'w, PendingSale>,
    /// What the controls last drew, cleared so a refused tick or pick is put
    /// back.
    shown: ResMut<'w, ShownCommerce>,
    /// Where the edits go.
    commands: MessageWriter<'w, SlCommand>,
    /// Where the refusals and warnings go.
    notify: MessageWriter<'w, ShowNotification>,
}

impl CommerceEdit<'_> {
    /// The primary selection's facts now.
    fn facts(&self) -> Option<CommerceFacts> {
        commerce_facts(
            &self.selection,
            &self.objects,
            self.identity
                .as_deref()
                .and_then(|identity| identity.agent_id),
            &self.groups,
        )
    }

    /// Send `edits`, echo them locally, and ask for the record again when one
    /// of them changed it.
    fn send(&mut self, scoped: ScopedObjectId, edits: Vec<Command>) {
        let mut record_changed = false;
        for edit in &edits {
            match edit {
                Command::SetObjectForSale {
                    sale_type,
                    sale_price,
                    ..
                } => {
                    if let Some(properties) = self.selection.primary_properties_mut() {
                        properties.sale_type = sale_type.to_code();
                        properties.sale_price.clone_from(sale_price);
                    }
                    record_changed = true;
                }
                Command::SetObjectPermissions {
                    field: PermissionField::Owner,
                    set,
                    mask,
                    ..
                } => {
                    if let Some(properties) = self.selection.primary_properties_mut() {
                        let owner = &mut properties.permissions.owner;
                        *owner = if *set {
                            owner.union(*mask)
                        } else {
                            owner.difference(*mask)
                        };
                    }
                    record_changed = true;
                }
                Command::SetObjectClickAction { action, .. } => {
                    self.objects
                        .apply_local_click_action_edit(&scoped, action.to_code());
                }
                Command::SetObjectIncludeInSearch { include, .. } => {
                    self.objects.apply_local_flag_edit(
                        &scoped,
                        prim_flags::INCLUDE_IN_SEARCH,
                        *include,
                    );
                }
                _other => {}
            }
        }
        for edit in edits {
            self.commands.write(SlCommand(edit));
        }
        if record_changed {
            self.commands
                .write(SlCommand(Command::RequestObjectProperties {
                    local_ids: vec![scoped],
                }));
        }
    }

    /// Apply the sale `(for_sale, sale_type, price)` to `facts`' object and
    /// drop the draft.
    fn apply_sale(
        &mut self,
        facts: &CommerceFacts,
        for_sale: bool,
        sale_type: SaleType,
        price: u64,
    ) {
        self.pending.0 = None;
        let edits = sale_edits(facts, for_sale, sale_type, price);
        self.send(facts.scoped, edits);
    }
}

/// Carry out what the commerce controls asked for, on the primary selection.
/// Every input is checked against the gates the controls show, so a press
/// that raced a selection change does nothing.
fn apply_commerce_inputs(mut inputs: MessageReader<CommerceInput>, mut edit: CommerceEdit) {
    for &input in inputs.read() {
        // A checkbox moves its own tick and a combo its own entry; whatever
        // comes of the input, the next sync draws what is so.
        edit.shown.view = None;
        let Some(facts) = edit.facts() else {
            continue;
        };
        let draft = edit.pending.0.filter(|draft| draft.scoped == facts.scoped);
        let view = commerce_view(Some(&facts), draft.as_ref());
        let (for_sale, sale_type, price) = shown_sale(&facts, draft.as_ref());
        match input {
            CommerceInput::ForSale(ticked) => {
                if !view.enabled.for_sale {
                    continue;
                }
                if ticked {
                    // Only the type and the price open up; Apply starts it.
                    edit.pending.0 = Some(SaleDraft {
                        scoped: facts.scoped,
                        for_sale: true,
                        sale_type,
                        price,
                    });
                } else {
                    edit.apply_sale(&facts, false, sale_type, price);
                }
            }
            CommerceInput::SaleType(index) => {
                let Some(&(picked, _key)) = SALE_TYPES.get(index) else {
                    continue;
                };
                if !view.enabled.sale_type {
                    continue;
                }
                edit.pending.0 = Some(SaleDraft {
                    scoped: facts.scoped,
                    for_sale,
                    sale_type: picked,
                    price,
                });
            }
            CommerceInput::Price(typed) => {
                if !view.enabled.price {
                    continue;
                }
                // Something unparsable is put back to what was shown.
                let Some(typed) = typed else {
                    continue;
                };
                if for_sale {
                    edit.apply_sale(&facts, true, sale_type, typed);
                } else {
                    edit.pending.0 = Some(SaleDraft {
                        scoped: facts.scoped,
                        for_sale,
                        sale_type,
                        price: typed,
                    });
                }
            }
            CommerceInput::Apply => {
                if view.enabled.apply {
                    edit.apply_sale(&facts, for_sale, sale_type, price);
                }
            }
            CommerceInput::Search(include) => {
                if !view.enabled.search {
                    continue;
                }
                edit.send(
                    facts.scoped,
                    vec![Command::SetObjectIncludeInSearch {
                        local_id: facts.scoped,
                        include,
                    }],
                );
            }
            CommerceInput::ClickAction(index) => {
                let Some(&(picked, _key)) = CLICK_ACTIONS.get(index) else {
                    continue;
                };
                if !view.enabled.click_action || picked == facts.click_action {
                    continue;
                }
                let action = match click_action_edit(&facts, picked) {
                    ClickActionEdit::Refused => {
                        edit.notify.write(ShowNotification::new("CantSetBuyObject"));
                        continue;
                    }
                    ClickActionEdit::Warned(action) => {
                        edit.notify
                            .write(ShowNotification::new("ClickActionNotPayable"));
                        action
                    }
                    ClickActionEdit::Set(action) => action,
                };
                edit.send(
                    facts.scoped,
                    vec![Command::SetObjectClickAction {
                        local_id: facts.scoped,
                        action,
                    }],
                );
            }
            CommerceInput::Locked(locked) => {
                if !view.enabled.lock {
                    continue;
                }
                edit.send(
                    facts.scoped,
                    vec![Command::SetObjectPermissions {
                        local_ids: vec![facts.scoped],
                        field: PermissionField::Owner,
                        set: !locked,
                        mask: Permissions::MOVE | Permissions::MODIFY,
                    }],
                );
            }
        }
    }
}

/// What the commerce controls last drew, so the sync rewrites only on a
/// change.
#[derive(Resource, Debug, Default)]
struct ShownCommerce {
    /// The last view drawn, or `None` before the first.
    view: Option<CommerceView>,
    /// The currency symbol it was drawn with.
    symbol: String,
}

/// The widgets [`sync_commerce_widgets`] rewrites, bundled.
#[derive(bevy::ecs::system::SystemParam)]
struct CommerceWidgets<'w, 's> {
    /// The checkboxes.
    toggles: Query<'w, 's, (Entity, &'static CommerceToggle, Has<Checked>)>,
    /// The combos.
    combos: Query<'w, 's, (&'static CommerceCombo, &'static mut ComboSelection)>,
    /// The price field.
    price: Query<
        'w,
        's,
        (
            Entity,
            &'static mut EditableText,
            &'static mut SalePriceField,
        ),
    >,
    /// The currency text.
    currency: Query<'w, 's, &'static mut Text, With<PriceCurrency>>,
    /// Every gated control.
    gates: Query<'w, 's, (Entity, &'static CommerceGate)>,
    /// The controls spawned since the last draw.
    new_gates: Query<'w, 's, (), Added<CommerceGate>>,
    /// The focused control, which a rewrite leaves alone.
    focus: Res<'w, InputFocus>,
    /// The font context a programmatic text rewrite relays through.
    font_cx: ResMut<'w, FontCx>,
    /// The layout context the same rewrite relays through.
    layout_cx: ResMut<'w, LayoutCx>,
}

/// What [`sync_commerce_widgets`] reads the facts from, bundled.
#[derive(bevy::ecs::system::SystemParam)]
struct CommerceSources<'w> {
    /// The selection the controls mirror.
    selection: Res<'w, SelectionSet>,
    /// The objects.
    objects: Res<'w, ObjectState>,
    /// Who we are.
    identity: Option<Res<'w, SlIdentity>>,
    /// The group powers.
    groups: Res<'w, GroupsModel>,
    /// The grid's currency, for the price's symbol.
    currency: Option<Res<'w, GridCurrency>>,
}

/// Mirror the primary selection, and the pending sale, into the commerce
/// controls. Drops a draft once the selection moves to another object.
fn sync_commerce_widgets(
    state: Res<EditToolState>,
    sources: CommerceSources,
    mut pending: ResMut<PendingSale>,
    mut shown: ResMut<ShownCommerce>,
    mut widgets: CommerceWidgets,
    mut commands: Commands,
) {
    if !state.active {
        return;
    }
    let facts = commerce_facts(
        &sources.selection,
        &sources.objects,
        sources
            .identity
            .as_deref()
            .and_then(|identity| identity.agent_id),
        &sources.groups,
    );
    let currency = sources.currency;
    if pending.0.is_some_and(|draft| {
        facts
            .as_ref()
            .is_none_or(|facts| facts.scoped != draft.scoped)
    }) {
        pending.0 = None;
    }
    let view = commerce_view(facts.as_ref(), pending.0.as_ref());
    let symbol = currency
        .as_deref()
        .map_or_else(|| "L$".to_owned(), |currency| currency.symbol().to_owned());
    if shown.view.as_ref() == Some(&view) && shown.symbol == symbol && widgets.new_gates.is_empty()
    {
        return;
    }
    show_commerce_view(&view, &symbol, &mut widgets, &mut commands);
    shown.view = Some(view);
    shown.symbol = symbol;
}

/// Draw `view` into the commerce controls — the drawing half of
/// [`sync_commerce_widgets`], which the gallery specimen calls too.
fn show_commerce_view(
    view: &CommerceView,
    symbol: &str,
    widgets: &mut CommerceWidgets<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    for (entity, gate) in &widgets.gates {
        if view.enabled.open(*gate) {
            commands
                .entity(entity)
                .remove::<InteractionDisabled>()
                .insert(Pickable::default());
        } else {
            commands
                .entity(entity)
                .insert((InteractionDisabled, Pickable::IGNORE));
        }
    }
    for (entity, toggle, ticked) in &widgets.toggles {
        let on = match toggle {
            CommerceToggle::ForSale => view.for_sale,
            CommerceToggle::IncludeInSearch => view.include_in_search,
            CommerceToggle::Locked => view.locked,
        };
        if on && !ticked {
            commands.entity(entity).insert(Checked);
        } else if !on && ticked {
            commands.entity(entity).remove::<Checked>();
        }
    }
    for (combo, mut selection) in &mut widgets.combos {
        let active = match combo {
            CommerceCombo::SaleType => view.sale_type,
            CommerceCombo::ClickAction => view.click_action,
        };
        if selection.active != active {
            selection.active = active;
        }
    }
    for (entity, mut editor, mut field) in &mut widgets.price {
        if widgets.focus.get() == Some(entity) {
            continue;
        }
        if editor.value().to_string() != view.price {
            set_editor_text(
                &mut editor,
                &view.price,
                &mut widgets.font_cx,
                &mut widgets.layout_cx,
            );
        }
        if field.shown != view.price {
            field.shown.clone_from(&view.price);
        }
    }
    for mut text in &mut widgets.currency {
        if text.0 != symbol {
            symbol.clone_into(&mut text.0);
        }
    }
}

/// Fill the commerce controls of a Build Tools specimen: a box its owner has
/// put up for sale as a copy for L$ 10, a Buy click action, listed in search —
/// queued, so it runs once the controls exist.
pub(crate) fn fill_commerce_specimen(commands: &mut Commands) {
    let view = CommerceView {
        for_sale: true,
        sale_type: sale_type_index(SaleType::Copy),
        price: "10".to_owned(),
        click_action: click_action_index(ClickAction::Buy),
        include_in_search: true,
        locked: false,
        enabled: CommerceGates {
            for_sale: true,
            sale_type: true,
            price: true,
            apply: false,
            search: true,
            click_action: true,
            lock: true,
        },
    };
    commands.queue(move |world: &mut World| {
        if let Err(error) = world.run_system_cached_with(show_commerce_specimen, view) {
            warn!("build tools specimen: the sample prim's sale was not drawn: {error}");
        }
    });
}

/// The specimen's one-shot: draw `view` into the commerce controls.
fn show_commerce_specimen(
    In(view): In<CommerceView>,
    mut widgets: CommerceWidgets,
    mut commands: Commands,
) {
    show_commerce_view(&view, "L$", &mut widgets, &mut commands);
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{CircuitId, RegionLocalObjectId};

    use super::{
        CLICK_ACTIONS, ClickAction, ClickActionEdit, Command, CommerceFacts, CommerceRecord,
        LindenAmount, Permissions, SALE_TYPES, SaleDraft, SaleType, ScopedObjectId,
        click_action_edit, click_action_index, commerce_view, prim_flags, sale_edits,
        sale_type_index,
    };

    /// The object every test edits.
    fn scoped() -> ScopedObjectId {
        ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(7))
    }

    /// The record of a box the agent owns with full rights, not for sale.
    const fn own_record() -> CommerceRecord {
        CommerceRecord {
            self_owned: true,
            may_set_sale: true,
            owner_mask: Permissions::ALL,
            sale_type: SaleType::NotForSale,
            sale_price: None,
        }
    }

    /// A box the agent owns and may do anything with, not for sale, Touch.
    fn own_box() -> CommerceFacts {
        CommerceFacts {
            scoped: scoped(),
            record: Some(own_record()),
            can_modify: true,
            can_transfer: true,
            update_flags: 0,
            click_action: ClickAction::Touch,
            volume: true,
            attachment: false,
            takes_money: false,
        }
    }

    /// `own_box` on sale as `sale` for `price`.
    fn on_sale(sale: SaleType, price: u64) -> CommerceFacts {
        let mut facts = own_box();
        facts.record = Some(CommerceRecord {
            sale_type: sale,
            sale_price: Some(price),
            ..own_record()
        });
        facts
    }

    #[test]
    fn nothing_selected_shows_nothing_and_opens_nothing() {
        let view = commerce_view(None, None);
        assert_eq!(view.price, "");
        assert_eq!(view.enabled, super::CommerceGates::default());
    }

    #[test]
    fn an_own_box_not_for_sale_may_go_on_sale_but_its_type_waits_for_the_tick() {
        let view = commerce_view(Some(&own_box()), None);
        assert!(!view.for_sale);
        // Copy is what an object not for sale shows, the safest kind.
        assert_eq!(view.sale_type, sale_type_index(SaleType::Copy));
        assert_eq!(view.price, "0");
        assert!(view.enabled.for_sale);
        assert!(view.enabled.price);
        assert!(!view.enabled.sale_type);
        assert!(!view.enabled.apply);
        assert!(view.enabled.search);
        assert!(view.enabled.click_action);
        assert!(view.enabled.lock);
    }

    #[test]
    fn a_ticked_draft_opens_the_type_and_apply_and_shows_its_choice() {
        let draft = SaleDraft {
            scoped: scoped(),
            for_sale: true,
            sale_type: SaleType::Contents,
            price: 25,
        };
        let view = commerce_view(Some(&own_box()), Some(&draft));
        assert!(view.for_sale);
        assert_eq!(view.sale_type, sale_type_index(SaleType::Contents));
        assert_eq!(view.price, "25");
        assert!(view.enabled.sale_type);
        assert!(view.enabled.apply);
    }

    #[test]
    fn a_draft_for_another_object_is_not_shown() {
        let draft = SaleDraft {
            scoped: ScopedObjectId::new(CircuitId::new(1), RegionLocalObjectId(8)),
            for_sale: true,
            sale_type: SaleType::Original,
            price: 5,
        };
        let view = commerce_view(Some(&own_box()), Some(&draft));
        assert!(!view.for_sale);
        assert!(!view.enabled.apply);
    }

    #[test]
    fn an_object_on_sale_shows_its_type_and_price() {
        let view = commerce_view(Some(&on_sale(SaleType::Original, 40)), None);
        assert!(view.for_sale);
        assert_eq!(view.sale_type, sale_type_index(SaleType::Original));
        assert_eq!(view.price, "40");
        assert!(view.enabled.sale_type);
    }

    #[test]
    fn a_stranger_may_neither_sell_nor_list_nor_lock() {
        let mut facts = own_box();
        facts.record = Some(CommerceRecord {
            self_owned: false,
            may_set_sale: false,
            ..own_record()
        });
        let view = commerce_view(Some(&facts), None);
        assert!(!view.enabled.for_sale);
        assert!(!view.enabled.price);
        assert!(!view.enabled.search);
        assert!(!view.enabled.lock);
        // The click action is modify's, which the grid granted.
        assert!(view.enabled.click_action);
    }

    #[test]
    fn a_member_with_the_sale_power_may_sell_a_group_object_but_not_lock_it() {
        let mut facts = own_box();
        facts.record = Some(CommerceRecord {
            self_owned: false,
            may_set_sale: true,
            ..own_record()
        });
        let view = commerce_view(Some(&facts), None);
        assert!(view.enabled.for_sale);
        assert!(view.enabled.search);
        assert!(!view.enabled.lock);
    }

    #[test]
    fn a_no_transfer_object_cannot_go_on_sale_but_one_already_on_sale_can_come_off() {
        let mut facts = own_box();
        facts.can_transfer = false;
        let view = commerce_view(Some(&facts), None);
        assert!(!view.enabled.for_sale);
        assert!(!view.enabled.price);

        let mut stuck = on_sale(SaleType::Copy, 10);
        stuck.can_transfer = false;
        let view = commerce_view(Some(&stuck), None);
        assert!(view.enabled.for_sale);
        assert!(!view.enabled.sale_type);
        assert!(!view.enabled.price);
    }

    #[test]
    fn an_owner_mask_without_transfer_cannot_go_on_sale() {
        let mut facts = own_box();
        facts.record = Some(CommerceRecord {
            owner_mask: Permissions::ALL.difference(Permissions::TRANSFER),
            ..own_record()
        });
        assert!(!commerce_view(Some(&facts), None).enabled.for_sale);
    }

    #[test]
    fn an_attachment_is_not_sold_but_may_be_listed() {
        let mut facts = own_box();
        facts.attachment = true;
        let view = commerce_view(Some(&facts), None);
        assert!(!view.enabled.for_sale);
        assert!(!view.enabled.price);
        assert!(view.enabled.search);
    }

    #[test]
    fn a_non_volume_takes_neither_click_action_nor_search() {
        let mut facts = own_box();
        facts.volume = false;
        let view = commerce_view(Some(&facts), None);
        assert!(!view.enabled.search);
        assert!(!view.enabled.click_action);
    }

    #[test]
    fn no_modify_greys_the_click_action_only() {
        let mut facts = own_box();
        facts.can_modify = false;
        let view = commerce_view(Some(&facts), None);
        assert!(!view.enabled.click_action);
        assert!(view.enabled.for_sale);
        assert!(view.enabled.lock);
    }

    #[test]
    fn the_lock_reads_the_owner_mask_move_bit() {
        let mut facts = own_box();
        facts.record = Some(CommerceRecord {
            owner_mask: Permissions::ALL.difference(Permissions::MOVE),
            ..own_record()
        });
        assert!(commerce_view(Some(&facts), None).locked);
        assert!(!commerce_view(Some(&own_box()), None).locked);
    }

    #[test]
    fn the_search_tick_reads_the_flag() {
        let mut facts = own_box();
        facts.update_flags = prim_flags::INCLUDE_IN_SEARCH;
        assert!(commerce_view(Some(&facts), None).include_in_search);
    }

    /// Assert that `actual` are the edits `expected` (`Command` compares by
    /// its debug form, having no `PartialEq`).
    fn assert_edits(actual: &[Command], expected: &[Command]) {
        assert_eq!(format!("{actual:#?}"), format!("{expected:#?}"));
    }

    #[test]
    fn going_on_sale_turns_touch_into_buy() {
        assert_edits(
            &sale_edits(&own_box(), true, SaleType::Copy, 10),
            &[
                Command::SetObjectForSale {
                    local_id: scoped(),
                    sale_type: SaleType::Copy,
                    sale_price: Some(LindenAmount(10)),
                },
                Command::SetObjectClickAction {
                    local_id: scoped(),
                    action: ClickAction::Buy,
                },
            ],
        );
    }

    #[test]
    fn coming_off_sale_turns_buy_into_touch_and_sends_no_price() {
        let mut facts = on_sale(SaleType::Copy, 10);
        facts.click_action = ClickAction::Buy;
        assert_edits(
            &sale_edits(&facts, false, SaleType::Copy, 10),
            &[
                Command::SetObjectForSale {
                    local_id: scoped(),
                    sale_type: SaleType::NotForSale,
                    sale_price: None,
                },
                Command::SetObjectClickAction {
                    local_id: scoped(),
                    action: ClickAction::Touch,
                },
            ],
        );
    }

    #[test]
    fn a_new_price_on_an_object_already_on_sale_leaves_the_click_action_be() {
        let mut facts = on_sale(SaleType::Copy, 10);
        facts.click_action = ClickAction::Buy;
        assert_edits(
            &sale_edits(&facts, true, SaleType::Contents, 0),
            &[Command::SetObjectForSale {
                local_id: scoped(),
                sale_type: SaleType::Contents,
                sale_price: Some(LindenAmount(0)),
            }],
        );
    }

    #[test]
    fn a_sale_never_overrides_another_click_action_or_one_without_modify() {
        let mut sitting = own_box();
        sitting.click_action = ClickAction::Sit;
        assert_eq!(sale_edits(&sitting, true, SaleType::Copy, 1).len(), 1);

        let mut no_modify = own_box();
        no_modify.can_modify = false;
        assert_eq!(sale_edits(&no_modify, true, SaleType::Copy, 1).len(), 1);
    }

    #[test]
    fn buy_is_refused_on_an_object_not_for_sale_and_pay_warned_without_money() {
        assert_eq!(
            click_action_edit(&own_box(), ClickAction::Buy),
            ClickActionEdit::Refused
        );
        assert_eq!(
            click_action_edit(&on_sale(SaleType::Copy, 1), ClickAction::Buy),
            ClickActionEdit::Set(ClickAction::Buy)
        );
        assert_eq!(
            click_action_edit(&own_box(), ClickAction::Pay),
            ClickActionEdit::Warned(ClickAction::Pay)
        );
        let mut paid = own_box();
        paid.takes_money = true;
        assert_eq!(
            click_action_edit(&paid, ClickAction::Pay),
            ClickActionEdit::Set(ClickAction::Pay)
        );
        assert_eq!(
            click_action_edit(&own_box(), ClickAction::Sit),
            ClickActionEdit::Set(ClickAction::Sit)
        );
    }

    #[test]
    fn the_combos_list_the_references_entries_and_fold_the_rest_to_their_first() {
        let actions: Vec<ClickAction> = CLICK_ACTIONS.iter().map(|(action, _)| *action).collect();
        assert_eq!(
            actions,
            vec![
                ClickAction::Touch,
                ClickAction::Sit,
                ClickAction::Buy,
                ClickAction::Pay,
                ClickAction::Open,
                ClickAction::Zoom,
                ClickAction::Ignore,
                ClickAction::Disabled,
            ]
        );
        assert_eq!(click_action_index(ClickAction::Play), 0);
        assert_eq!(click_action_index(ClickAction::OpenMedia), 0);
        let sales: Vec<SaleType> = SALE_TYPES.iter().map(|(sale, _)| *sale).collect();
        assert_eq!(
            sales,
            vec![SaleType::Copy, SaleType::Contents, SaleType::Original]
        );
        assert_eq!(sale_type_index(SaleType::NotForSale), 0);
    }
}
