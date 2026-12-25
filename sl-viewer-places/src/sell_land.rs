//! The **Sell Land** window (`viewer-land-transactions`), the reference's
//! `LLFloaterSellLand` (`floater_sell_land.xml`), opened by About Land's
//! **Sell Land…**: the parcel's name and size, then the reference's three
//! steps — a price (with its L$ per m²), who may buy (anyone, or one resident
//! chosen with the avatar picker) and whether the owner's transferable objects
//! go with the land (with **Show Objects** highlighting them) — and **Set Land
//! For Sale**, greyed until all three are answered.
//!
//! Setting the sale asks `ConfirmLandSaleChange`, or
//! `ConfirmLandSaleToAnyoneChange` when selling to anyone (naming the grid),
//! unless the parcel is already for sale, which the reference takes as already
//! confirmed; a sale to anyone at L$0 is refused with `SalePriceRestriction`.
//! The confirmed sale is the parcel's last record from the grid with
//! `FOR_SALE` set, the price, the buyer (or none) and `SELL_PARCEL_OBJECTS` as
//! chosen, sent as a parcel update; the window then closes.
//!
//! The window opens on what the parcel already says: a parcel for sale shows
//! its price and objects choice and its buyer (or Anyone); one that is not
//! starts with nothing chosen. Like the reference, there is one Sell Land
//! window, and opening it on another parcel moves it there.
//!
//! # Deliberate differences
//!
//! - The parcel's record is the one About Land had when **Sell Land…** was
//!   pressed, kept up to date by the parcel's later records; the reference
//!   follows the land tool's live selection instead, which this viewer's About
//!   Land does not drive.
//!
//! Reference (Firestorm, read-only): `llfloatersellland.cpp`,
//! `floater_sell_land.xml`.

use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::InteractionDisabled;
use sl_client_bevy::{
    AgentKey, Command, LindenAmount, ParcelFlags, ParcelInfo, ParcelReturnType, ParcelUpdate,
    ScopedParcelId, SlCommand, SlEvent, SlIdentity, SlSessionEvent,
};
use sl_viewer_ui_core::skin::{TEXT_CLASS, text_role};
use sl_viewer_ui_widgets::ui_radio::{
    RadioItem, RadioLayout, RadioSelection, RadioSpec, spawn_radio_group,
};

use crate::floater::{
    FloaterCaps, FloaterCommand, FloaterHandle, FloaterOp, FloaterSpec, spawn_floater,
};
use crate::i18n::{TransArgs, Translated, Translator};
use crate::intents::{AvatarPicked, OpenAvatarPicker};
use crate::notifications::{Done, NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use crate::skin_palette::SkinPalette;
use crate::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use crate::ui_combo::{ComboSelection, ComboSpec, spawn_combo};
use crate::ui_font::UiFont;
use crate::ui_spawn::{ButtonSpec, UiLabel, spawn_button};
use crate::ui_text_input::{TextInputKind, TextInputSpec, spawn_text_input};
use crate::world_api::{AvatarState, SelectionSet};

/// The floater's stable [`crate::floater::Floater::id`].
pub const SELL_LAND_FLOATER_ID: &str = "sell-land";

/// The body font size, in logical pixels.
const FONT_SIZE: f32 = 13.0;

/// A value / label text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dim help-line colour.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A button's background.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);

/// A button's border.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// The most digits the price field takes — the reference's `max_length` of 10.
const PRICE_MAX_CHARACTERS: usize = 10;

/// The sale confirmation for a named buyer.
const CONFIRM_SALE: TemplateRef<OkCancel> = TemplateRef::new("ConfirmLandSaleChange");

/// The sale confirmation when selling to anyone.
const CONFIRM_SALE_TO_ANYONE: TemplateRef<OkCancel> =
    TemplateRef::new("ConfirmLandSaleToAnyoneChange");

/// The refusal of a sale to anyone at L$0.
const SALE_PRICE_RESTRICTION: &str = "SalePriceRestriction";

/// The notice Show Objects raises; its answer drops the highlight.
const OBJECTS_HIGHLIGHTED: TemplateRef<Done> = TemplateRef::new("TransferObjectsHighlighted");

/// The avatar picker's field name for the buyer.
const BUYER_FIELD: &str = "sell-land-buyer";

/// The **Sell the land to** combo's options, in the reference's order.
const SELL_TO_OPTIONS: [&str; 3] = [
    "sell-land-select-one",
    "sell-land-anyone",
    "sell-land-specific-person",
];

/// The **Sell the objects** radio's options: the reference's invisible
/// "none" first (hidden, so that a fresh window has nothing chosen), then no
/// and yes.
const OBJECTS_OPTIONS: [&str; 3] = [
    "sell-land-objects-none",
    "sell-land-objects-no",
    "sell-land-objects-yes",
];

// ---------------------------------------------------------------------------
// Messages and state.
// ---------------------------------------------------------------------------

/// Open (or move) the Sell Land window onto a parcel — About Land's **Sell
/// Land…**.
#[derive(Message, Debug, Clone, PartialEq)]
pub struct OpenSellLand {
    /// The parcel, scoped by its circuit.
    pub parcel: ScopedParcelId,
    /// Its last record from the grid.
    pub info: Box<ParcelInfo>,
}

/// Who the land is offered to — the reference's `sell_to` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SellTo {
    /// Nothing chosen yet (`select`).
    #[default]
    Unchosen,
    /// Anyone (`anyone`).
    Anyone,
    /// One resident (`user`).
    Resident,
}

impl SellTo {
    /// The combo option index.
    const fn index(self) -> usize {
        match self {
            Self::Unchosen => 0,
            Self::Anyone => 1,
            Self::Resident => 2,
        }
    }

    /// The choice at a combo option index.
    const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Anyone,
            2 => Self::Resident,
            _ => Self::Unchosen,
        }
    }
}

/// Whether the objects go with the land — the reference's `sell_objects`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SellObjects {
    /// Nothing chosen yet (`none`).
    #[default]
    Unchosen,
    /// The owner keeps them (`no`).
    Keep,
    /// They are sold with the land (`yes`).
    Include,
}

impl SellObjects {
    /// The radio option index.
    const fn index(self) -> usize {
        match self {
            Self::Unchosen => 0,
            Self::Keep => 1,
            Self::Include => 2,
        }
    }

    /// The choice at a radio option index.
    const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Keep,
            2 => Self::Include,
            _ => Self::Unchosen,
        }
    }
}

/// What the window is filled in with.
#[derive(Debug, Clone, Default, PartialEq)]
struct SaleForm {
    /// The typed price, or `None` while the field is empty.
    price: Option<u64>,
    /// Who may buy.
    sell_to: SellTo,
    /// The resident chosen with Select, when there is one.
    buyer: Option<AgentKey>,
    /// Whether the objects go with it.
    objects: SellObjects,
}

impl SaleForm {
    /// The form a parcel opens with (`refreshUI`'s seeding): its price and
    /// objects choice when it is for sale, its buyer, and nothing otherwise.
    fn of(parcel: &ParcelInfo) -> Self {
        let for_sale = parcel.flags().contains(ParcelFlags::FOR_SALE);
        let sell_to = if parcel.auth_buyer_id.is_some() {
            SellTo::Resident
        } else if for_sale {
            SellTo::Anyone
        } else {
            SellTo::Unchosen
        };
        let objects = if !for_sale {
            SellObjects::Unchosen
        } else if parcel.flags().contains(ParcelFlags::SELL_PARCEL_OBJECTS) {
            SellObjects::Include
        } else {
            SellObjects::Keep
        };
        Self {
            price: for_sale.then(|| parcel.sale_price.as_ref().map_or(0, |price| price.0)),
            sell_to,
            buyer: parcel.auth_buyer_id,
            objects,
        }
    }

    /// Whether **Set Land For Sale** may be pressed (`refreshUI`'s
    /// `valid_sell_to && valid_price && valid_sell_objects`).
    fn complete(&self) -> bool {
        let valid_sell_to = match self.sell_to {
            SellTo::Unchosen => false,
            SellTo::Anyone => true,
            SellTo::Resident => self.buyer.is_some(),
        };
        valid_sell_to && self.price.is_some() && self.objects != SellObjects::Unchosen
    }

    /// The parcel update this form sets on `parcel` (`onConfirmSale`).
    fn update(&self, parcel: &ParcelInfo, scoped: ScopedParcelId) -> ParcelUpdate {
        let mut update = parcel.to_update();
        update.local_id = scoped.id();
        update.parcel_flags = update.parcel_flags.union(ParcelFlags::FOR_SALE);
        update.parcel_flags = if self.objects == SellObjects::Include {
            update.parcel_flags.union(ParcelFlags::SELL_PARCEL_OBJECTS)
        } else {
            update
                .parcel_flags
                .difference(ParcelFlags::SELL_PARCEL_OBJECTS)
        };
        update.sale_price = Some(LindenAmount(self.price.unwrap_or(0)));
        update.auth_buyer_id = match self.sell_to {
            SellTo::Resident => self.buyer,
            SellTo::Unchosen | SellTo::Anyone => None,
        };
        update
    }
}

/// What a press of **Set Land For Sale** comes to.
#[derive(Debug, Clone, PartialEq)]
enum SaleStep {
    /// The form is not complete: nothing happens.
    Incomplete,
    /// A sale to anyone at L$0 on a parcel not yet for sale: refused.
    Refused,
    /// Ask the confirmation first: the one for a sale to anyone, or the one
    /// for a sale to one resident.
    Confirm {
        /// Whether the sale is to anyone.
        to_anyone: bool,
    },
    /// Already for sale: send at once.
    Send,
}

/// Judge a press of **Set Land For Sale** (`onClickSaleChange`).
fn sale_step(form: &SaleForm, parcel: &ParcelInfo) -> SaleStep {
    if !form.complete() {
        return SaleStep::Incomplete;
    }
    let for_sale = parcel.flags().contains(ParcelFlags::FOR_SALE);
    let to_anyone = form.sell_to == SellTo::Anyone;
    if !for_sale && form.price == Some(0) && to_anyone {
        return SaleStep::Refused;
    }
    if for_sale {
        SaleStep::Send
    } else {
        SaleStep::Confirm { to_anyone }
    }
}

/// The grid's name for `ConfirmLandSaleToAnyoneChange`: Second Life for a
/// Linden login, otherwise the login host.
fn grid_name(identity: &SlIdentity) -> String {
    let Some(host) = identity
        .login_uri
        .as_ref()
        .and_then(|uri| uri.host_str().map(str::to_owned))
    else {
        return String::new();
    };
    if host == "lindenlab.com" || host.ends_with(".lindenlab.com") {
        "Second Life".to_owned()
    } else {
        host
    }
}

/// The L$ per m² line's value (`%0.2f`), or `None` for no area.
fn per_square_metre(price: u64, area: u32) -> Option<String> {
    let area = u128::from(area);
    let hundredths = u128::from(price)
        .checked_mul(100)?
        .checked_add(area / 2)?
        .checked_div(area)?;
    Some(format!("{}.{:02}", hundredths / 100, hundredths % 100))
}

/// The window's subject and form.
#[derive(Resource, Debug, Default)]
struct SellLandState {
    /// The parcel the window sells.
    parcel: Option<(ScopedParcelId, ParcelInfo)>,
    /// The form as last read.
    form: SaleForm,
    /// The form to write into the controls on the next frame (an opening).
    seed: Option<SaleForm>,
    /// The sale awaiting its confirmation.
    pending: Option<(TemplateRef<OkCancel>, ParcelUpdate)>,
    /// Whether Show Objects' highlight is up.
    highlighting: bool,
}

/// A press-dispatch tag on the window's buttons.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum SellLandAction {
    /// Choose the buyer.
    Select,
    /// Highlight the objects that would go with the land.
    ShowObjects,
    /// Set the sale.
    SetForSale,
    /// Close the window.
    Cancel,
}

/// The window's node handles.
#[derive(Resource, Debug, Clone, Copy)]
struct SellLandWidgets {
    /// The floater.
    handle: FloaterHandle,
    /// The content's nodes.
    parts: SellLandParts,
}

/// The nodes of a built Sell Land window the updates write into.
#[derive(Debug, Clone, Copy)]
struct SellLandParts {
    /// The parcel's name.
    parcel_name: Entity,
    /// The parcel's size.
    size: Entity,
    /// The price field.
    price: Entity,
    /// The L$ per m² line.
    per_metre: Entity,
    /// The Sell to combo.
    sell_to: Entity,
    /// The chosen resident's name.
    buyer_name: Entity,
    /// The Select button.
    select: Entity,
    /// The objects radio group.
    objects: Entity,
    /// Set Land For Sale.
    set_for_sale: Entity,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// The plugin wiring the Sell Land window into the viewer.
#[derive(Debug, Clone, Copy, Default)]
pub struct SellLandPlugin;

impl Plugin for SellLandPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<OpenSellLand>()
            .add_message::<OpenAvatarPicker>()
            .add_message::<AvatarPicked>()
            .add_message::<ShowNotification>()
            .add_message::<NotificationResponse>()
            .add_message::<FloaterCommand>()
            .init_resource::<SellLandState>()
            .init_resource::<SelectionSet>()
            .init_resource::<AvatarState>()
            .add_systems(
                Startup,
                spawn_sell_land_window.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    open_sell_land,
                    follow_parcel_records,
                    take_buyer_picks,
                    seed_controls,
                    read_controls,
                    hide_unchosen_option,
                    update_sell_land_view,
                    answer_sale_confirmations,
                )
                    .chain(),
            );
    }
}

/// The Sell Land floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn sell_land_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: SELL_LAND_FLOATER_ID,
        title: "Sell Land".to_owned(),
        position: Vec2::new(420.0, 120.0),
        // The reference's 313 x 535, a little wider for the three-option
        // combo and its Select button on one row.
        default_size: Some(Vec2::new(340.0, 535.0)),
        min_size: Some(Vec2::new(280.0, 360.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: false,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: spawn the (hidden) window and its content.
fn spawn_sell_land_window(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, sell_land_floater_spec());
    commands
        .entity(handle.title_text)
        .insert(Translated::new("sell-land-title"));
    let parts = spawn_sell_land_content(&mut commands, handle.content, FONT_SIZE);
    commands.insert_resource(SellLandWidgets { handle, parts });
}

// ---------------------------------------------------------------------------
// Content.
// ---------------------------------------------------------------------------

/// Build the window's controls into `parent`. Shared with the specimen.
fn spawn_sell_land_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
) -> SellLandParts {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(8.0)),
                overflow: Overflow::scroll_y(),
                ..column(Val::Px(6.0))
            },
            ScrollPosition::default(),
            Name::new("sell-land:content"),
            ChildOf(parent),
        ))
        .id();

    let parcel_row = spawn_row(commands, content);
    spawn_key(
        commands,
        parcel_row,
        "sell-land-parcel",
        DIM_LABEL_COLOR,
        font_size,
    );
    let parcel_name = spawn_value(commands, parcel_row, font_size);
    let size_row = spawn_row(commands, content);
    spawn_key(
        commands,
        size_row,
        "sell-land-size",
        DIM_LABEL_COLOR,
        font_size,
    );
    let size = spawn_value(commands, size_row, font_size);
    spawn_key(
        commands,
        content,
        "sell-land-to-sell",
        LABEL_COLOR,
        font_size,
    );

    spawn_key(
        commands,
        content,
        "sell-land-step-price",
        LABEL_COLOR,
        font_size,
    );
    spawn_key(
        commands,
        content,
        "sell-land-step-price-help",
        DIM_LABEL_COLOR,
        font_size,
    );
    let price_row = spawn_row(commands, content);
    spawn_key(
        commands,
        price_row,
        "sell-land-currency",
        LABEL_COLOR,
        font_size,
    );
    let price = spawn_text_input(
        commands,
        price_row,
        &TextInputSpec {
            tab_index: 0,
            font_size,
            width_glyphs: 10.0,
            max_characters: Some(PRICE_MAX_CHARACTERS),
            name_key: Some("sell-land-price-name"),
            ..TextInputSpec::new("sell-land-price", TextInputKind::NonNegativeInteger)
        },
    );
    let per_metre = spawn_value(commands, price_row, font_size);

    spawn_key(
        commands,
        content,
        "sell-land-step-buyer",
        LABEL_COLOR,
        font_size,
    );
    spawn_key(
        commands,
        content,
        "sell-land-step-buyer-help",
        DIM_LABEL_COLOR,
        font_size,
    );
    let buyer_row = spawn_row(commands, content);
    let labels: Vec<String> = SELL_TO_OPTIONS
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    let sell_to = spawn_combo(
        commands,
        buyer_row,
        &ComboSpec {
            element: "sell-land-sell-to",
            labels: &labels,
            active: 0,
            tab_index: 1,
            font_size,
            translate_labels: true,
        },
    );
    let buyer_name = spawn_value(commands, buyer_row, font_size);
    let select = spawn_action(
        commands,
        buyer_row,
        "sell-land-select",
        SellLandAction::Select,
        2,
        font_size,
    );

    spawn_key(
        commands,
        content,
        "sell-land-step-objects",
        LABEL_COLOR,
        font_size,
    );
    spawn_key(
        commands,
        content,
        "sell-land-step-objects-help",
        DIM_LABEL_COLOR,
        font_size,
    );
    let options: Vec<String> = OBJECTS_OPTIONS
        .iter()
        .map(|key| (*key).to_owned())
        .collect();
    let objects = spawn_radio_group(
        commands,
        content,
        &RadioSpec {
            element: "sell-land-objects",
            labels: &options,
            active: 0,
            tab_index: 3,
            font_size,
            layout: RadioLayout::Column,
            translate_labels: true,
        },
    );
    spawn_action(
        commands,
        content,
        "sell-land-show-objects",
        SellLandAction::ShowObjects,
        4,
        font_size,
    );

    spawn_key(commands, content, "sell-land-final", LABEL_COLOR, font_size);
    let buttons = spawn_row(commands, content);
    let set_for_sale = spawn_action(
        commands,
        buttons,
        "sell-land-set-for-sale",
        SellLandAction::SetForSale,
        5,
        font_size,
    );
    commands.entity(set_for_sale).insert(InteractionDisabled);
    spawn_action(
        commands,
        buttons,
        "sell-land-cancel",
        SellLandAction::Cancel,
        6,
        font_size,
    );

    SellLandParts {
        parcel_name,
        size,
        price,
        per_metre,
        sell_to,
        buyer_name,
        select,
        objects,
        set_for_sale,
    }
}

/// The Sell Land window's gallery / `ui_test` specimen: the live content with
/// a parcel's name, size and rate written in.
pub fn spawn_sell_land_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let parts = spawn_sell_land_content(commands, parent, cx.font_size);
    // The buttons' press observer names these; with them present a specimen
    // press finds no window and does nothing.
    commands.init_resource::<SellLandState>();
    commands.init_resource::<SelectionSet>();
    commands
        .entity(parts.parcel_name)
        .insert(Text::new(cx.text("Meadow")));
    commands
        .entity(parts.size)
        .insert(Text::new(cx.text("1024 m²")));
    commands
        .entity(parts.per_metre)
        .insert(Text::new(cx.text("(L$1.46 per m²)")));
    parent
}

/// A wrapping row.
fn spawn_row(commands: &mut Commands, parent: Entity) -> Entity {
    commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                flex_wrap: FlexWrap::Wrap,
                ..row(Val::Px(6.0))
            },
            ChildOf(parent),
        ))
        .id()
}

/// A translated line in `color`.
fn spawn_key(
    commands: &mut Commands,
    parent: Entity,
    key: &'static str,
    color: Color,
    font_size: f32,
) {
    commands.spawn((
        Text::default(),
        Translated::new(key),
        UiFont::Sans.at(font_size),
        text_role(color),
        Node {
            max_width: Val::Percent(100.0),
            ..default()
        },
        Pickable::IGNORE,
        ChildOf(parent),
    ));
}

/// An empty value node the updates write.
fn spawn_value(commands: &mut Commands, parent: Entity, font_size: f32) -> Entity {
    commands
        .spawn((
            Text::new(String::new()),
            UiFont::Sans.at(font_size),
            text_role(LABEL_COLOR),
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// A translated button dispatching `action`.
fn spawn_action(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: SellLandAction,
    tab_index: i32,
    font_size: f32,
) -> Entity {
    let button = spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("sell-land-button:{label_key}"),
        )
        .tab_index(tab_index)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size)
        .label_class(TEXT_CLASS),
    )
    .button;
    commands
        .entity(button)
        .insert(action)
        .observe(on_sell_land_action);
    button
}

// ---------------------------------------------------------------------------
// Systems.
// ---------------------------------------------------------------------------

/// Move the window onto the parcel an [`OpenSellLand`] names, seed its form
/// from the parcel, and show it.
fn open_sell_land(
    mut opens: MessageReader<OpenSellLand>,
    mut state: ResMut<SellLandState>,
    widgets: Option<Res<SellLandWidgets>>,
    mut panels: Query<&mut UiPanelShown>,
    mut floaters: MessageWriter<FloaterCommand>,
) {
    let Some(open) = opens.read().last() else {
        return;
    };
    let form = SaleForm::of(&open.info);
    state.parcel = Some((open.parcel, (*open.info).clone()));
    state.form = form.clone();
    state.seed = Some(form);
    state.pending = None;
    if let Some(widgets) = widgets.as_deref() {
        if let Ok(mut shown) = panels.get_mut(widgets.handle.root) {
            shown.0 = true;
        }
        floaters.write(FloaterCommand {
            floater: widgets.handle.root,
            op: FloaterOp::BringToFront,
        });
    }
}

/// Keep the parcel's record current from the grid's later records of it.
fn follow_parcel_records(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    mut state: ResMut<SellLandState>,
) {
    for event in events.read() {
        if let SlSessionEvent::ParcelProperties(parcel) = &event.0
            && let Some((scoped, info)) = state.parcel.as_mut()
            && identity.circuit_id == Some(scoped.circuit())
            && parcel.local_id == info.local_id
        {
            *info = (**parcel).clone();
        }
    }
}

/// Take the avatar picker's answer to Select: the buyer, and Specific
/// person chosen (`callbackAvatarPick`).
fn take_buyer_picks(
    mut picks: MessageReader<AvatarPicked>,
    widgets: Option<Res<SellLandWidgets>>,
    mut state: ResMut<SellLandState>,
) {
    let Some(widgets) = widgets.as_deref() else {
        return;
    };
    for pick in picks.read() {
        if pick.requester != widgets.parts.select {
            continue;
        }
        let Some(chosen) = pick.first() else {
            continue;
        };
        let mut form = state.form.clone();
        form.buyer = Some(chosen.agent);
        form.sell_to = SellTo::Resident;
        state.seed = Some(form);
    }
}

/// Write a pending seed into the controls.
fn seed_controls(
    mut state: ResMut<SellLandState>,
    widgets: Option<Res<SellLandWidgets>>,
    mut fields: Query<&mut EditableText>,
    mut combos: Query<&mut ComboSelection>,
    mut radios: Query<&mut RadioSelection>,
    // Absent only in a host without text layout (a unit test's), which has
    // no field to write either.
    font_cx: Option<ResMut<bevy::text::FontCx>>,
    layout_cx: Option<ResMut<bevy::text::LayoutCx>>,
) {
    let Some(widgets) = widgets.as_deref() else {
        return;
    };
    let Some(seed) = state.seed.take() else {
        return;
    };
    let parts = widgets.parts;
    if let (Some(mut font_cx), Some(mut layout_cx)) = (font_cx, layout_cx)
        && let Ok(mut field) = fields.get_mut(parts.price)
    {
        let text = seed
            .price
            .map(|price| price.to_string())
            .unwrap_or_default();
        if field.value().to_string() != text {
            crate::ui_text::set_editor_text(&mut field, &text, &mut font_cx, &mut layout_cx);
        }
    }
    if let Ok(mut combo) = combos.get_mut(parts.sell_to)
        && combo.active != seed.sell_to.index()
    {
        combo.active = seed.sell_to.index();
    }
    if let Ok(mut radio) = radios.get_mut(parts.objects)
        && radio.active != seed.objects.index()
    {
        radio.active = seed.objects.index();
    }
    state.form = seed;
}

/// Read the controls into the form.
fn read_controls(
    mut state: ResMut<SellLandState>,
    widgets: Option<Res<SellLandWidgets>>,
    fields: Query<&EditableText>,
    combos: Query<&ComboSelection>,
    radios: Query<&RadioSelection>,
) {
    let Some(widgets) = widgets.as_deref() else {
        return;
    };
    let parts = widgets.parts;
    let mut form = state.form.clone();
    if let Ok(field) = fields.get(parts.price) {
        let text = field.value().to_string();
        form.price = text.trim().parse::<u64>().ok();
    }
    if let Ok(combo) = combos.get(parts.sell_to) {
        form.sell_to = SellTo::from_index(combo.active);
    }
    if let Ok(radio) = radios.get(parts.objects) {
        form.objects = SellObjects::from_index(radio.active);
    }
    if form != state.form {
        state.form = form;
    }
}

/// Keep the radio's "nothing chosen" option out of the layout, as the
/// reference's invisible first radio item is.
fn hide_unchosen_option(
    widgets: Option<Res<SellLandWidgets>>,
    mut items: Query<(&RadioItem, &mut Node), Added<RadioItem>>,
) {
    let Some(widgets) = widgets.as_deref() else {
        return;
    };
    for (item, mut node) in &mut items {
        if item.group == widgets.parts.objects && item.index == 0 {
            node.display = Display::None;
        }
    }
}

/// Write the parcel's lines, the rate, the buyer and the Set button's gate.
fn update_sell_land_view(
    state: Res<SellLandState>,
    widgets: Option<Res<SellLandWidgets>>,
    avatars: Res<AvatarState>,
    translator: Translator,
    mut texts: Query<&mut Text>,
    mut nodes: Query<(&mut Node, Has<InteractionDisabled>)>,
    mut commands: Commands,
) {
    let Some(widgets) = widgets.as_deref() else {
        return;
    };
    let parts = widgets.parts;
    let Some((_scoped, parcel)) = state.parcel.as_ref() else {
        return;
    };
    let form = &state.form;
    set_text(&mut texts, parts.parcel_name, &parcel.name);
    set_text(
        &mut texts,
        parts.size,
        &translator.format(
            "sell-land-area",
            &TransArgs::new().int("area", i64::from(parcel.area.0)),
        ),
    );
    let rate = form
        .price
        .and_then(|price| per_square_metre(price, parcel.area.0));
    set_text(
        &mut texts,
        parts.per_metre,
        &rate.map_or_else(String::new, |rate| {
            translator.format("sell-land-per-meter", &TransArgs::new().text("rate", &rate))
        }),
    );
    let buyer = match (form.sell_to, form.buyer) {
        (SellTo::Resident, Some(agent)) => avatars.label_text(agent),
        _other => String::new(),
    };
    set_text(&mut texts, parts.buyer_name, &buyer);
    if let Ok((mut node, _disabled)) = nodes.get_mut(parts.buyer_name) {
        let display = if form.sell_to == SellTo::Resident {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
    }
    let complete = form.complete();
    let is_disabled = nodes
        .get(parts.set_for_sale)
        .is_ok_and(|(_node, disabled)| disabled);
    if complete && is_disabled {
        commands
            .entity(parts.set_for_sale)
            .remove::<InteractionDisabled>();
    } else if !complete && !is_disabled {
        commands
            .entity(parts.set_for_sale)
            .insert(InteractionDisabled);
    }
}

/// Set a text node, writing only on a change.
fn set_text(texts: &mut Query<&mut Text>, entity: Entity, value: &str) {
    if let Ok(mut text) = texts.get_mut(entity)
        && text.0 != value
    {
        value.clone_into(&mut text.0);
    }
}

/// What a press reads and writes.
#[derive(bevy::ecs::system::SystemParam)]
struct SellLandSinks<'w, 's> {
    /// The window.
    state: Option<ResMut<'w, SellLandState>>,
    /// Its nodes.
    widgets: Option<Res<'w, SellLandWidgets>>,
    /// Who we are (the grid's name).
    identity: Option<Res<'w, SlIdentity>>,
    /// Resident names, for the confirmation.
    avatars: Option<Res<'w, AvatarState>>,
    /// The highlight Show Objects draws.
    selection: Option<ResMut<'w, SelectionSet>>,
    /// The wire.
    wire: Option<ResMut<'w, Messages<SlCommand>>>,
    /// Notices.
    notifications: Option<ResMut<'w, Messages<ShowNotification>>>,
    /// The avatar picker.
    pickers: Option<ResMut<'w, Messages<OpenAvatarPicker>>>,
    /// The window's open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The confirmation's "Anyone".
    translator: Translator<'w>,
}

/// Act on a press of one of the window's buttons.
fn on_sell_land_action(
    press: On<PointerPress>,
    actions: Query<&SellLandAction>,
    disabled: Query<(), With<InteractionDisabled>>,
    mut sinks: SellLandSinks,
) {
    if press.button != PointerButton::Primary || disabled.contains(press.entity) {
        return;
    }
    let Ok(action) = actions.get(press.entity) else {
        return;
    };
    let (Some(mut state), Some(widgets)) = (sinks.state, sinks.widgets) else {
        return;
    };
    match action {
        SellLandAction::Cancel => {
            close(&mut sinks.panels, &widgets);
        }
        SellLandAction::Select => {
            if let Some(mut pickers) = sinks.pickers {
                pickers.write(OpenAvatarPicker::one(press.entity, BUYER_FIELD));
            }
        }
        SellLandAction::ShowObjects => {
            let (Some((scoped, _parcel)), Some(mut wire), Some(mut notifications)) =
                (state.parcel.as_ref(), sinks.wire, sinks.notifications)
            else {
                return;
            };
            if let Some(mut selection) = sinks.selection {
                selection.unhighlight_all();
            }
            wire.write(SlCommand(Command::SelectParcelObjects {
                local_id: *scoped,
                return_type: ParcelReturnType::SELL,
                owner_ids: Vec::new(),
            }));
            notifications.write(ShowNotification::new(OBJECTS_HIGHLIGHTED.name()));
            state.highlighting = true;
        }
        SellLandAction::SetForSale => {
            let Some((scoped, parcel)) = state.parcel.clone() else {
                return;
            };
            let (Some(mut wire), Some(mut notifications)) = (sinks.wire, sinks.notifications)
            else {
                return;
            };
            let update = state.form.update(&parcel, scoped);
            match sale_step(&state.form, &parcel) {
                SaleStep::Incomplete => {}
                SaleStep::Refused => {
                    notifications.write(ShowNotification::new(SALE_PRICE_RESTRICTION));
                }
                SaleStep::Send => {
                    wire.write(SlCommand(Command::UpdateParcel(Box::new(update))));
                    close(&mut sinks.panels, &widgets);
                }
                SaleStep::Confirm { to_anyone } => {
                    let template = if to_anyone {
                        CONFIRM_SALE_TO_ANYONE
                    } else {
                        CONFIRM_SALE
                    };
                    let buyer = match (state.form.sell_to, state.form.buyer, sinks.avatars) {
                        (SellTo::Resident, Some(agent), Some(avatars)) => avatars.label_text(agent),
                        _anyone => sinks.translator.get("sell-land-anyone"),
                    };
                    let grid = sinks.identity.as_deref().map(grid_name).unwrap_or_default();
                    notifications.write(
                        ShowNotification::new(template.name())
                            .arg("LAND_SIZE", parcel.area.0.to_string())
                            .arg("SALE_PRICE", state.form.price.unwrap_or(0).to_string())
                            .arg("NAME", buyer)
                            .arg("CURRENT_GRID", grid),
                    );
                    state.pending = Some((template, update));
                }
            }
        }
    }
}

/// Hide the window.
fn close(panels: &mut Query<&mut UiPanelShown>, widgets: &SellLandWidgets) {
    if let Ok(mut shown) = panels.get_mut(widgets.handle.root)
        && shown.0
    {
        shown.0 = false;
    }
}

/// Send a confirmed sale and close; drop Show Objects' highlight once its
/// notice is answered (`callbackHighlightTransferable`).
fn answer_sale_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    mut state: ResMut<SellLandState>,
    widgets: Option<Res<SellLandWidgets>>,
    mut selection: ResMut<SelectionSet>,
    mut panels: Query<&mut UiPanelShown>,
    mut wire: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        if state.highlighting && response.is_for(OBJECTS_HIGHLIGHTED) {
            state.highlighting = false;
            selection.unhighlight_all();
            continue;
        }
        let Some((template, update)) = state
            .pending
            .take_if(|(template, _update)| response.is_for(*template))
        else {
            continue;
        };
        if response.answer(template) == Some(OkCancel::Ok) {
            wire.write(SlCommand(Command::UpdateParcel(Box::new(update))));
            if let Some(widgets) = widgets.as_deref() {
                close(&mut panels, widgets);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, CircuitId, LindenAmount, ParcelFlags, ParcelInfo, RegionLocalParcelId,
        ScopedParcelId, Uuid,
    };

    use super::{SaleForm, SaleStep, SellObjects, SellTo, per_square_metre, sale_step};

    /// A parcel of `flags`, otherwise About Land's fixture.
    fn parcel(flags: ParcelFlags) -> ParcelInfo {
        let mut parcel = crate::about_land::test_parcel();
        parcel.raw_parcel_flags = flags.bits();
        parcel
    }

    /// A buyer.
    fn buyer() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xB7))
    }

    /// A complete form.
    fn form(price: u64, sell_to: SellTo, objects: SellObjects) -> SaleForm {
        SaleForm {
            price: Some(price),
            sell_to,
            buyer: Some(buyer()),
            objects,
        }
    }

    /// A parcel not for sale opens with nothing chosen; one for sale opens on
    /// its terms.
    #[test]
    fn the_form_opens_on_the_parcels_terms() {
        assert_eq!(
            SaleForm::of(&parcel(ParcelFlags::from_bits(0))),
            SaleForm::default()
        );
        let mut offered = parcel(ParcelFlags::FOR_SALE.union(ParcelFlags::SELL_PARCEL_OBJECTS));
        offered.sale_price = Some(LindenAmount(1500));
        assert_eq!(
            SaleForm::of(&offered),
            SaleForm {
                price: Some(1500),
                sell_to: SellTo::Anyone,
                buyer: None,
                objects: SellObjects::Include,
            }
        );
        offered.auth_buyer_id = Some(buyer());
        assert_eq!(SaleForm::of(&offered).sell_to, SellTo::Resident);
    }

    /// Set Land For Sale waits for a price, a buyer and the objects choice.
    #[test]
    fn the_form_is_complete_with_all_three_steps() {
        assert!(form(10, SellTo::Anyone, SellObjects::Keep).complete());
        assert!(!form(10, SellTo::Unchosen, SellObjects::Keep).complete());
        assert!(!form(10, SellTo::Anyone, SellObjects::Unchosen).complete());
        let mut nobody = form(10, SellTo::Resident, SellObjects::Keep);
        nobody.buyer = None;
        assert!(!nobody.complete());
        let mut no_price = form(10, SellTo::Anyone, SellObjects::Keep);
        no_price.price = None;
        assert!(!no_price.complete());
    }

    /// A sale to anyone at L$0 is refused, a new sale asks the confirmation
    /// for its buyer, and a parcel already for sale is changed at once.
    #[test]
    fn a_sale_is_refused_confirmed_or_sent() {
        let fresh = parcel(ParcelFlags::from_bits(0));
        assert_eq!(
            sale_step(&form(0, SellTo::Anyone, SellObjects::Keep), &fresh),
            SaleStep::Refused
        );
        assert_eq!(
            sale_step(&form(0, SellTo::Resident, SellObjects::Keep), &fresh),
            SaleStep::Confirm { to_anyone: false }
        );
        assert_eq!(
            sale_step(&form(5, SellTo::Anyone, SellObjects::Keep), &fresh),
            SaleStep::Confirm { to_anyone: true }
        );
        let offered = parcel(ParcelFlags::FOR_SALE);
        assert_eq!(
            sale_step(&form(0, SellTo::Anyone, SellObjects::Keep), &offered),
            SaleStep::Send
        );
    }

    /// The update sets the sale on the parcel's record, its objects flag both
    /// ways, and names the buyer only for a sale to one resident.
    #[test]
    fn the_update_carries_the_terms() {
        let scoped = ScopedParcelId::new(CircuitId(3), RegionLocalParcelId(7));
        let record = parcel(ParcelFlags::SELL_PARCEL_OBJECTS.union(ParcelFlags::ALLOW_FLY));
        let kept = form(250, SellTo::Resident, SellObjects::Keep).update(&record, scoped);
        assert!(kept.parcel_flags.contains(ParcelFlags::FOR_SALE));
        assert!(kept.parcel_flags.contains(ParcelFlags::ALLOW_FLY));
        assert!(!kept.parcel_flags.contains(ParcelFlags::SELL_PARCEL_OBJECTS));
        assert_eq!(kept.sale_price, Some(LindenAmount(250)));
        assert_eq!(kept.auth_buyer_id, Some(buyer()));
        let to_anyone = form(250, SellTo::Anyone, SellObjects::Include).update(&record, scoped);
        assert!(
            to_anyone
                .parcel_flags
                .contains(ParcelFlags::SELL_PARCEL_OBJECTS)
        );
        assert_eq!(to_anyone.auth_buyer_id, None);
    }

    /// The rate is to two places, and absent for no area.
    #[test]
    fn the_rate_is_per_square_metre() {
        assert_eq!(per_square_metre(1500, 1024).as_deref(), Some("1.46"));
        assert_eq!(per_square_metre(5, 0), None);
    }
}
