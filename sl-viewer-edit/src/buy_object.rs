//! **Buying an object**: the object pie's `Buy` slice, a left click on an
//! object whose click action is Buy, and the two floaters behind them — **Buy**
//! (an original or a copy of the object) and **Buy Contents**.
//!
//! The flow is the reference's `handle_buy` (`llviewermenu.cpp`), asked of
//! the object's condensed properties rather than of a selection:
//!
//! 1. A request to buy ([`OpenBuyObject`]) asks the grid for the object's
//!    properties family afresh, so the price and sale type bought at are the
//!    ones the object advertises now, not those the pie opened on.
//! 2. When they arrive ([`decide`]): a price above the balance the grid last
//!    stated refuses at once; a sale of the contents opens Buy Contents; any
//!    other sale opens Buy, unless the object is not for sale or its owner
//!    may not transfer it, which says so (`ObjectNotForSale`).
//! 3. Each floater lists the object's contents, which it asks the prim for as
//!    the reference's `requestVOInventory` does, and the price and the owner;
//!    Buy sends `ObjectBuy` to the object's own region at the price and sale
//!    type the properties named, into the Objects folder (Buy) or the root
//!    folder (Buy Contents), as `LLFloaterBuy::onClickBuy` and
//!    `LLFloaterBuyContents::onClickBuy` do. The grid answers as
//!    `book/src/gridspec/economy.md` records.
//!
//! # Where we depart from the reference, on purpose
//!
//! - **Too little L$ is a notice, not the currency floater.** The reference
//!   opens its Buy L$ floater for a price above the balance; this viewer has
//!   no currency purchase yet (`viewer-money-economy-ui`), so it raises
//!   `NotEnoughCurrency` with the object's name and price instead. And where
//!   the balance is not known yet the purchase goes ahead and the grid
//!   decides; the reference reads an unknown balance as L$ 0.
//! - **The Buy title names the object.** The reference's strings
//!   (`title_buy_text`, `title_buy_copy_text`) take a `[NAME]` the code sets
//!   but the strings never use, so its window reads "Buy a copy of"; ours
//!   reads "Buy a copy of Object".
//! - **Wear clothing now follows the purchase's folder** (see
//!   [`sl_viewer_inventory::wear_bought`]).
//!
//! Reference (Firestorm, read-only): `llviewermenu.cpp` (`handle_buy`,
//! `handle_buy_object`, `enable_buy_object`, `for_sale_selection`),
//! `llfloaterbuy.cpp`, `llfloaterbuycontents.cpp`, `floater_buy_object.xml`,
//! `floater_buy_contents.xml`.

use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Activate, ValueChange};
use bevy_flair::style::components::ClassList;
use sl_client_bevy::{
    AgentKey, AssetType, Command, FolderType, GroupKey, InventoryType, LindenAmount, ObjectBuyItem,
    ObjectKey, ObjectPropertiesFamily, OwnerKey, Permissions, Permissions5, SaleType,
    ScopedObjectId, SlCommand, SlEvent, SlIdentity, SlSessionEvent, TaskInventoryItem, Uuid,
};
use sl_viewer_kit::agent_balance::AgentBalance;
use sl_viewer_kit::grid_currency::GridCurrency;
use sl_viewer_notifications::ShowNotification;
use sl_viewer_ui_core::semantic::{Role, Semantic};
use sl_viewer_ui_core::skin::{LIST_ROW_CLASS, LIST_SURFACE_CLASS, text_role};
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems};

use crate::edit_contents::TaskInventoryCache;
use crate::edit_tool::{LABEL_CLASS, TOOL_FONT_SIZE, VALUE_CLASS};
use crate::floater::{FloaterCaps, FloaterHandle, FloaterSpec, spawn_floater};
use crate::i18n::{TransArgs, Translator};
use crate::inventory::item_icon;
use crate::social::groups::GroupsModel;
use crate::ui::{column, row};
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::world_api::AvatarState;
use crate::world_api::rlv_gate::RlvGate;

/// The Buy floater's stable id.
pub const BUY_OBJECT_FLOATER_ID: &str = "buy-object";

/// The Buy Contents floater's stable id.
pub const BUY_CONTENTS_FLOATER_ID: &str = "buy-contents";

/// The template a purchase the agent cannot afford raises.
const NOT_ENOUGH_CURRENCY: &str = "NotEnoughCurrency";

/// The template a purchase of something not for sale raises.
const OBJECT_NOT_FOR_SALE: &str = "ObjectNotForSale";

/// The floaters' text size, the Build floater's.
const FONT_SIZE: f32 = TOOL_FONT_SIZE;

/// Ask to buy the object `full` (its linkset root), whose region-local id is
/// `scoped` — what the pie's Buy and a left click on a Buy object write.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenBuyObject {
    /// The root's region-local id, on its region's circuit.
    pub scoped: ScopedObjectId,
    /// The root's grid-wide id.
    pub full: ObjectKey,
}

// ---------------------------------------------------------------------------
// The rules, pure
// ---------------------------------------------------------------------------

/// The object's sale, read off its properties family: the kind and the price,
/// or `None` when it is not for sale.
#[must_use]
pub fn sale_of(properties: &ObjectPropertiesFamily) -> Option<(SaleType, LindenAmount)> {
    match SaleType::from_code(properties.sale_type) {
        SaleType::NotForSale => None,
        kind => Some((
            kind,
            properties.sale_price.clone().unwrap_or(LindenAmount(0)),
        )),
    }
}

/// Whether the object may be bought — the reference's `enable_buy_object`:
/// it is for sale (`for_sale_selection`: the owner may transfer it, and may
/// copy it when a copy is what is sold) and somebody owns it
/// (`permAnyOwner`). What lights the pie's `Buy`.
#[must_use]
pub fn for_sale(properties: &ObjectPropertiesFamily) -> bool {
    let Some((kind, _price)) = sale_of(properties) else {
        return false;
    };
    let owner = properties.permissions.owner;
    owner.contains(Permissions::TRANSFER)
        && (owner.contains(Permissions::COPY) || kind != SaleType::Copy)
        && !properties.owner.uuid().is_nil()
}

/// Whether `agent` may be given what `permissions` and `owner` describe — the
/// reference's `LLPermissions::allowTransferTo`: its owner may always have it
/// back; anyone else only while the owner's mask lets it be transferred.
#[must_use]
pub fn allows_transfer_to(owner: OwnerKey, permissions: &Permissions5, agent: AgentKey) -> bool {
    owner == OwnerKey::Agent(agent) || permissions.owner.contains(Permissions::TRANSFER)
}

/// What a request to buy comes to, once the object's properties are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuyDecision {
    /// The price is above the balance the grid last stated.
    NotEnoughCurrency {
        /// The price asked.
        price: LindenAmount,
    },
    /// The object is not for sale, or its owner may not transfer it to us.
    NotForSale,
    /// Its contents are for sale: the Buy Contents floater.
    Contents,
    /// It is for sale, the original or a copy: the Buy floater.
    Object,
}

/// The reference's `handle_buy`, in its order: the price against the balance
/// first, then a contents sale (which `handle_buy_contents` does not check
/// further), then whether the object may be bought at all
/// (`handle_buy_object`). A balance not stated yet does not refuse.
#[must_use]
pub fn decide(
    properties: &ObjectPropertiesFamily,
    agent: AgentKey,
    balance: Option<i64>,
) -> BuyDecision {
    let sale = sale_of(properties);
    let price = sale
        .as_ref()
        .map_or(LindenAmount(0), |(_kind, price)| price.clone());
    if let (Ok(asked), Some(balance)) = (i64::try_from(price.0), balance)
        && asked > 0
        && asked > balance
    {
        return BuyDecision::NotEnoughCurrency { price };
    }
    match sale {
        Some((SaleType::Contents, _)) => BuyDecision::Contents,
        Some(_) if allows_transfer_to(properties.owner, &properties.permissions, agent) => {
            BuyDecision::Object
        }
        _ => BuyDecision::NotForSale,
    }
}

/// The Fluent keys of what a next owner may **not** do, in the reference's
/// order — the "(no copy)", "(no modify)", "(no transfer)" a listed name is
/// followed by.
#[must_use]
pub fn next_owner_restrictions(next_owner: Permissions) -> Vec<&'static str> {
    [
        (Permissions::COPY, "buy-no-copy"),
        (Permissions::MODIFY, "buy-no-modify"),
        (Permissions::TRANSFER, "buy-no-transfer"),
    ]
    .into_iter()
    .filter(|(bit, _key)| !next_owner.contains(*bit))
    .map(|(_bit, key)| key)
    .collect()
}

/// One listed line: an icon and the text beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedLine {
    /// The type-icon glyph.
    pub icon: &'static str,
    /// The name, followed by what a next owner may not do.
    pub text: String,
}

/// The name of an item or the object, followed by its next owner's
/// restrictions, each worded through `word`.
fn restricted_name(name: &str, next_owner: Permissions, word: &impl Fn(&str) -> String) -> String {
    let mut text = name.to_owned();
    for key in next_owner_restrictions(next_owner) {
        text.push_str(&word(key));
    }
    text
}

/// Whether a task item is a folder, or of no type — the rows both floaters
/// skip.
const fn is_listed_item(item: &TaskInventoryItem) -> bool {
    !matches!(item.asset_type, AssetType::Folder | AssetType::Other(-1))
}

/// The Buy floater's "Contains:" lines: every item the agent could be given
/// (`LLFloaterBuy::inventoryChanged`).
#[must_use]
pub fn object_contents_lines(
    items: &[TaskInventoryItem],
    agent: AgentKey,
    word: &impl Fn(&str) -> String,
) -> Vec<ListedLine> {
    items
        .iter()
        .filter(|item| is_listed_item(item))
        .filter(|item| allows_transfer_to(item.owner, &item.permissions, agent))
        .map(|item| ListedLine {
            icon: item_icon(item.inv_type),
            text: restricted_name(&item.name, item.permissions.next_owner, word),
        })
        .collect()
}

/// What the Buy Contents floater lists, and whether any of the contents is
/// clothing (`LLFloaterBuyContents::inventoryChanged`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContentsOnSale {
    /// The items a purchase hands over: those their owner may copy and the
    /// agent may be given.
    pub lines: Vec<ListedLine>,
    /// Whether any item is a wearable, which enables Wear clothing now —
    /// counted before the permission filters, as the reference counts.
    pub has_wearables: bool,
}

/// [`ContentsOnSale`] for `items`.
#[must_use]
pub fn contents_on_sale(
    items: &[TaskInventoryItem],
    agent: AgentKey,
    word: &impl Fn(&str) -> String,
) -> ContentsOnSale {
    let listed: Vec<&TaskInventoryItem> =
        items.iter().filter(|item| is_listed_item(item)).collect();
    ContentsOnSale {
        has_wearables: listed
            .iter()
            .any(|item| item.inv_type == InventoryType::Wearable),
        lines: listed
            .into_iter()
            .filter(|item| item.permissions.owner.contains(Permissions::COPY))
            .filter(|item| allows_transfer_to(item.owner, &item.permissions, agent))
            .map(|item| ListedLine {
                icon: item_icon(item.inv_type),
                text: restricted_name(&item.name, item.permissions.next_owner, word),
            })
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// Which floater a purchase is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuyKind {
    /// Buy: an original or a copy.
    Object,
    /// Buy Contents.
    Contents,
}

/// The purchase in progress.
#[derive(Debug, Clone)]
struct Purchase {
    /// The root's region-local id.
    scoped: ScopedObjectId,
    /// The root's properties, read when the purchase was asked for.
    properties: ObjectPropertiesFamily,
    /// The floater it is shown in.
    kind: BuyKind,
}

/// The buy flow's state: the request waiting for its properties, and the
/// purchase shown.
#[derive(Resource, Debug, Default)]
pub struct BuyFlow {
    /// The object whose properties a request to buy is waiting for.
    awaiting: Option<OpenBuyObject>,
    /// The purchase the floaters show.
    shown: Option<Purchase>,
    /// Whether Wear clothing now is ticked.
    wear: bool,
}

/// What a floater's button asks.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
enum BuyButton {
    /// Buy.
    Buy,
    /// Cancel.
    Cancel,
}

/// The two floaters' chrome, and the content each last drew.
#[derive(Resource, Debug)]
struct BuyFloaters {
    /// The Buy floater.
    object: FloaterHandle,
    /// The Buy Contents floater.
    contents: FloaterHandle,
    /// What the shown floater's content was last drawn from, so it is rebuilt
    /// only when that changes.
    drawn: Option<BuyView>,
}

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

/// Registers the buy flow, its two floaters and their buttons.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuyObjectPlugin;

impl Plugin for BuyObjectPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BuyFlow>()
            .init_resource::<AgentBalance>()
            .add_message::<OpenBuyObject>()
            .add_message::<BuyButton>()
            .add_message::<ShowNotification>()
            .add_message::<sl_viewer_inventory::wear_bought::WearBoughtContents>()
            .add_systems(
                Startup,
                spawn_buy_floaters.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    request_buy_properties,
                    answer_buy_request,
                    close_hidden_purchase,
                    draw_buy_floaters,
                    handle_buy_buttons,
                )
                    .chain(),
            );
    }
}

// ---------------------------------------------------------------------------
// The flow
// ---------------------------------------------------------------------------

/// Ask for the properties a request to buy is decided on.
fn request_buy_properties(
    mut requests: MessageReader<OpenBuyObject>,
    mut flow: ResMut<BuyFlow>,
    mut commands: MessageWriter<SlCommand>,
    rlv: RlvGate,
) {
    for request in requests.read() {
        // `@buy` stops a purchase before its window opens, as the reference's
        // `handle_buy` asks `canBuyObject` first.
        if !rlv.allows(|rlv| rlv.can_buy_object()) {
            info!("buy: RLV forbids buying objects");
            continue;
        }
        flow.awaiting = Some(*request);
        commands.write(SlCommand(Command::RequestObjectPropertiesFamily {
            request_flags: 0,
            object_id: request.full,
        }));
    }
}

/// What deciding a request reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct BuyAnswer<'w, 's> {
    /// Who we are.
    identity: Res<'w, SlIdentity>,
    /// The balance the grid last stated.
    balance: Res<'w, AgentBalance>,
    /// The prims' contents, asked for as a floater opens.
    cache: Option<ResMut<'w, TaskInventoryCache>>,
    /// The floaters' chrome.
    floaters: Option<ResMut<'w, BuyFloaters>>,
    /// The floaters' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The refusals.
    notices: MessageWriter<'w, ShowNotification>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
}

/// Decide a request to buy once its properties arrive.
fn answer_buy_request(
    mut events: MessageReader<SlEvent>,
    mut flow: ResMut<BuyFlow>,
    mut answer: BuyAnswer,
) {
    for event in events.read() {
        let SlSessionEvent::ObjectPropertiesFamily { properties } = &event.0 else {
            continue;
        };
        let Some(request) = flow.awaiting else {
            continue;
        };
        if properties.object_id != request.full {
            continue;
        }
        flow.awaiting = None;
        let Some(agent) = answer.identity.agent_id else {
            continue;
        };
        let kind = match decide(properties, agent, answer.balance.linden_dollars()) {
            BuyDecision::NotEnoughCurrency { price } => {
                answer.notices.write(
                    ShowNotification::new(NOT_ENOUGH_CURRENCY)
                        .arg("NAME", properties.name.clone())
                        .arg("PRICE", price.0.to_string()),
                );
                continue;
            }
            BuyDecision::NotForSale => {
                answer
                    .notices
                    .write(ShowNotification::new(OBJECT_NOT_FOR_SALE));
                continue;
            }
            BuyDecision::Contents => BuyKind::Contents,
            BuyDecision::Object => BuyKind::Object,
        };
        flow.shown = Some(Purchase {
            scoped: request.scoped,
            properties: properties.clone(),
            kind,
        });
        flow.wear = false;
        if let Some(cache) = answer.cache.as_mut() {
            cache.request_listing(&mut answer.commands, request.scoped, request.full);
        }
        if let Some(floaters) = answer.floaters.as_mut() {
            floaters.drawn = None;
            let (show, hide) = match kind {
                BuyKind::Object => (floaters.object.root, floaters.contents.root),
                BuyKind::Contents => (floaters.contents.root, floaters.object.root),
            };
            set_shown(&mut answer.panels, show, true);
            set_shown(&mut answer.panels, hide, false);
        }
    }
}

/// Show or hide a floater, touching its state only when it changes.
fn set_shown(panels: &mut Query<&mut UiPanelShown>, floater: Entity, shown: bool) {
    if let Ok(mut panel) = panels.get_mut(floater)
        && panel.0 != shown
    {
        panel.0 = shown;
    }
}

/// Forget a purchase whose floater was closed by its own close button.
fn close_hidden_purchase(
    mut flow: ResMut<BuyFlow>,
    floaters: Option<Res<BuyFloaters>>,
    panels: Query<&UiPanelShown>,
) {
    let (Some(floaters), Some(purchase)) = (floaters, flow.shown.as_ref()) else {
        return;
    };
    let root = match purchase.kind {
        BuyKind::Object => floaters.object.root,
        BuyKind::Contents => floaters.contents.root,
    };
    if panels.get(root).is_ok_and(|shown| !shown.0) {
        flow.shown = None;
    }
}

/// What a press of Buy reads and writes, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct BuyPress<'w, 's> {
    /// The inventory's system folders.
    inventory: Res<'w, crate::inventory::InventoryModel>,
    /// The active group, which the reference's `sendBuy` names.
    groups: Option<Res<'w, GroupsModel>>,
    /// The floaters' chrome.
    floaters: Option<Res<'w, BuyFloaters>>,
    /// The floaters' open state.
    panels: Query<'w, 's, &'static mut UiPanelShown>,
    /// The wire.
    commands: MessageWriter<'w, SlCommand>,
    /// Wear clothing now.
    wear: MessageWriter<'w, sl_viewer_inventory::wear_bought::WearBoughtContents>,
    /// Whether `@buy` arrived while the window was open.
    rlv: RlvGate<'w, 's>,
}

/// Act on Buy and Cancel.
fn handle_buy_buttons(
    mut presses: MessageReader<BuyButton>,
    mut flow: ResMut<BuyFlow>,
    mut press: BuyPress,
) {
    for button in presses.read() {
        let Some(purchase) = flow.shown.take() else {
            continue;
        };
        if let Some(floaters) = press.floaters.as_ref() {
            set_shown(&mut press.panels, floaters.object.root, false);
            set_shown(&mut press.panels, floaters.contents.root, false);
        }
        if *button == BuyButton::Cancel {
            continue;
        }
        if !press.rlv.allows(|rlv| rlv.can_buy_object()) {
            info!("buy: RLV forbids buying objects");
            continue;
        }
        let Some((sale_type, sale_price)) = sale_of(&purchase.properties) else {
            continue;
        };
        let folder = match purchase.kind {
            BuyKind::Object => press.inventory.folder_by_type(FolderType::Object),
            BuyKind::Contents => press.inventory.agent_root(),
        };
        if purchase.kind == BuyKind::Contents && flow.wear {
            press
                .wear
                .write(sl_viewer_inventory::wear_bought::WearBoughtContents {
                    object_name: purchase.properties.name.clone(),
                });
        }
        press.commands.write(SlCommand(Command::BuyObject {
            scope: Some(purchase.scoped.circuit),
            group_id: press
                .groups
                .as_ref()
                .and_then(|groups| groups.active())
                .unwrap_or_else(|| GroupKey::from(Uuid::nil())),
            category_id: folder.map_or_else(Uuid::nil, |folder| folder.uuid()),
            objects: vec![ObjectBuyItem {
                local_id: purchase.scoped.id,
                sale_type,
                sale_price,
            }],
        }));
    }
}

// ---------------------------------------------------------------------------
// The floaters
// ---------------------------------------------------------------------------

/// The Buy floater's [`FloaterSpec`] (`floater_buy_object.xml`).
#[must_use]
pub fn buy_object_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: BUY_OBJECT_FLOATER_ID,
        title: "Buy".to_owned(),
        position: Vec2::new(360.0, 160.0),
        default_size: Some(Vec2::new(280.0, 310.0)),
        min_size: Some(Vec2::new(225.0, 150.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// The Buy Contents floater's [`FloaterSpec`] (`floater_buy_contents.xml`).
#[must_use]
pub fn buy_contents_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: BUY_CONTENTS_FLOATER_ID,
        title: "Buy Contents".to_owned(),
        position: Vec2::new(380.0, 180.0),
        default_size: Some(Vec2::new(280.0, 290.0)),
        min_size: Some(Vec2::new(224.0, 150.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Startup: both floaters' chrome. Their content is drawn when a purchase is
/// shown.
fn spawn_buy_floaters(mut commands: Commands, root: Res<UiRoot>) {
    let object = spawn_floater(&mut commands, root.0, buy_object_floater_spec());
    let contents = spawn_floater(&mut commands, root.0, buy_contents_floater_spec());
    commands.insert_resource(BuyFloaters {
        object,
        contents,
        drawn: None,
    });
}

/// What a floater's content is drawn from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BuyView {
    /// Which floater.
    kind: BuyKind,
    /// The window title.
    title: String,
    /// Buy: the object's own line; Buy Contents: "Object contains:".
    heading: Option<ListedLine>,
    /// The caption above the list (Buy's "Contains:"), if any.
    caption: Option<String>,
    /// The contents lines, or `None` while the listing is on its way.
    lines: Option<Vec<ListedLine>>,
    /// "Buy for L$1 from:" (Buy) or "Buy for L$1 from Owner?" (Buy Contents).
    price_line: String,
    /// Buy's "Owner?" line.
    owner_line: Option<String>,
    /// Whether Wear clothing now is offered (Buy Contents only), and ticked.
    wear: Option<(bool, bool)>,
    /// Whether Buy may be pressed.
    can_buy: bool,
}

/// What drawing a floater reads, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct BuyViewInputs<'w> {
    /// The strings.
    translator: Translator<'w>,
    /// Who we are.
    identity: Res<'w, SlIdentity>,
    /// The grid's money symbol.
    currency: Option<Res<'w, GridCurrency>>,
    /// The prims' contents.
    cache: Option<Res<'w, TaskInventoryCache>>,
    /// Avatar names.
    avatars: Option<Res<'w, AvatarState>>,
    /// Group names.
    groups: Option<Res<'w, GroupsModel>>,
}

impl BuyViewInputs<'_> {
    /// The owner's name, or `None` while it is not known.
    fn owner_name(&self, owner: OwnerKey) -> Option<String> {
        match owner {
            OwnerKey::Agent(agent) => self
                .avatars
                .as_ref()
                .and_then(|avatars| avatars.shown_name_of(agent))
                .map(str::to_owned),
            OwnerKey::Group(group) => self
                .groups
                .as_ref()
                .and_then(|groups| groups.group_name(group))
                .map(str::to_owned),
        }
    }

    /// The view of `purchase`, with Wear clothing now ticked as `wear`.
    fn view(&self, purchase: &Purchase, wear: bool) -> BuyView {
        let properties = &purchase.properties;
        let word = |key: &str| self.translator.get(key);
        let agent = self
            .identity
            .agent_id
            .unwrap_or_else(|| AgentKey::from(Uuid::nil()));
        let symbol = self
            .currency
            .as_ref()
            .map_or_else(|| "L$".to_owned(), |currency| currency.symbol().to_owned());
        let price = sale_of(properties).map_or(0, |(_kind, price)| price.0);
        let owner = self
            .owner_name(properties.owner)
            .unwrap_or_else(|| self.translator.get("buy-owner-loading"));
        let listing = self
            .cache
            .as_ref()
            .and_then(|cache| cache.listing(&properties.object_id));
        let amount = TransArgs::new()
            .text("currency", &symbol)
            .text("amount", &price.to_string());
        match purchase.kind {
            BuyKind::Object => BuyView {
                kind: BuyKind::Object,
                title: self.translator.format(
                    if SaleType::from_code(properties.sale_type) == SaleType::Original {
                        "buy-object-title"
                    } else {
                        "buy-object-copy-title"
                    },
                    &TransArgs::new().text("name", &properties.name),
                ),
                heading: Some(ListedLine {
                    icon: item_icon(InventoryType::Object),
                    text: restricted_name(
                        &properties.name,
                        properties.permissions.next_owner,
                        &word,
                    ),
                }),
                caption: Some(self.translator.get("buy-object-contains")),
                lines: listing.map(|items| object_contents_lines(items, agent, &word)),
                price_line: self.translator.format("buy-object-price", &amount),
                owner_line: Some(
                    self.translator
                        .format("buy-object-owner", &TransArgs::new().text("name", &owner)),
                ),
                wear: None,
                can_buy: true,
            },
            BuyKind::Contents => {
                let on_sale = listing.map(|items| contents_on_sale(items, agent, &word));
                BuyView {
                    kind: BuyKind::Contents,
                    title: self.translator.get("buy-contents-title"),
                    heading: None,
                    caption: Some(self.translator.format(
                        "buy-contents-contains",
                        &TransArgs::new().text("name", &properties.name),
                    )),
                    can_buy: on_sale.as_ref().is_some_and(|sale| !sale.lines.is_empty()),
                    wear: Some((
                        on_sale.as_ref().is_some_and(|sale| sale.has_wearables),
                        wear,
                    )),
                    lines: on_sale.map(|sale| sale.lines),
                    price_line: self
                        .translator
                        .format("buy-contents-price", &amount.text("name", &owner)),
                    owner_line: None,
                }
            }
        }
    }
}

/// Redraw the shown floater's content when what it shows changed.
fn draw_buy_floaters(
    mut commands: Commands,
    flow: Res<BuyFlow>,
    floaters: Option<ResMut<BuyFloaters>>,
    inputs: BuyViewInputs,
    children: Query<&Children>,
    mut texts: Query<&mut Text>,
) {
    let (Some(mut floaters), Some(purchase)) = (floaters, flow.shown.as_ref()) else {
        return;
    };
    let view = inputs.view(purchase, flow.wear);
    if floaters.drawn.as_ref() == Some(&view) {
        return;
    }
    let handle = match view.kind {
        BuyKind::Object => floaters.object,
        BuyKind::Contents => floaters.contents,
    };
    if let Ok(mut title) = texts.get_mut(handle.title_text)
        && title.0 != view.title
    {
        title.0.clone_from(&view.title);
    }
    for child in children.get(handle.content).into_iter().flatten() {
        commands.entity(*child).despawn();
    }
    spawn_buy_content(&mut commands, handle.content, FONT_SIZE, &view);
    floaters.drawn = Some(view);
}

/// Spawn a line of text at `font_size`, in `color`.
fn spawn_line(
    commands: &mut Commands,
    parent: Entity,
    text: &str,
    font_size: f32,
    name: &str,
) -> Entity {
    commands
        .spawn((
            Text::new(text),
            UiFont::Sans.at(font_size),
            TextColor(SkinPalette::FALLBACK.text_primary),
            ClassList::new_with_classes([LABEL_CLASS]),
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            Pickable::IGNORE,
            Name::new(name.to_owned()),
            ChildOf(parent),
        ))
        .id()
}

/// Spawn one list row: the icon, and the line beside it, which names the row.
fn spawn_listed_row(
    commands: &mut Commands,
    list: Entity,
    line: &ListedLine,
    font_size: f32,
    index: usize,
) {
    let row_node = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..row(Val::Px(4.0))
            },
            ClassList::new_with_classes([LIST_ROW_CLASS]),
            Name::new(format!("buy-row:{index}")),
            ChildOf(list),
        ))
        .id();
    commands.spawn((
        Text::new(line.icon),
        UiFont::Sans.at(font_size),
        TextColor(SkinPalette::FALLBACK.text_primary),
        ClassList::new_with_classes([VALUE_CLASS]),
        Node {
            min_width: Val::Px(16.0),
            flex_shrink: 0.0,
            ..default()
        },
        Pickable::IGNORE,
        ChildOf(row_node),
    ));
    let label = commands
        .spawn((
            Text::new(line.text.clone()),
            UiFont::Sans.at(font_size),
            TextColor(SkinPalette::FALLBACK.text_primary),
            ClassList::new_with_classes([VALUE_CLASS]),
            Node {
                flex_shrink: 1.0,
                min_width: Val::Px(0.0),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(row_node),
        ))
        .id();
    commands
        .entity(row_node)
        .insert(Semantic::new(Role::ListItem).labelled_by(label));
}

/// Spawn a scrolling list of `lines`, or a "loading" line while they are on
/// their way, `grow` sharing out the floater's spare height.
fn spawn_listed(
    commands: &mut Commands,
    parent: Entity,
    lines: Option<&[ListedLine]>,
    font_size: f32,
    name: &str,
    grow: f32,
) {
    let list = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: grow,
                min_height: Val::Px(font_size * 2.0),
                overflow: Overflow::scroll_y(),
                padding: UiRect::all(Val::Px(2.0)),
                ..column(Val::Px(2.0))
            },
            ClassList::new_with_classes([LIST_SURFACE_CLASS]),
            Semantic::new(Role::List).name_key(name.to_owned()),
            Name::new(name.to_owned()),
            ChildOf(parent),
        ))
        .id();
    match lines {
        Some(lines) => {
            for (index, line) in lines.iter().enumerate() {
                spawn_listed_row(commands, list, line, font_size, index);
            }
        }
        None => {
            commands.spawn((
                Text::default(),
                crate::i18n::Translated::new("buy-loading"),
                UiFont::Sans.at(font_size),
                text_role(SkinPalette::FALLBACK.text_disabled),
                Pickable::IGNORE,
                ChildOf(list),
            ));
        }
    }
}

/// Spawn a floater button that writes `press`.
fn spawn_buy_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    press: BuyButton,
    enabled: bool,
    tab_index: i32,
    font_size: f32,
) {
    let button = ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(UiLabel::key(label_key), format!("buy-button:{label_key}"))
            .kind(ButtonKind::Headless)
            .tab_index(tab_index)
            .label_color(SkinPalette::FALLBACK.text_primary)
            .label_class(VALUE_CLASS)
            .font_size(font_size),
    )
    .button;
    if !enabled {
        commands.entity(button).insert(InteractionDisabled);
    }
    commands.entity(button).observe(
        move |_activate: On<Activate>, presses: Option<MessageWriter<BuyButton>>| {
            // Absent only in the gallery, whose specimen buys nothing.
            if let Some(mut presses) = presses {
                presses.write(press);
            }
        },
    );
}

/// Spawn a floater's content from `view` into `parent`. Shared by the live
/// floaters and their specimens.
fn spawn_buy_content(commands: &mut Commands, parent: Entity, font_size: f32, view: &BuyView) {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                ..column(Val::Px(4.0))
            },
            Name::new("buy-content"),
            ChildOf(parent),
        ))
        .id();
    if let Some(heading) = &view.heading {
        spawn_listed(
            commands,
            content,
            Some(core::slice::from_ref(heading)),
            font_size,
            "buy-object-list",
            0.0,
        );
    }
    if let Some(caption) = &view.caption {
        spawn_line(commands, content, caption, font_size, "buy-contains");
    }
    spawn_listed(
        commands,
        content,
        view.lines.as_deref(),
        font_size,
        "buy-item-list",
        1.0,
    );
    spawn_line(commands, content, &view.price_line, font_size, "buy-price");
    if let Some(owner) = &view.owner_line {
        spawn_line(commands, content, owner, font_size, "buy-owner");
    }
    if let Some((offered, ticked)) = view.wear {
        let checkbox = spawn_checkbox(
            commands,
            content,
            &CheckboxSpec {
                element: "buy-wear",
                label: "buy-contents-wear".to_owned(),
                tab_index: 1,
                font_size,
                translate_label: true,
            },
        )
        .checkbox;
        if ticked {
            commands.entity(checkbox).insert(bevy::ui::Checked);
        }
        if !offered {
            commands.entity(checkbox).insert(InteractionDisabled);
        }
        commands.entity(checkbox).observe(
            |change: On<ValueChange<bool>>, flow: Option<ResMut<BuyFlow>>| {
                if let Some(mut flow) = flow {
                    flow.wear = change.value;
                }
            },
        );
    }
    let buttons = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::FlexEnd,
                ..row(Val::Px(5.0))
            },
            Name::new("buy-buttons"),
            ChildOf(content),
        ))
        .id();
    spawn_buy_button(
        commands,
        buttons,
        "buy-button-buy",
        BuyButton::Buy,
        view.can_buy,
        2,
        font_size,
    );
    spawn_buy_button(
        commands,
        buttons,
        "buy-button-cancel",
        BuyButton::Cancel,
        true,
        3,
        font_size,
    );
}

/// A sample line for a specimen.
fn sample_line(
    cx: &crate::ui_element::ElementCx,
    inv_type: InventoryType,
    text: &str,
) -> ListedLine {
    ListedLine {
        icon: item_icon(inv_type),
        text: cx.text(text),
    }
}

/// The Buy floater's specimen: a copy of an object holding a script and a
/// notecard, from its owner.
pub fn spawn_buy_object_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let view = BuyView {
        kind: BuyKind::Object,
        title: cx.text("Buy a copy of Object"),
        heading: Some(sample_line(
            &cx,
            InventoryType::Object,
            "Object (no modify)",
        )),
        caption: Some(cx.text("Contains:")),
        lines: Some(vec![
            sample_line(&cx, InventoryType::Script, "New Script"),
            sample_line(&cx, InventoryType::Notecard, "Read me (no transfer)"),
        ]),
        price_line: cx.text("Buy for L$10 from:"),
        owner_line: Some(cx.text("Resident Owner?")),
        wear: None,
        can_buy: true,
    };
    spawn_buy_content(commands, parent, cx.font_size, &view);
    parent
}

/// The Buy Contents floater's specimen: a box of clothing.
pub fn spawn_buy_contents_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let view = BuyView {
        kind: BuyKind::Contents,
        title: cx.text("Buy Contents"),
        heading: None,
        caption: Some(cx.text("Outfit box contains:")),
        lines: Some(vec![
            sample_line(&cx, InventoryType::Wearable, "Shirt"),
            sample_line(&cx, InventoryType::Wearable, "Pants (no copy)"),
        ]),
        price_line: cx.text("Buy for L$25 from Resident Owner?"),
        owner_line: None,
        wear: Some((true, false)),
        can_buy: true,
    };
    spawn_buy_content(commands, parent, cx.font_size, &view);
    parent
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// The agent buying.
    fn buyer() -> AgentKey {
        AgentKey::from(Uuid::from_u128(1))
    }

    /// The seller.
    fn seller() -> AgentKey {
        AgentKey::from(Uuid::from_u128(2))
    }

    /// A mask of `bits`.
    fn mask(bits: &[Permissions]) -> Permissions {
        bits.iter().fold(Permissions::NONE, |mask, bit| mask | *bit)
    }

    /// The seller's object, for sale as `sale` at `price`, its owner holding
    /// `owner`.
    fn offered(sale: SaleType, price: u64, owner: Permissions) -> ObjectPropertiesFamily {
        ObjectPropertiesFamily {
            request_flags: 0,
            object_id: ObjectKey::from(Uuid::from_u128(3)),
            owner: OwnerKey::Agent(seller()),
            group: None,
            permissions: Permissions5 {
                owner,
                ..Permissions5::empty()
            },
            ownership_cost: LindenAmount(0),
            sale_type: sale.to_code(),
            sale_price: (sale != SaleType::NotForSale).then_some(LindenAmount(price)),
            category: 0,
            last_owner_id: Uuid::nil(),
            name: "Object".to_owned(),
            description: String::new(),
        }
    }

    /// The reference's `for_sale_selection` and `permAnyOwner`.
    #[test]
    fn for_sale_follows_the_reference() {
        let all = mask(&[
            Permissions::COPY,
            Permissions::MODIFY,
            Permissions::TRANSFER,
        ]);
        let no_copy = mask(&[Permissions::MODIFY, Permissions::TRANSFER]);
        let no_transfer = mask(&[Permissions::COPY, Permissions::MODIFY]);
        assert!(for_sale(&offered(SaleType::Copy, 0, all)));
        assert!(for_sale(&offered(SaleType::Original, 10, no_copy)));
        assert!(for_sale(&offered(SaleType::Contents, 10, no_copy)));
        assert!(
            !for_sale(&offered(SaleType::Copy, 0, no_copy)),
            "a copy of what its owner may not copy is not for sale"
        );
        assert!(
            !for_sale(&offered(SaleType::Original, 0, no_transfer)),
            "what its owner may not transfer is not for sale"
        );
        assert!(!for_sale(&offered(SaleType::NotForSale, 0, all)));
        let mut unowned = offered(SaleType::Copy, 0, all);
        unowned.owner = OwnerKey::Agent(AgentKey::from(Uuid::nil()));
        assert!(!for_sale(&unowned), "an object nobody owns is not for sale");
    }

    /// `handle_buy`'s order: the balance first, then contents, then whether it
    /// may be bought.
    #[test]
    fn a_request_to_buy_is_decided_in_the_references_order() {
        let all = mask(&[
            Permissions::COPY,
            Permissions::MODIFY,
            Permissions::TRANSFER,
        ]);
        assert_eq!(
            decide(&offered(SaleType::Copy, 10, all), buyer(), Some(5)),
            BuyDecision::NotEnoughCurrency {
                price: LindenAmount(10)
            }
        );
        assert_eq!(
            decide(&offered(SaleType::Copy, 10, all), buyer(), None),
            BuyDecision::Object,
            "a balance not stated yet leaves it to the grid"
        );
        assert_eq!(
            decide(&offered(SaleType::Copy, 0, all), buyer(), Some(0)),
            BuyDecision::Object,
            "a free object is bought with no L$"
        );
        assert_eq!(
            decide(&offered(SaleType::Contents, 10, all), buyer(), Some(10)),
            BuyDecision::Contents
        );
        assert_eq!(
            decide(&offered(SaleType::NotForSale, 0, all), buyer(), Some(10)),
            BuyDecision::NotForSale
        );
        let no_transfer = mask(&[Permissions::COPY]);
        assert_eq!(
            decide(&offered(SaleType::Original, 0, no_transfer), buyer(), None),
            BuyDecision::NotForSale
        );
    }

    /// A task item named `name` of `inv_type`, owned by the seller with
    /// `owner` and passing `next_owner` on.
    fn item(
        name: &str,
        inv_type: InventoryType,
        owner: Permissions,
        next_owner: Permissions,
    ) -> TaskInventoryItem {
        TaskInventoryItem {
            item_id: sl_client_bevy::InventoryKey::from(Uuid::new_v4()),
            parent_task: ObjectKey::from(Uuid::from_u128(3)),
            permissions: Permissions5 {
                owner,
                next_owner,
                ..Permissions5::empty()
            },
            creator_id: seller(),
            last_owner_id: seller(),
            owner: OwnerKey::Agent(seller()),
            group: None,
            group_owned: false,
            asset_id: None,
            asset_type: if inv_type == InventoryType::Wearable {
                AssetType::Clothing
            } else {
                AssetType::ScriptText
            },
            inv_type,
            flags: 0,
            sale_type: SaleType::NotForSale,
            sale_price: LindenAmount(0),
            name: name.to_owned(),
            description: String::new(),
            creation_date: 0,
        }
    }

    /// The restriction keys worded as the keys themselves.
    fn word(key: &str) -> String {
        format!(" [{key}]")
    }

    /// Buy lists what the agent could be given, with what a next owner may
    /// not do; Buy Contents only what its owner may also copy, and offers
    /// Wear clothing now for any wearable.
    #[test]
    fn the_floaters_list_what_a_purchase_hands_over() {
        let all = mask(&[
            Permissions::COPY,
            Permissions::MODIFY,
            Permissions::TRANSFER,
        ]);
        let no_copy = mask(&[Permissions::MODIFY, Permissions::TRANSFER]);
        let mut folder = item("folder", InventoryType::Script, all, all);
        folder.asset_type = AssetType::Folder;
        let items = [
            item("script", InventoryType::Script, all, no_copy),
            item(
                "kept",
                InventoryType::Script,
                mask(&[Permissions::COPY]),
                all,
            ),
            item("shirt", InventoryType::Wearable, no_copy, all),
            folder,
        ];
        let texts = |lines: &[ListedLine]| -> Vec<String> {
            lines.iter().map(|line| line.text.clone()).collect()
        };
        assert_eq!(
            texts(&object_contents_lines(&items, buyer(), &word)),
            vec!["script [buy-no-copy]".to_owned(), "shirt".to_owned()]
        );
        let on_sale = contents_on_sale(&items, buyer(), &word);
        assert_eq!(
            texts(&on_sale.lines),
            vec!["script [buy-no-copy]".to_owned()]
        );
        assert!(
            on_sale.has_wearables,
            "a wearable counts even when it is not handed over"
        );
    }

    /// The restrictions come in the reference's order.
    #[test]
    fn next_owner_restrictions_read_in_order() {
        assert_eq!(
            next_owner_restrictions(Permissions::NONE),
            vec!["buy-no-copy", "buy-no-modify", "buy-no-transfer"]
        );
        assert_eq!(
            next_owner_restrictions(mask(&[Permissions::COPY, Permissions::TRANSFER])),
            vec!["buy-no-modify"]
        );
    }
}
