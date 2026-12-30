//! Item **Properties** and per-type **Open** previews
//! (`viewer-inventory-open-and-properties`): the item-properties floater —
//! name / description editing, creator / owner / acquired, the permission
//! toggles and sale settings, written back via `UpdateInventoryItem` — and
//! the small per-type preview floaters behind the context menu's Open:
//! a notecard reader, a texture / snapshot preview, and an animation preview
//! (play in-world / stop). A landmark's Open forwards to the full About
//! Landmark floater (`crate::about_landmark`).
//!
//! # Layout follows the Vintage skin
//!
//! The properties floater mirrors the **legacy single-window** layout the
//! Vintage skin keeps (`floater_inventory_item_properties.xml`,
//! `llfloaterproperties.cpp`) — one flat page, no thumbnail control — rather
//! than the default skin's sidepanel.
//!
//! # Rebuilt per open
//!
//! Each floater's content is torn down and rebuilt when it opens on an item
//! (the picker-list pattern), so the fields carry the item's values as their
//! initial text and nothing needs a programmatic text-set API. Name /
//! description commit on `Enter`; the permission / sale toggles commit
//! immediately on click.
//!
//! # One properties window per item
//!
//! The properties floater is a **keyed floater** ([`FloaterKey`]): inspecting a
//! second item opens a second window rather than re-pointing the first, so two
//! items' permissions can be compared side by side (the reference registers
//! `LLFloaterProperties` per item id). Each window's item and field entities
//! are components on it, and a permission toggle repaints **its** window by
//! re-opening on the updated snapshot — which is why an open on an item that
//! is already up rebuilds rather than merely raising, unlike the asset editors
//! where a rebuild would discard unsaved text.
//!
//! # One preview window per asset
//!
//! The two per-type **previews** are keyed the same way, by the **asset** they
//! show rather than by the item pointing at it: comparing two textures side by
//! side is the ordinary reason to open one, and a singleton answers a second
//! Open by throwing the first texture away. Two items sharing one asset — a
//! copied texture, a landmark's snapshot — are the same picture, so they share
//! a window.
//!
//! Re-opening an asset already up only **raises** it: the fetch it started is
//! either still in flight or already drawn, and starting it again would replace
//! a decoded image with "(loading)".
//!
//! Two animation previews do not fight over the avatar. Play sends
//! `PlayAnimation` for **that window's** animation and Stop stops that one; an
//! avatar plays as many animations at once as it is told to, so two open
//! previews are two independent controls rather than one shared transport.
//!
//! Reference (Firestorm, read-only): `llfloaterproperties.cpp`,
//! `skins/vintage/xui/en/floater_inventory_item_properties.xml`,
//! `llpreview{notecard,texture,anim}.cpp`, "About Landmark".

use crate::skin_palette::SkinPalette;
use bevy::input_focus::InputFocus;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy::ui::{Checked, InteractionDisabled};
use bevy::ui_widgets::ValueChange;
use sl_client_bevy::{
    AnimationKey, AssetKey, Command, InventoryItem, InventoryKey, InventoryType, ItemInfo,
    LindenAmount, Permissions, SaleInfo, SaleType, SettingsKind, SlCommand, SlIdentity, TextureKey,
    TransactionId, Uuid,
};

use crate::floater::{
    Floater, FloaterCaps, FloaterKey, FloaterSpec, FloaterSystems, KeyedFloaterOpen, KeyedFloaters,
    host_floater,
};
use crate::i18n::Translated;
use crate::inventory::query_folder_page;
use crate::ui::row;
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonSpec, LabeledRowSpec, UiLabel};
use crate::world_api::ui_texture::{PendingUiTexture, UiTexturePlugin};
use sl_viewer_ui_core::skin::text_role;

/// The chrome font size, in logical pixels.
const PROPS_FONT_SIZE: f32 = 14.0;

/// The label colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dimmer secondary label.
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A button's background colour.
const BUTTON_BACKGROUND: Color = Color::srgb(0.13, 0.15, 0.20);
/// A button's border colour.
const BUTTON_BORDER: Color = Color::srgb(0.34, 0.40, 0.52);

/// The price a **newly offered** item starts at, in L$, when its own price is
/// unreadable — only reached if the field holds something unparsable, since an
/// item now always carries a price of its own (`SaleInfo`).
const DEFAULT_SALE_PRICE: u64 = 10;

/// The texture preview's largest edge, in logical pixels.
const TEXTURE_PREVIEW_EDGE: f32 = 256.0;

// ---------------------------------------------------------------------------
// Messages.
// ---------------------------------------------------------------------------

/// Open the properties floater on an item.
#[derive(Message, Debug, Clone)]
pub(crate) struct OpenItemProperties {
    /// The item to show.
    pub(crate) item: ItemInfo,
}

/// Open the per-type preview for an item (the context menu's Open).
#[derive(Message, Debug, Clone)]
pub struct OpenItemPreview {
    /// The item to preview.
    pub item: ItemInfo,
}

/// Whether this viewer has a preview for an item's type — gates the context
/// menu's Open entry.
pub(crate) const fn previewable(inv_type: InventoryType) -> bool {
    matches!(
        inv_type,
        InventoryType::Notecard
            | InventoryType::Script
            | InventoryType::Texture
            | InventoryType::Snapshot
            | InventoryType::Landmark
            | InventoryType::Animation
            | InventoryType::Settings
    )
}

// ---------------------------------------------------------------------------
// Properties floater.
// ---------------------------------------------------------------------------

/// One open properties window's live state — a **component on the window**,
/// since the floater opens per item ([`FloaterKey`]): the item shown, with the
/// editable permission / sale bits as currently displayed.
#[derive(Component, Debug)]
pub(crate) struct ItemPropertiesState {
    /// The item this window shows (as last received). Always set — the window
    /// exists because an item was opened — but kept as an `Option` because a
    /// toggle takes it apart and puts an updated snapshot back.
    item: Option<ItemInfo>,
}

/// One properties window's entity handles — a component beside its
/// [`ItemPropertiesState`], so two open items keep their own fields.
#[derive(Component)]
pub(crate) struct ItemPropertiesUi {
    /// The rebuilt-per-open content column.
    content: Entity,
    /// The name field (rebuilt per open; nil when read-only).
    name_field: Option<Entity>,
    /// The description field.
    desc_field: Option<Entity>,
    /// The sale-price field.
    price_field: Option<Entity>,
}

/// A permission / sale toggle in the properties floater, naming what it
/// flips.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum PropsToggle {
    /// Share with the set group (group mask modify/copy/move).
    ShareWithGroup,
    /// Allow anyone to copy (everyone mask copy).
    EveryoneCopy,
    /// Next owner may modify.
    NextModify,
    /// Next owner may copy.
    NextCopy,
    /// Next owner may transfer.
    NextTransfer,
    /// The item is for sale.
    ForSale,
    /// Cycle the sale type (Original → Copy → Contents).
    SaleType,
}

/// The plugin owning the properties floater and the preview floaters.
#[derive(Debug)]
pub struct InventoryPropertiesPlugin;

impl Plugin for InventoryPropertiesPlugin {
    /// Register messages and systems.
    ///
    /// Nothing is spawned at `Startup`: every window this plugin owns — the
    /// properties floater and both previews — opens per subject, so the open
    /// system spawns the instance and builds its content.
    fn build(&self, app: &mut App) {
        crate::ui_spinner::ensure_spinner_widget(app);
        if !app.is_plugin_added::<UiTexturePlugin>() {
            app.add_plugins(UiTexturePlugin);
        }
        app.add_message::<OpenItemProperties>()
            .add_message::<OpenItemPreview>()
            .add_systems(
                Update,
                (
                    // After the manager's command pass — see `FloaterSystems`:
                    // the inventory row that opens a properties window also
                    // raises the inventory floater it sits in, and the later
                    // raise wins. Both open systems say so themselves rather
                    // than inheriting it from a neighbour in the chain.
                    open_properties.after(FloaterSystems::Commands),
                    commit_text_edits.run_if(any_with_component::<ItemPropertiesState>),
                    open_previews.after(FloaterSystems::Commands),
                )
                    .chain(),
            );
    }
}

/// The Item Properties floater's [`FloaterSpec`] — shared with the `FLOATERS`
/// registry, so the swept window is the one the viewer spawns.
#[must_use]
pub fn item_properties_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: "item-properties",
        title: "Item Properties".to_owned(),
        position: Vec2::new(360.0, 90.0),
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

/// The texture-preview floater's [`FloaterSpec`], for the `FLOATERS` registry.
#[must_use]
pub fn texture_preview_floater_spec() -> FloaterSpec {
    preview_floater_spec("preview-texture", "Texture")
}

/// The animation-preview floater's [`FloaterSpec`], for the `FLOATERS` registry.
#[must_use]
pub fn animation_preview_floater_spec() -> FloaterSpec {
    preview_floater_spec("preview-animation", "Animation")
}

/// One preview floater's [`FloaterSpec`]. The two previews differ only in their
/// id and title, so the shell is written once and named twice — once per
/// registry entry, because a registry entry is a window and there are two of
/// them.
fn preview_floater_spec(id: &'static str, title: &str) -> FloaterSpec {
    FloaterSpec {
        id,
        title: title.to_owned(),
        position: Vec2::new(420.0, 120.0),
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

/// The [`FloaterKey`] of the window showing `item`'s properties — one window
/// per inventory item, keyed by its id. A [`FloaterKey`] persists nothing,
/// so nothing is persisted: a stored rectangle per item ever inspected would
/// grow the settings file without bound.
fn properties_key(item: InventoryKey) -> FloaterKey {
    FloaterKey::subject(&item)
}

/// What a properties window is filled from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): our own agent and the name
/// mirror the owner / creator lines are resolved through, and the hierarchy a
/// rebuilt tab is torn down along.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct PropertiesSources<'w, 's> {
    /// Our own agent, which decides what is editable.
    identity: Res<'w, SlIdentity>,
    /// The name mirror, for the owner and creator lines.
    avatars: Res<'w, crate::world_api::AvatarState>,
    /// Hierarchy links, for tearing a rebuilt tab down.
    children: Query<'w, 's, &'static Children>,
}

/// The hierarchy a properties press is resolved through, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the parent links walked from
/// the pressed toggle up to its floater, and the floaters themselves.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct PropertiesHost<'w, 's> {
    /// Parent links, walked from the toggle to its window.
    parents: Query<'w, 's, &'static ChildOf>,
    /// The windows, so the walk knows when it has arrived.
    floaters: Query<'w, 's, (Entity, &'static Floater)>,
}

/// Open (or repaint) an item's properties window.
///
/// Every open of the frame is honoured, and an item already on screen is
/// **rebuilt** rather than merely raised — unlike the asset editors, where a
/// re-open would discard unsaved text. Here the re-open *is* the repaint: a
/// permission toggle sends its update and re-opens the floater on the new
/// snapshot, which is how every checkbox in the window follows the change.
fn open_properties(
    mut opens: MessageReader<OpenItemProperties>,
    mut floaters: KeyedFloaters,
    mut windows: Query<(&mut ItemPropertiesState, &mut ItemPropertiesUi)>,
    sources: PropertiesSources,
    mut commands: Commands,
    mut sl_commands: MessageWriter<SlCommand>,
) {
    let PropertiesSources {
        identity,
        avatars,
        children,
    } = sources;
    for open in opens.read().cloned() {
        let item = open.item;
        let opened = floaters.open(item_properties_floater_spec(), properties_key(item.item_id));
        match opened {
            KeyedFloaterOpen::Spawned(handle) => {
                // A fresh window: its content is built straight into the chrome
                // handle, and the fields it hands back are its first `ItemPropertiesUi`.
                commands
                    .entity(handle.title_text)
                    .insert(Translated::new("item-properties-title"));
                let fields = build_properties_content(
                    &mut commands,
                    handle.content,
                    &item,
                    &identity,
                    &avatars,
                    &mut sl_commands,
                );
                commands.entity(handle.root).insert((
                    ItemPropertiesState {
                        item: Some(item.clone()),
                    },
                    ItemPropertiesUi {
                        content: handle.content,
                        name_field: fields.name,
                        desc_field: fields.description,
                        price_field: fields.price,
                    },
                ));
            }
            KeyedFloaterOpen::Existing(window) => {
                let Ok((mut state, mut ui)) = windows.get_mut(window) else {
                    continue;
                };
                state.item = Some(item.clone());
                // Tear the old content down and repaint from the new snapshot.
                if let Ok(existing) = children.get(ui.content) {
                    for child in existing.iter().collect::<Vec<_>>() {
                        commands.entity(child).despawn();
                    }
                }
                let fields = build_properties_content(
                    &mut commands,
                    ui.content,
                    &item,
                    &identity,
                    &avatars,
                    &mut sl_commands,
                );
                ui.name_field = fields.name;
                ui.desc_field = fields.description;
                ui.price_field = fields.price;
            }
        }
    }
}

/// Which of a properties window's controls a given item lets the agent touch.
///
/// The reference computes exactly these from the item's permission masks
/// (`LLFloaterProperties::refresh`), and each one is about a *different* bit —
/// so a single "is it mine" flag, which is what this floater used to gate
/// everything on, offered controls that could not do what they promised. The
/// masks are the item's own: `owner` is what the agent may do with it now,
/// `base` what the creator ever permitted, `next_owner` what the next owner
/// gets.
#[expect(
    clippy::struct_excessive_bools,
    reason = "seven independent yes/no answers, one per control the window offers — which is \
              the whole point: collapsing them is exactly the bug this type fixed, and a \
              bitflags newtype would only obscure which control each answer is about"
)]
#[derive(Debug, Clone, Copy)]
struct PermissionGates {
    /// The item's name and description may be edited (the agent may modify it).
    modifiable: bool,
    /// The group-share toggle is live.
    share_with_group: bool,
    /// The anyone-copy toggle is live: you cannot let anyone copy what you may
    /// not copy **and** pass on.
    everyone_copy: bool,
    /// The sale row (For Sale, its type, its price) is live: selling is passing
    /// the item on, so it needs transfer.
    sale: bool,
    /// The next-owner modify toggle is live — bounded by what the creator
    /// permitted, not by what this owner happens to hold.
    next_modify: bool,
    /// The next-owner copy toggle is live (likewise the creator's bound).
    next_copy: bool,
    /// The next-owner transfer toggle is live — the reference gates it on the
    /// next owner's *copy* bit, since forbidding transfer only means something
    /// for an item they can copy.
    next_transfer: bool,
}

impl PermissionGates {
    /// Read the gates off `item`, for an agent who does (`owned`) or does not
    /// own it. A non-owner touches nothing.
    const fn of(item: &ItemInfo, owned: bool) -> Self {
        let owner = item.permissions.owner;
        let base = item.permissions.base;
        let next = item.permissions.next_owner;
        let modifiable = owned && owner.contains(Permissions::MODIFY);
        // Selling hands the item on, so the whole sale / next-owner block
        // needs the transfer right as well as modify.
        let sale = modifiable && owner.contains(Permissions::TRANSFER);
        Self {
            modifiable,
            share_with_group: modifiable,
            everyone_copy: modifiable
                && owner.contains(Permissions::COPY)
                && owner.contains(Permissions::TRANSFER),
            sale,
            next_modify: sale && base.contains(Permissions::MODIFY),
            next_copy: sale && base.contains(Permissions::COPY),
            next_transfer: sale && next.contains(Permissions::COPY),
        }
    }
}

/// The editable fields a properties repaint spawned, handed back so the window
/// can read them on a commit.
#[derive(Debug, Default, Clone, Copy)]
struct PropertiesFields {
    /// The name field, when the item is the agent's own (else read-only).
    name: Option<Entity>,
    /// The description field.
    description: Option<Entity>,
    /// The sale-price field.
    price: Option<Entity>,
}

/// Build one properties window's content under `content` from `item`: the name
/// / description rows, the creator / owner / dates block, the permission
/// checkboxes and the sale row.
fn build_properties_content(
    commands: &mut Commands,
    content: Entity,
    item: &ItemInfo,
    identity: &SlIdentity,
    avatars: &crate::world_api::AvatarState,
    sl_commands: &mut MessageWriter<SlCommand>,
) -> PropertiesFields {
    let own = identity.agent_id;
    let owned = matches!(item.owner, sl_client_bevy::OwnerKey::Agent(agent) if Some(agent) == own);
    let owner = match item.owner {
        sl_client_bevy::OwnerKey::Agent(agent) => avatars.label_text(agent),
        sl_client_bevy::OwnerKey::Group(group) => format!("(group {group})"),
    };
    let people = PropertiesPeople {
        owned,
        creator: avatars.label_text(item.creator_id),
        owner,
    };
    // Ask for any unresolved names; the next open shows them.
    let mut wanted = vec![item.creator_id];
    if let sl_client_bevy::OwnerKey::Agent(agent) = item.owner {
        wanted.push(agent);
    }
    let unresolved: Vec<_> = wanted
        .into_iter()
        .filter(|agent| avatars.name_of(*agent).is_none())
        .collect();
    if !unresolved.is_empty() {
        sl_commands.write(SlCommand(Command::RequestAvatarNames(unresolved)));
    }
    spawn_properties_content(commands, content, item, &people, PROPS_FONT_SIZE)
}

/// Who a properties window is about, resolved by the caller: whether the item is
/// the viewing agent's own, and the creator / owner lines as display text.
#[derive(Debug, Clone)]
struct PropertiesPeople {
    /// Whether the viewing agent owns the item — which gates every control.
    owned: bool,
    /// The creator line.
    creator: String,
    /// The owner line.
    owner: String,
}

/// Spawn one properties window's rows under `content` at `font_size`, from the
/// item and the already-resolved [`PropertiesPeople`]. Shared by the live
/// window ([`build_properties_content`]) and its gallery specimen, so the two
/// cannot lay out differently.
fn spawn_properties_content(
    commands: &mut Commands,
    content: Entity,
    item: &ItemInfo,
    people: &PropertiesPeople,
    font_size: f32,
) -> PropertiesFields {
    let gates = PermissionGates::of(item, people.owned);
    // The item's own text follows the modify bit, as everything below follows
    // the bit it is about.
    let editable = gates.modifiable;

    // Name / description rows.
    let name_row = spawn_labeled_row(commands, content, "item-properties-name", font_size);
    let name_field = editable.then(|| {
        crate::ui_text_input::spawn_text_input(
            commands,
            name_row,
            &crate::ui_text_input::TextInputSpec {
                initial: item.name.clone(),
                font_size,
                width_glyphs: 24.0,
                tab_index: 1,
                max_characters: Some(63),
                ..crate::ui_text_input::TextInputSpec::new(
                    "item-properties-name",
                    crate::ui_text_input::TextInputKind::Line,
                )
            },
        )
    });
    if !editable {
        spawn_value_label(
            commands,
            name_row,
            item.name.clone(),
            LABEL_COLOR,
            font_size,
        );
    }
    let desc_row = spawn_labeled_row(commands, content, "item-properties-description", font_size);
    let desc_field = editable.then(|| {
        crate::ui_text_input::spawn_text_input(
            commands,
            desc_row,
            &crate::ui_text_input::TextInputSpec {
                initial: item.description.clone(),
                font_size,
                width_glyphs: 24.0,
                tab_index: 2,
                max_characters: Some(127),
                ..crate::ui_text_input::TextInputSpec::new(
                    "item-properties-description",
                    crate::ui_text_input::TextInputKind::Line,
                )
            },
        )
    });
    if !editable {
        spawn_value_label(
            commands,
            desc_row,
            item.description.clone(),
            LABEL_COLOR,
            font_size,
        );
    }

    // Creator / owner / acquired.
    let creator_row = spawn_labeled_row(commands, content, "item-properties-creator", font_size);
    spawn_value_label(
        commands,
        creator_row,
        people.creator.clone(),
        DIM_LABEL_COLOR,
        font_size,
    );
    let owner_row = spawn_labeled_row(commands, content, "item-properties-owner", font_size);
    spawn_value_label(
        commands,
        owner_row,
        people.owner.clone(),
        DIM_LABEL_COLOR,
        font_size,
    );
    let acquired_row = spawn_labeled_row(commands, content, "item-properties-acquired", font_size);
    spawn_value_label(
        commands,
        acquired_row,
        format_unix_date(i64::from(item.creation_date)),
        DIM_LABEL_COLOR,
        font_size,
    );

    // "You can:" — the owner mask, read-only.
    let you_row = spawn_labeled_row(commands, content, "item-properties-you-can", font_size);
    let owner_mask = item.permissions.owner;
    for (label, bit) in [
        ("item-properties-modify", Permissions::MODIFY),
        ("item-properties-copy", Permissions::COPY),
        ("item-properties-transfer", Permissions::TRANSFER),
    ] {
        spawn_static_check(
            commands,
            you_row,
            label,
            owner_mask.contains(bit),
            font_size,
        );
    }

    // Group share / everyone copy toggles.
    let share_row = spawn_labeled_row(commands, content, "item-properties-group", font_size);
    spawn_props_toggle(
        commands,
        share_row,
        "item-properties-share",
        PropsToggle::ShareWithGroup,
        item.permissions.group.contains(Permissions::COPY),
        gates.share_with_group,
        font_size,
    );
    let anyone_row = spawn_labeled_row(commands, content, "item-properties-anyone", font_size);
    spawn_props_toggle(
        commands,
        anyone_row,
        "item-properties-copy",
        PropsToggle::EveryoneCopy,
        item.permissions.everyone.contains(Permissions::COPY),
        gates.everyone_copy,
        font_size,
    );

    // Next owner toggles.
    let next_row = spawn_labeled_row(commands, content, "item-properties-next-owner", font_size);
    let next = item.permissions.next_owner;
    for (label, toggle, bit, enabled) in [
        (
            "item-properties-modify",
            PropsToggle::NextModify,
            Permissions::MODIFY,
            gates.next_modify,
        ),
        (
            "item-properties-copy",
            PropsToggle::NextCopy,
            Permissions::COPY,
            gates.next_copy,
        ),
        (
            "item-properties-transfer",
            PropsToggle::NextTransfer,
            Permissions::TRANSFER,
            gates.next_transfer,
        ),
    ] {
        spawn_props_toggle(
            commands,
            next_row,
            label,
            toggle,
            next.contains(bit),
            enabled,
            font_size,
        );
    }

    // For sale + type + price.
    let sale_row = spawn_labeled_row(commands, content, "item-properties-for-sale", font_size);
    // The type and the price are separate facts, and the price survives an
    // unticked sale (`SaleInfo`) — so unticking For Sale keeps the number the
    // owner set rather than falling back to a made-up default.
    let (sale_type, sale_price) = (item.sale.sale_type, item.sale.price.clone());
    spawn_props_toggle(
        commands,
        sale_row,
        "item-properties-for-sale",
        PropsToggle::ForSale,
        sale_type != SaleType::NotForSale,
        gates.sale,
        font_size,
    );
    let type_button = spawn_text_button(
        commands,
        sale_row,
        sale_type_key(sale_type),
        3,
        gates.sale,
        font_size,
    );
    commands.entity(type_button).insert(PropsToggle::SaleType);
    let price_field = gates.sale.then(|| {
        // The reference's `Edit Cost` spinner: a Linden dollar a step.
        let field = crate::ui_spinner::spawn_spinner(
            commands,
            sale_row,
            &crate::ui_spinner::SpinnerSpec {
                input: crate::ui_text_input::TextInputSpec {
                    initial: sale_price.0.to_string(),
                    font_size,
                    width_glyphs: 8.0,
                    tab_index: 4,
                    ..crate::ui_text_input::TextInputSpec::new(
                        "item-properties-price",
                        crate::ui_text_input::TextInputKind::NonNegativeInteger,
                    )
                },
                step: PRICE_STEP,
            },
        )
        .field;
        // A price only means something for an item that is **for sale**, and the
        // commit path knows it: it applies a typed price only when a sale
        // exists. Showing a live field for a not-for-sale item therefore
        // offered an edit that was silently dropped, so the field is closed to
        // editing (and greyed) until For Sale is ticked — which is what the
        // reference does with its price spinner. Ticking the box re-opens the
        // window, so the field comes back live with the value it was showing.
        //
        // Closed to *editing*, not to reading: the number is still the price
        // this item last carried, and the owner may well want to copy it. So it
        // is read-only rather than disabled — greyed and unchangeable, but
        // selectable and copyable (`ui_text_input`'s two stances).
        if !item.sale.is_for_sale() {
            commands
                .entity(field)
                .insert(crate::ui_text_input::ReadOnlyField);
        }
        field
    });

    PropertiesFields {
        name: name_field,
        description: desc_field,
        price: price_field,
    }
}

/// The Fluent key naming a sale type on the cycle button.
const fn sale_type_key(sale_type: SaleType) -> &'static str {
    match sale_type {
        SaleType::Original => "item-properties-sale-original",
        SaleType::Contents => "item-properties-sale-contents",
        _not_or_copy => "item-properties-sale-copy",
    }
}

/// A labelled row: the translated label leading, the caller's content after.
fn spawn_labeled_row(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_labeled_row(
        commands,
        parent,
        LabeledRowSpec::new(UiLabel::key(label_key))
            .label_color(DIM_LABEL_COLOR)
            .font_size(font_size)
            .label_min_width(Val::Px(90.0)),
    )
    .row
}

/// A plain value label.
fn spawn_value_label(
    commands: &mut Commands,
    parent: Entity,
    value: String,
    color: Color,
    font_size: f32,
) {
    commands.spawn((
        Text::new(value),
        UiFont::Sans.at(font_size),
        text_role(color),
        ChildOf(parent),
    ));
}

/// A read-only check + label pair (the "You can" row).
fn spawn_static_check(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    on: bool,
    font_size: f32,
) {
    // Read-only, and it must **look** it: the "You can" row states what the
    // owner mask already says, and nothing here can change it (only the item's
    // creator or a next-owner setting can). `InteractionDisabled` is what says
    // so — it greys box and caption through `.sk-checkbox:disabled` and refuses
    // the pointer — which is the same distinction the reference draws between
    // its greyed permission display and its live next-owner boxes.
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    commands
        .entity(checkbox.checkbox)
        .insert(InteractionDisabled);
    if on {
        commands.entity(checkbox.checkbox).insert(Checked);
    }
}

/// A clickable permission / sale toggle — the shared checkbox widget. Greyed
/// and non-interactive when the viewer's agent does not own the item.
fn spawn_props_toggle(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    toggle: PropsToggle,
    on: bool,
    editable: bool,
    font_size: f32,
) {
    let checkbox = spawn_checkbox(
        commands,
        parent,
        &CheckboxSpec {
            element: label_key,
            label: label_key.to_owned(),
            tab_index: 0,
            font_size,
            translate_label: true,
        },
    );
    let entity = checkbox.checkbox;
    if on {
        commands.entity(entity).insert(Checked);
    }
    if editable {
        commands
            .entity(entity)
            .insert(toggle)
            .observe(on_toggle_press);
    } else {
        commands.entity(entity).insert(InteractionDisabled);
    }
}

/// A permission / sale toggle was clicked: flip the bit on the shown item,
/// send the update, and re-open the floater on the updated snapshot (which
/// repaints every toggle).
fn on_toggle_press(
    change: On<ValueChange<bool>>,
    toggles: Query<&PropsToggle>,
    host: PropertiesHost,
    mut windows: Query<(&mut ItemPropertiesState, &ItemPropertiesUi)>,
    fields: Query<&EditableText>,
    mut commands: MessageWriter<SlCommand>,
    mut reopen: MessageWriter<OpenItemProperties>,
) {
    let PropertiesHost { parents, floaters } = host;
    // The widget has moved its own tick; the item's permissions are the truth,
    // and the window is rebuilt from the grid's reply.
    let Ok(toggle) = toggles.get(change.source) else {
        return;
    };
    // The toggle belongs to the window it sits in: with two items' properties
    // open, this must flip *that* item's bit and read *that* window's price.
    let Some(window) = host_floater(change.source, &parents, &floaters) else {
        return;
    };
    let Ok((mut state, ui)) = windows.get_mut(window) else {
        return;
    };
    let Some(mut item) = state.item.clone() else {
        return;
    };
    match toggle {
        PropsToggle::ShareWithGroup => {
            let bits = Permissions::MODIFY | Permissions::COPY | Permissions::MOVE;
            if item.permissions.group.contains(Permissions::COPY) {
                item.permissions.group = item.permissions.group.difference(bits);
            } else {
                item.permissions.group = item.permissions.group.union(bits);
            }
        }
        PropsToggle::EveryoneCopy => {
            if item.permissions.everyone.contains(Permissions::COPY) {
                item.permissions.everyone = item.permissions.everyone.difference(Permissions::COPY);
            } else {
                item.permissions.everyone = item.permissions.everyone.union(Permissions::COPY);
            }
        }
        PropsToggle::NextModify => flip_next_owner(&mut item, Permissions::MODIFY),
        PropsToggle::NextCopy => flip_next_owner(&mut item, Permissions::COPY),
        PropsToggle::NextTransfer => flip_next_owner(&mut item, Permissions::TRANSFER),
        PropsToggle::ForSale => {
            // Unticking keeps the price on the item (the wire keeps it too);
            // only the type says whether it is offered.
            item.sale = if item.sale.is_for_sale() {
                SaleInfo::not_for_sale(item.sale.price.clone())
            } else {
                SaleInfo {
                    sale_type: SaleType::Copy,
                    price: sale_price_of(ui, &fields),
                }
            };
        }
        PropsToggle::SaleType => {
            let price = sale_price_of(ui, &fields);
            let sale_type = match item.sale.sale_type {
                SaleType::Original => SaleType::Copy,
                SaleType::Copy => SaleType::Contents,
                _not_or_contents => SaleType::Original,
            };
            item.sale = SaleInfo { sale_type, price };
        }
    }
    send_item_update(&item, &mut commands);
    state.item = Some(item.clone());
    reopen.write(OpenItemProperties { item });
}

/// Flip one next-owner permission bit.
const fn flip_next_owner(item: &mut ItemInfo, bit: Permissions) {
    if item.permissions.next_owner.contains(bit) {
        item.permissions.next_owner = item.permissions.next_owner.difference(bit);
    } else {
        item.permissions.next_owner = item.permissions.next_owner.union(bit);
    }
}

/// The price currently typed in the sale-price field (falling back to the
/// shown item's price, then to 10).
fn sale_price_of(ui: &ItemPropertiesUi, fields: &Query<&EditableText>) -> LindenAmount {
    ui.price_field
        .and_then(|field| fields.get(field).ok())
        .and_then(|field| field.value().to_string().trim().parse::<u64>().ok())
        .map_or(LindenAmount(DEFAULT_SALE_PRICE), LindenAmount)
}

/// What one arrow step of the sale price does — the reference `Edit Cost`
/// spinner: a Linden dollar, within L$0–999 999 999.
const PRICE_STEP: crate::ui_spinner::SpinStep =
    crate::ui_spinner::SpinStep::new(1.0, 0.0, 999_999_999.0, 0);

/// `Enter` in the name / description / price fields commits the pending text
/// edits as one `UpdateInventoryItem` — and so does a step of the price
/// spinner's arrows, which the reference commits as it steps.
fn commit_text_edits(
    keyboard: Res<ButtonInput<KeyCode>>,
    focus: Res<InputFocus>,
    mut steps: MessageReader<crate::ui_spinner::SpinnerStepped>,
    mut windows: Query<(&mut ItemPropertiesState, &ItemPropertiesUi)>,
    fields: Query<&EditableText>,
    mut commands: MessageWriter<SlCommand>,
) {
    let enter = keyboard.just_pressed(KeyCode::Enter);
    let stepped: Vec<Entity> = steps.read().map(|step| step.field).collect();
    // The commit belongs to the window whose field has the keyboard — with two
    // items open, Enter must save the one being typed in — or whose price was
    // stepped.
    let focused = focus.get();
    for (mut state, ui) in &mut windows {
        let typed = enter
            && [ui.name_field, ui.desc_field, ui.price_field]
                .into_iter()
                .flatten()
                .any(|field| Some(field) == focused);
        let stepped_here = ui.price_field.is_some_and(|field| stepped.contains(&field));
        if !(typed || stepped_here) {
            continue;
        }
        let Some(mut item) = state.item.clone() else {
            continue;
        };
        let read = |entity: Option<Entity>| {
            entity
                .and_then(|field| fields.get(field).ok())
                .map(|field| field.value().to_string())
        };
        if let Some(name) = read(ui.name_field) {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                trimmed.clone_into(&mut item.name);
            }
        }
        if let Some(description) = read(ui.desc_field) {
            description.trim().clone_into(&mut item.description);
        }
        // A price is only editable while the item is offered (the field is
        // read-only otherwise), so only then can there be a typed one to commit.
        if item.sale.is_for_sale()
            && let Some(price) =
                read(ui.price_field).and_then(|price| price.trim().parse::<u64>().ok())
        {
            item.sale.price = LindenAmount(price);
        }
        send_item_update(&item, &mut commands);
        state.item = Some(item);
    }
}

/// Send an `UpdateInventoryItem` for the (edited) item and refresh its
/// folder page (shared with the About Landmark floater's title / notes
/// editing, `crate::about_landmark`).
pub fn send_item_update(item: &ItemInfo, commands: &mut MessageWriter<SlCommand>) {
    commands.write(SlCommand(Command::UpdateInventoryItem {
        item: Box::new(to_wire_item(item)),
        transaction_id: TransactionId::from(Uuid::nil()),
    }));
    query_folder_page(item.folder_id, commands);
}

/// Rebuild an [`ItemInfo`] into the wire `InventoryItem` an update carries
/// (shared with the COF link renumbering in [`crate::inventory_actions`]).
#[must_use]
pub fn to_wire_item(item: &ItemInfo) -> InventoryItem {
    // Both halves always travel: an unticked sale still carries its price, so a
    // save cannot erase what the grid holds (see `SaleInfo`).
    let (sale_type, sale_price) = (item.sale.sale_type.to_code(), Some(item.sale.price.clone()));
    InventoryItem {
        item_id: item.item_id,
        folder_id: item.folder_id,
        name: item.name.clone(),
        description: item.description.clone(),
        asset_id: item.asset_id,
        item_type: i8::try_from(item.asset_type.to_code()).unwrap_or(-1),
        inv_type: i8::try_from(item.inv_type.to_code()).unwrap_or(-1),
        flags: item.flags,
        sale_type,
        sale_price,
        creation_date: item.creation_date,
        owner: item.owner,
        last_owner_id: item.last_owner_id,
        creator_id: item.creator_id,
        group: item.group,
        permissions: item.permissions,
    }
}

/// Format a unix timestamp as a UTC `YYYY-MM-DD HH:MM` label, via the civil
/// calendar arithmetic (Howard Hinnant's `civil_from_days`).
#[must_use]
pub fn format_unix_date(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// Convert days-since-epoch to a `(year, month, day)` civil date.
const fn civil_from_days(days: i64) -> (i64, u8, u8) {
    // Wrapping arithmetic: the algorithm's intermediates cannot overflow for
    // any timestamp the wire can carry (an `i32` creation date), and the
    // workspace lint denies bare operators.
    let z = days.wrapping_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = doe
        .wrapping_sub(doe / 1460)
        .wrapping_add(doe / 36_524)
        .wrapping_sub(doe / 146_096)
        / 365;
    let year = yoe.wrapping_add(era.wrapping_mul(400));
    let doy = doe.wrapping_sub(
        yoe.wrapping_mul(365)
            .wrapping_add(yoe / 4)
            .wrapping_sub(yoe / 100),
    );
    let mp = doy.wrapping_mul(5).wrapping_add(2) / 153;
    let day = doy
        .wrapping_sub(mp.wrapping_mul(153).wrapping_add(2) / 5)
        .wrapping_add(1);
    let month = if mp < 10 {
        mp.wrapping_add(3)
    } else {
        mp.wrapping_sub(9)
    };
    let year = if month <= 2 {
        year.wrapping_add(1)
    } else {
        year
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "month is 1..=12 and day 1..=31 by construction of the civil algorithm"
    )]
    (year, month as u8, day as u8)
}

// ---------------------------------------------------------------------------
// Gallery specimens.
// ---------------------------------------------------------------------------

/// The Item Properties floater's gallery / `ui_test` specimen: the live rows,
/// built by the same `spawn_properties_content` the viewer's window is, at the
/// cell's font size, for a sample item the viewing agent owns — full owner
/// rights, so every toggle is live; next owner may modify and copy; shared with
/// the group; for sale as a copy at L$250.
///
/// The toggles' observer re-opens the window through `OpenItemProperties`,
/// a message only the live plugin registers; it is registered here too, so a
/// click in the gallery finds no window state and does nothing rather than
/// failing on the missing message queue.
pub fn spawn_item_properties_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    commands.init_resource::<Messages<OpenItemProperties>>();
    let owner = sl_client_bevy::AgentKey::from(Uuid::from_u128(0x5A));
    let full = Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER | Permissions::MOVE;
    let item = ItemInfo {
        item_id: InventoryKey::from(Uuid::from_u128(0x1001)),
        folder_id: sl_client_bevy::InventoryFolderKey::from(Uuid::from_u128(0x1002)),
        name: cx.text("Sample Denim Jacket"),
        description: cx.text("A plain jacket with rolled sleeves"),
        asset_id: Uuid::from_u128(0x1003),
        asset_type: sl_client_bevy::AssetType::Clothing,
        inv_type: InventoryType::Wearable,
        flags: 0,
        sale: SaleInfo {
            sale_type: SaleType::Copy,
            price: LindenAmount(250),
        },
        // 2024-03-14 09:26 UTC.
        creation_date: 1_710_408_360,
        owner: sl_client_bevy::OwnerKey::Agent(owner),
        last_owner_id: Uuid::nil(),
        creator_id: sl_client_bevy::AgentKey::from(Uuid::from_u128(0x5B)),
        group: None,
        permissions: sl_client_bevy::Permissions5 {
            base: full,
            owner: full,
            group: Permissions::MODIFY | Permissions::COPY | Permissions::MOVE,
            everyone: Permissions::empty(),
            next_owner: Permissions::MODIFY | Permissions::COPY | Permissions::MOVE,
        },
    };
    let people = PropertiesPeople {
        owned: true,
        creator: cx.text("Example Creator"),
        owner: cx.text("Sample Resident"),
    };
    spawn_properties_content(commands, parent, &item, &people, cx.font_size);
    parent
}

/// The texture preview's gallery / `ui_test` specimen: the live
/// `spawn_texture_preview_content` at the cell's font size, pointed at a
/// sample texture the way `open_previews` points the live box. It stays on
/// its "(loading)" line — a decoded texture needs the texture pipeline and a
/// grid, and the box it would fill is the layout either way.
pub fn spawn_texture_preview_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    let placeholder = spawn_texture_preview_content(commands, parent, cx.font_size);
    commands
        .entity(placeholder)
        .insert(PendingUiTexture::over_placeholder(TextureKey::from(
            Uuid::from_u128(0x1004),
        )));
    parent
}

/// The animation preview's gallery / `ui_test` specimen: the live
/// `spawn_animation_preview_content` at the cell's font size. It needs no
/// sample data — the window is its two transport buttons, and outside a real
/// preview window they find no animation to play.
pub fn spawn_animation_preview_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: crate::ui_element::ElementCx,
) -> Entity {
    spawn_animation_preview_content(commands, parent, cx.font_size);
    parent
}

// ---------------------------------------------------------------------------
// Previews.
// ---------------------------------------------------------------------------

/// One animation-preview window's subject — a **component on the window**, read
/// by its own Play / Stop buttons (which resolve their window with
/// [`host_floater`]) so two open previews drive their own animation.
#[derive(Component, Debug)]
struct AnimationPreviewState {
    /// The animation this window's buttons play and stop.
    animation: AssetKey,
}

/// The [`FloaterKey`] of the window previewing a texture — the **asset**, not
/// the item: two inventory copies of one texture are one picture.
fn texture_preview_key(texture: TextureKey) -> FloaterKey {
    FloaterKey::subject(&texture)
}

/// The [`FloaterKey`] of the window previewing an animation — the asset, for
/// the same reason [`texture_preview_key`] uses it.
fn animation_preview_key(animation: AssetKey) -> FloaterKey {
    FloaterKey::subject(&animation)
}

/// The open messages of the editors that own an item type, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct EditorOpens<'w> {
    /// The notecard editor's.
    notecard: MessageWriter<'w, crate::intents::OpenNotecard>,
    /// The script editor's.
    script: MessageWriter<'w, crate::intents::OpenScript>,
    /// The About Landmark window's.
    landmark: MessageWriter<'w, crate::inventory::OpenAboutLandmark>,
    /// The settings editors'.
    settings: MessageWriter<'w, crate::intents::OpenSettingsEditor>,
    /// The gesture editor's.
    gesture: MessageWriter<'w, crate::intents::OpenGesture>,
}

/// Route an Open to its type's preview floater — a window per asset for the two
/// this module draws, and the owning floater's own open message for the types
/// that have one.
fn open_previews(
    mut opens: MessageReader<OpenItemPreview>,
    mut floaters: KeyedFloaters,
    mut commands: Commands,
    editors: EditorOpens,
) {
    let EditorOpens {
        notecard: mut notecard_opens,
        script: mut script_opens,
        landmark: mut landmark_opens,
        settings: mut settings_opens,
        gesture: mut gesture_opens,
    } = editors;
    for open in opens.read() {
        let item = &open.item;
        match item.inv_type {
            InventoryType::Gesture => {
                // The gesture editor owns this type (`LLPreviewGesture`).
                gesture_opens.write(crate::intents::OpenGesture {
                    name: item.name.clone(),
                    asset_id: item.asset_id,
                    editable: item.permissions.owner.contains(Permissions::MODIFY),
                    source: crate::intents::NotecardSource::Agent {
                        item_id: item.item_id,
                    },
                });
            }
            InventoryType::Notecard => {
                // The notecard editor floater owns this type (read / edit / save).
                notecard_opens.write(crate::intents::OpenNotecard {
                    name: item.name.clone(),
                    asset_id: item.asset_id,
                    editable: item.permissions.owner.contains(Permissions::MODIFY),
                    source: crate::intents::NotecardSource::Agent {
                        item_id: item.item_id,
                    },
                });
            }
            InventoryType::Script => {
                // The script editor floater owns this type (read / edit / save →
                // compile). The compile backend follows the item's language flag.
                script_opens.write(crate::intents::OpenScript {
                    name: item.name.clone(),
                    asset_id: item.asset_id,
                    editable: item.permissions.owner.contains(Permissions::MODIFY),
                    source: crate::intents::ScriptSource::Agent {
                        item_id: item.item_id,
                    },
                    target: crate::intents::target_for(
                        sl_client_bevy::ScriptLanguage::from_item_flags(item.flags),
                    ),
                });
            }
            InventoryType::Texture | InventoryType::Snapshot => {
                let key = TextureKey::from(item.asset_id);
                let KeyedFloaterOpen::Spawned(handle) =
                    floaters.open(texture_preview_floater_spec(), texture_preview_key(key))
                else {
                    // Already up — raised by the open, and its image is either
                    // drawn or on its way. Fetching again would put "(loading)"
                    // back over a texture the person is looking at.
                    continue;
                };
                // The window's title is the item's own name; the spec's
                // "Texture" names the kind, and with one window per texture
                // that is no longer enough to tell two of them apart.
                commands
                    .entity(handle.title_text)
                    .insert(Text::new(item.name.clone()));
                let placeholder =
                    spawn_texture_preview_content(&mut commands, handle.content, PROPS_FONT_SIZE);
                commands
                    .entity(placeholder)
                    .insert(PendingUiTexture::over_placeholder(key));
            }
            InventoryType::Landmark => {
                // The full About Landmark floater owns this type.
                landmark_opens.write(crate::inventory::OpenAboutLandmark {
                    item: item.clone(),
                    notecard: None,
                });
            }
            InventoryType::Settings => {
                // The settings editors own this type — the fixed sky and water
                // editors, and the day-cycle editor, each reading this stream
                // and taking the kinds it shows. The *kind* is the item's own
                // flag byte, which is the only way to tell one settings item
                // from another without fetching it.
                let Some(kind) = SettingsKind::from_item_flags(item.flags) else {
                    warn!(
                        "settings item {} has no recognisable kind flag; not opening",
                        item.item_id
                    );
                    continue;
                };
                settings_opens.write(crate::intents::OpenSettingsEditor {
                    name: item.name.clone(),
                    asset_id: item.asset_id,
                    item_id: item.item_id,
                    folder_id: item.folder_id,
                    kind,
                    editable: item.permissions.owner.contains(Permissions::MODIFY),
                });
            }
            InventoryType::Animation => {
                let animation = AssetKey::from(item.asset_id);
                let KeyedFloaterOpen::Spawned(handle) = floaters.open(
                    animation_preview_floater_spec(),
                    animation_preview_key(animation),
                ) else {
                    // Already up, and raised by the open: re-opening an
                    // animation is not a reason to restart it.
                    continue;
                };
                commands
                    .entity(handle.title_text)
                    .insert(Text::new(item.name.clone()));
                spawn_animation_preview_content(&mut commands, handle.content, PROPS_FONT_SIZE);
                commands
                    .entity(handle.root)
                    .insert(AnimationPreviewState { animation });
            }
            _other => {}
        }
    }
}

/// Build the texture preview's content into `content` at `font_size`: the
/// preview-sized box with its "(loading)" line, which the caller points at a
/// texture ([`PendingUiTexture`]). Returns the box. Shared by the live window and
/// its gallery specimen.
fn spawn_texture_preview_content(
    commands: &mut Commands,
    content: Entity,
    font_size: f32,
) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Px(TEXTURE_PREVIEW_EDGE),
                height: Val::Px(TEXTURE_PREVIEW_EDGE),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.35)),
            ChildOf(content),
        ))
        .with_child((
            Text::new("(loading)"),
            UiFont::Sans.at(font_size),
            text_role(DIM_LABEL_COLOR),
        ))
        .id()
}

/// Build the animation preview's content into `content` at `font_size`: the
/// Play in world / Stop row, each button resolving its animation from the
/// window it sits in. Shared by the live window and its gallery specimen.
fn spawn_animation_preview_content(commands: &mut Commands, content: Entity, font_size: f32) {
    let buttons = commands
        .spawn((
            Node {
                ..row(Val::Px(8.0))
            },
            ChildOf(content),
        ))
        .id();
    let play = spawn_text_button(
        commands,
        buttons,
        "animation-play-inworld",
        1,
        true,
        font_size,
    );
    commands.entity(play).observe(play_pressed);
    let stop = spawn_text_button(commands, buttons, "animation-stop", 2, true, font_size);
    commands.entity(stop).observe(stop_pressed);
}

/// Play **this window's** animation on the agent.
///
/// Which animation that is comes from the window the button sits in, not from
/// the button: with two previews open, the two Play buttons are the same
/// control in two windows, and only the window says which asset it is about.
fn play_pressed(
    press: On<PointerPress>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    windows: Query<&AnimationPreviewState>,
    mut commands: MessageWriter<SlCommand>,
) {
    if let Some(animation) = pressed_animation(&press, &parents, &floaters, &windows) {
        commands.write(SlCommand(Command::PlayAnimation(animation)));
    }
}

/// Stop this window's animation — [`play_pressed`]'s other half.
fn stop_pressed(
    press: On<PointerPress>,
    parents: Query<&ChildOf>,
    floaters: Query<(Entity, &Floater)>,
    windows: Query<&AnimationPreviewState>,
    mut commands: MessageWriter<SlCommand>,
) {
    if let Some(animation) = pressed_animation(&press, &parents, &floaters, &windows) {
        commands.write(SlCommand(Command::StopAnimation(animation)));
    }
}

/// The animation of the preview window a primary press landed in — the walk
/// both transport buttons share.
fn pressed_animation(
    press: &On<PointerPress>,
    parents: &Query<&ChildOf>,
    floaters: &Query<(Entity, &Floater)>,
    windows: &Query<&AnimationPreviewState>,
) -> Option<AnimationKey> {
    if press.button != PointerButton::Primary {
        return None;
    }
    let window = host_floater(press.entity, parents, floaters)?;
    windows
        .get(window)
        .ok()
        .map(|state| AnimationKey::from(state.animation.uuid()))
}

/// A bordered translated button, refused when not `enabled`.
///
/// Refused rather than dim-lettered: a permission gate is a *state*, so it is
/// `InteractionDisabled` and `.sk-button:disabled` greys the box and the caption
/// together. Naming the muted text colour instead said "secondary line" — a
/// different idea, and one a skin retunes for a different reason.
fn spawn_text_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    tab_index: i32,
    enabled: bool,
    font_size: f32,
) -> Entity {
    ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("preview-button:{label_key}"),
        )
        .tab_index(tab_index)
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .disabled(!enabled)
        .font_size(font_size),
    )
    .button
}

/// A parsed landmark asset: the tiny `Landmark version 2` text body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LandmarkAsset {
    /// The destination region's id.
    pub region_id: Uuid,
    /// The region-local position.
    pub position: (f32, f32, f32),
}

/// Parse a landmark asset body through the shared `sl_wire` codec
/// (`Landmark version 2\nregion_id <uuid>\nlocal_pos <x> <y> <z>`). `None`
/// when malformed, or for a legacy version-1 body (a global position with no
/// region id — nothing here can resolve it).
#[must_use]
pub fn parse_landmark(text: &str) -> Option<LandmarkAsset> {
    match sl_client_bevy::parse_landmark(text).ok()? {
        sl_client_bevy::WireLandmarkAsset::Regional {
            region_id,
            position,
        } => Some(LandmarkAsset {
            region_id,
            position: (position.x(), position.y(), position.z()),
        }),
        sl_client_bevy::WireLandmarkAsset::Global(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{format_unix_date, parse_landmark};
    use pretty_assertions::assert_eq;

    /// The civil-date formatter round-trips known timestamps.
    #[test]
    fn dates_format_as_utc() {
        assert_eq!(format_unix_date(0), "1970-01-01 00:00");
        // 2026-07-22 00:00:00 UTC.
        assert_eq!(format_unix_date(1_784_678_400), "2026-07-22 00:00");
        // A leap day.
        assert_eq!(format_unix_date(951_782_400), "2000-02-29 00:00");
    }

    /// The landmark body parser reads the reference's tiny text format and
    /// rejects malformed bodies.
    #[test]
    fn landmarks_parse_region_and_position() {
        let parsed = parse_landmark(
            "Landmark version 2\nregion_id 3b6b7c62-8f8f-4e34-9c1a-79c2e2ba0fd1\nlocal_pos 128.5 64.25 22\n",
        );
        let Some(parsed) = parsed else {
            assert!(parsed.is_some(), "a well-formed landmark must parse");
            return;
        };
        assert_eq!(
            parsed.region_id.to_string(),
            "3b6b7c62-8f8f-4e34-9c1a-79c2e2ba0fd1"
        );
        assert_eq!(parsed.position, (128.5, 64.25, 22.0));
        assert!(parse_landmark("Landmark version 2\n").is_none());
        assert!(parse_landmark("").is_none());
    }

    /// A boxed error so tests use `?` rather than the disallowed
    /// `unwrap` / `expect`.
    type TestError = Box<dyn core::error::Error>;

    /// The agent whose inventory these items are in.
    fn owner() -> sl_client_bevy::AgentKey {
        sl_client_bevy::AgentKey::from(sl_client_bevy::Uuid::from_u128(0xA9))
    }

    /// An app with the floater manager and this plugin — the harness **both**
    /// halves of it are driven through, since one plugin owns the properties
    /// window and the two previews and every system in it must be able to run.
    fn properties_app() -> bevy::app::App {
        use bevy::prelude::*;
        let mut app = App::new();
        let identity = sl_client_bevy::SlIdentity {
            agent_id: Some(owner()),
            ..sl_client_bevy::SlIdentity::default()
        };
        app.add_message::<sl_client_bevy::SlCommand>()
            .insert_resource(identity)
            .init_resource::<crate::world_api::AvatarState>()
            .init_resource::<UiScale>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<bevy::input_focus::InputFocus>()
            // The seams the previews hand the types they do not draw on to:
            // notecards, scripts, landmarks and settings each open in their own
            // floater, in a crate this one does not pull in for a test.
            .add_message::<crate::world_api::BoostTexture>()
            .add_message::<crate::intents::OpenNotecard>()
            .add_message::<crate::intents::OpenScript>()
            .add_message::<crate::inventory::OpenAboutLandmark>()
            .add_message::<crate::inventory::LandmarkRequest>()
            .add_message::<crate::intents::OpenSettingsEditor>()
            .add_message::<crate::intents::OpenGesture>()
            .init_resource::<crate::world_api::DecodedTextures>()
            .init_resource::<Assets<Image>>()
            .add_plugins((
                crate::floater::FloaterPlugin,
                super::InventoryPropertiesPlugin,
            ));
        let root = app.world_mut().spawn(Node::default()).id();
        app.insert_resource(crate::ui::UiRoot(root));
        app.update();
        app
    }

    /// **One window per item** (`viewer-keyed-floater-audit`): the open path,
    /// driven by the message an inventory row's Properties entry writes.
    mod instances {
        use super::super::{
            ItemPropertiesState, ItemPropertiesUi, OpenItemProperties, PermissionGates,
            properties_key,
        };
        use super::{TestError, owner, properties_app};
        use crate::floater::{Floater, FloaterCommand, FloaterOp};
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{
            AgentKey, AssetType, InventoryFolderKey, InventoryKey, InventoryType, ItemInfo,
            LindenAmount, OwnerKey, Permissions, Permissions5, SaleInfo, SaleType, Uuid,
        };

        /// One inventory item, owned by the logged-in agent so its fields are
        /// editable (the read-only path spawns no fields to tell apart).
        fn item(id: u128, name: &str) -> ItemInfo {
            ItemInfo {
                item_id: InventoryKey::from(Uuid::from_u128(id)),
                folder_id: InventoryFolderKey::from(Uuid::from_u128(0x0F)),
                name: name.to_owned(),
                description: String::new(),
                asset_id: Uuid::from_u128(id.wrapping_add(0x1000)),
                asset_type: AssetType::Object,
                inv_type: InventoryType::Object,
                flags: 0,
                creation_date: 0,
                owner: OwnerKey::Agent(owner()),
                last_owner_id: Uuid::from_u128(0),
                creator_id: AgentKey::from(Uuid::from_u128(0)),
                group: None,
                // Fully permissive, so the controls under test are live: every
                // one of them is gated on a specific bit now
                // (`PermissionGates`), and a default (empty) mask would spawn a
                // window with nothing to click.
                permissions: Permissions5 {
                    base: all_rights(),
                    owner: all_rights(),
                    group: Permissions::empty(),
                    everyone: Permissions::empty(),
                    next_owner: all_rights(),
                },
                sale: SaleInfo::default(),
            }
        }

        /// Modify + copy + transfer, the mask a fully permissive item carries.
        fn all_rights() -> Permissions {
            Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER
        }

        /// Open an item's properties the way the inventory row does.
        fn open(app: &mut App, item: &ItemInfo) {
            app.world_mut()
                .write_message(OpenItemProperties { item: item.clone() });
            app.update();
        }

        /// Every live properties window, as (entity, shown item id) pairs.
        fn windows(app: &mut App) -> Vec<(Entity, Option<InventoryKey>)> {
            app.world_mut()
                .query::<(Entity, &ItemPropertiesState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.item.as_ref().map(|item| item.item_id)))
                .collect()
        }

        /// Two items are two windows, each showing its own item and carrying
        /// its own field entities.
        #[test]
        fn two_items_open_two_windows() -> Result<(), TestError> {
            let (first, second) = (item(0xA1, "A hat"), item(0xB2, "A chair"));
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);

            let open_windows = windows(&mut app);
            assert_eq!(
                open_windows.len(),
                2,
                "the second item reused the first window"
            );
            let shown: Vec<Option<InventoryKey>> =
                open_windows.iter().map(|(_window, item)| *item).collect();
            assert!(shown.contains(&Some(first.item_id)) && shown.contains(&Some(second.item_id)));

            let world = app.world();
            let contents: Vec<Entity> = open_windows
                .iter()
                .filter_map(|(window, _item)| world.get::<ItemPropertiesUi>(*window))
                .map(|ui| ui.content)
                .collect();
            assert!(
                contents.first() != contents.get(1),
                "both windows build into one content column"
            );
            let keys: Vec<Option<&crate::floater::FloaterKey>> = open_windows
                .iter()
                .map(|(window, _item)| world.get::<Floater>(*window).and_then(Floater::key))
                .collect();
            assert!(keys.contains(&Some(&properties_key(first.item_id))));
            assert!(keys.contains(&Some(&properties_key(second.item_id))));
            Ok(())
        }

        /// **Re-opening an item repaints its own window** rather than adding
        /// one — which is how a permission toggle refreshes every checkbox.
        #[test]
        fn reopening_an_item_repaints_its_window() -> Result<(), TestError> {
            let mut first = item(0xA1, "A hat");
            let mut app = properties_app();
            open(&mut app, &first);
            let window = windows(&mut app)
                .first()
                .map(|(window, _item)| *window)
                .ok_or("the item opened no window")?;

            // The toggle path: an updated snapshot re-opened on the same item.
            first.description = "now described".to_owned();
            open(&mut app, &first);

            let left = windows(&mut app);
            assert_eq!(left.len(), 1, "a repaint spawned a second window");
            assert_eq!(left.first().map(|(entity, _item)| *entity), Some(window));
            let described = app
                .world()
                .get::<ItemPropertiesState>(window)
                .and_then(|state| state.item.as_ref().map(|item| item.description.clone()));
            assert_eq!(
                described,
                Some("now described".to_owned()),
                "the window kept the stale snapshot"
            );
            Ok(())
        }

        /// **A price you cannot save is a price you cannot type.**
        ///
        /// The commit applies a typed price only to an item that is for sale
        /// (a price without a sale has nowhere to live, on the wire or in
        /// `ItemInfo`), so a live price field on a not-for-sale item offered an
        /// edit that was silently dropped. It is read-only until For Sale is
        /// ticked — the reference's own gating of its price spinner, except
        /// that the number stays selectable and copyable, because what it says
        /// is still true.
        #[test]
        fn the_price_field_is_dead_until_the_item_is_for_sale() -> Result<(), TestError> {
            let not_for_sale = item(0xC3, "A lamp");
            let mut for_sale = item(0xD4, "A rug");
            for_sale.sale = SaleInfo {
                sale_type: SaleType::Copy,
                price: LindenAmount(250),
            };

            let mut app = properties_app();
            open(&mut app, &not_for_sale);
            open(&mut app, &for_sale);

            let mut fields: Vec<(InventoryKey, bool)> = Vec::new();
            for (window, shown) in windows(&mut app) {
                let Some(item_id) = shown else { continue };
                let price = app
                    .world()
                    .get::<ItemPropertiesUi>(window)
                    .and_then(|ui| ui.price_field)
                    .ok_or("an editable item has no price field")?;
                let read_only = app
                    .world()
                    .get::<crate::ui_text_input::ReadOnlyField>(price)
                    .is_some();
                fields.push((item_id, read_only));
            }
            fields.sort_by_key(|(item_id, _read_only)| item_id.to_string());
            assert_eq!(
                fields,
                vec![(not_for_sale.item_id, true), (for_sale.item_id, false)],
                "the not-for-sale item's price must be read-only, the for-sale one's live"
            );
            Ok(())
        }

        /// **Unticking For Sale keeps the price.**
        ///
        /// The price and the sale type are separate facts on the wire and in
        /// `SaleInfo`, and the reference keeps both: unticking must not throw
        /// the number away (the display would fall back to a made-up default,
        /// and the save would write a zero over what the grid holds).
        #[test]
        fn unticking_for_sale_keeps_the_price() {
            let mut offered = item(0xE5, "A bench");
            offered.sale = SaleInfo {
                sale_type: SaleType::Copy,
                price: LindenAmount(250),
            };

            // What the For Sale toggle does to the item.
            let unticked = SaleInfo::not_for_sale(offered.sale.price.clone());
            assert!(!unticked.is_for_sale(), "it is no longer offered");
            assert_eq!(
                unticked.price,
                LindenAmount(250),
                "and it still remembers what it was offered at"
            );

            // And what the wire then carries — the price rides along, so a save
            // cannot erase the grid's copy.
            let wire = super::super::to_wire_item(&ItemInfo {
                sale: unticked,
                ..offered
            });
            assert_eq!(wire.sale_type, SaleType::NotForSale.to_code());
            assert_eq!(wire.sale_price, Some(LindenAmount(250)));
        }

        /// **Every control follows the bit it is about.**
        ///
        /// The reference gates each of these separately
        /// (`LLFloaterProperties::refresh`), and a single "is it mine" flag —
        /// which is what this floater used to use — offered controls that
        /// could not do what they promised: letting anyone copy an item you
        /// may not copy, or granting a next owner a right the creator never
        /// permitted.
        #[test]
        fn each_control_follows_its_own_permission_bit() {
            let all = Permissions::MODIFY | Permissions::COPY | Permissions::TRANSFER;

            // Someone else's item: nothing is live.
            let mut theirs = item(0xF1, "Not yours");
            theirs.owner = OwnerKey::Agent(AgentKey::from(Uuid::from_u128(0xDEAD)));
            let gates = PermissionGates::of(&theirs, false);
            assert!(!gates.modifiable && !gates.share_with_group && !gates.sale);

            // Mine, fully permissive: everything is live.
            let mut mine = item(0xF2, "Mine");
            mine.permissions.owner = all;
            mine.permissions.base = all;
            mine.permissions.next_owner = all;
            let gates = PermissionGates::of(&mine, true);
            assert!(gates.modifiable && gates.share_with_group && gates.everyone_copy);
            assert!(gates.sale && gates.next_modify && gates.next_copy && gates.next_transfer);

            // No-copy: anyone-copy goes dead, the rest stays.
            let mut no_copy = mine.clone();
            no_copy.permissions.owner = Permissions::MODIFY | Permissions::TRANSFER;
            let gates = PermissionGates::of(&no_copy, true);
            assert!(!gates.everyone_copy, "cannot share a copy you cannot make");
            assert!(gates.share_with_group && gates.sale);

            // No-transfer: the whole sale / next-owner block goes dead, since
            // selling is passing the item on.
            let mut no_transfer = mine.clone();
            no_transfer.permissions.owner = Permissions::MODIFY | Permissions::COPY;
            let gates = PermissionGates::of(&no_transfer, true);
            assert!(!gates.sale && !gates.next_modify && !gates.next_copy);
            assert!(!gates.everyone_copy, "nor pass on what you cannot transfer");
            assert!(gates.modifiable && gates.share_with_group);

            // A creator who forbade copying bounds the next owner, however
            // permissive this owner's own rights are.
            let mut base_bound = mine.clone();
            base_bound.permissions.base = Permissions::MODIFY | Permissions::TRANSFER;
            let gates = PermissionGates::of(&base_bound, true);
            assert!(!gates.next_copy, "the creator's bound wins");
            assert!(gates.next_modify);

            // Next-owner transfer is about a copy they can hold, so it follows
            // their copy bit (the reference's own gate).
            let mut next_no_copy = mine.clone();
            next_no_copy.permissions.next_owner = Permissions::MODIFY | Permissions::TRANSFER;
            let gates = PermissionGates::of(&next_no_copy, true);
            assert!(!gates.next_transfer);

            // No modify: the text and every toggle go dead together.
            let mut no_modify = mine.clone();
            no_modify.permissions.owner = Permissions::COPY | Permissions::TRANSFER;
            let gates = PermissionGates::of(&no_modify, true);
            assert!(!gates.modifiable && !gates.share_with_group && !gates.sale);
        }

        /// Closing one item's window leaves the other open.
        #[test]
        fn closing_one_item_leaves_the_other() -> Result<(), TestError> {
            let (first, second) = (item(0xA1, "A hat"), item(0xB2, "A chair"));
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);
            let target = windows(&mut app)
                .into_iter()
                .find_map(|(window, item)| (item == Some(first.item_id)).then_some(window))
                .ok_or("the first item has no window")?;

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
                left.first().and_then(|(_window, item)| *item),
                Some(second.item_id)
            );
            Ok(())
        }
    }

    /// **One preview window per asset** (`viewer-key-texture-preview`,
    /// `viewer-key-animation-preview`): the Open path, driven by the message an
    /// inventory row's Open entry writes.
    mod previews {
        use super::super::{
            AnimationPreviewState, OpenItemPreview, animation_preview_key,
            texture_preview_floater_spec, texture_preview_key,
        };
        use super::{TestError, owner, properties_app};
        use crate::floater::{Floater, FloaterCommand, FloaterOp};
        use crate::world_api::ui_texture::PendingUiTexture;
        use crate::world_api::{BoostTexture, DecodedTextures};
        use bevy::prelude::*;
        use pretty_assertions::assert_eq;
        use sl_client_bevy::{
            AgentKey, AssetKey, AssetType, DecodedTexture, DiscardLevel, InventoryFolderKey,
            InventoryKey, InventoryType, ItemInfo, OwnerKey, Permissions5, SaleInfo, TextureKey,
            Uuid,
        };

        /// One previewable inventory item: `id` names the item, `asset` the
        /// thing it points at — two items can name the same asset, which is
        /// what the keying is about.
        fn preview_item(id: u128, asset: u128, name: &str, inv_type: InventoryType) -> ItemInfo {
            ItemInfo {
                item_id: InventoryKey::from(Uuid::from_u128(id)),
                folder_id: InventoryFolderKey::from(Uuid::from_u128(0x0F)),
                name: name.to_owned(),
                description: String::new(),
                asset_id: Uuid::from_u128(asset),
                asset_type: match inv_type {
                    InventoryType::Animation => AssetType::Animation,
                    _other => AssetType::Texture,
                },
                inv_type,
                flags: 0,
                creation_date: 0,
                owner: OwnerKey::Agent(owner()),
                last_owner_id: Uuid::from_u128(0),
                creator_id: AgentKey::from(Uuid::from_u128(0)),
                group: None,
                permissions: Permissions5::default(),
                sale: SaleInfo::default(),
            }
        }

        /// A texture item, and an animation item.
        fn texture(id: u128, asset: u128, name: &str) -> ItemInfo {
            preview_item(id, asset, name, InventoryType::Texture)
        }

        /// An animation item — [`texture`]'s other half.
        fn animation(id: u128, asset: u128, name: &str) -> ItemInfo {
            preview_item(id, asset, name, InventoryType::Animation)
        }

        /// Open an item's preview the way the inventory row's Open does.
        fn open(app: &mut App, item: &ItemInfo) {
            app.world_mut()
                .write_message(OpenItemPreview { item: item.clone() });
            app.update();
        }

        /// Every live texture-preview window, as (entity, key) pairs — the
        /// window's [`FloaterKey`] **is** its subject, one window per texture.
        fn texture_windows(app: &mut App) -> Vec<(Entity, crate::floater::FloaterKey)> {
            let previews = texture_preview_floater_spec().id;
            app.world_mut()
                .query::<(Entity, &Floater)>()
                .iter(app.world())
                .filter(|(_window, floater)| floater.id == previews)
                .filter_map(|(window, floater)| floater.key().cloned().map(|key| (window, key)))
                .collect()
        }

        /// Every live animation-preview window, as (entity, animation) pairs.
        fn animation_windows(app: &mut App) -> Vec<(Entity, AssetKey)> {
            app.world_mut()
                .query::<(Entity, &AnimationPreviewState)>()
                .iter(app.world())
                .map(|(entity, state)| (entity, state.animation))
                .collect()
        }

        /// How many texture fetches have been asked for since this was last
        /// called — the message is the only observable "it went and got it".
        /// Drained rather than read, because the box asks for its texture the
        /// frame **after** it is spawned (the shared poll's request pass) and a
        /// per-frame read would miss it.
        fn fetches(app: &mut App) -> usize {
            app.world_mut()
                .resource_mut::<Messages<BoostTexture>>()
                .drain()
                .count()
        }

        /// Every key a live floater carries.
        fn keys(app: &mut App) -> Vec<crate::floater::FloaterKey> {
            app.world_mut()
                .query::<&Floater>()
                .iter(app.world())
                .filter_map(|floater| floater.key().cloned())
                .collect()
        }

        /// Two textures are two windows, each keyed by — and showing — its own.
        #[test]
        fn two_textures_open_two_windows() {
            let (first, second) = (texture(0xA1, 0x1A, "Bark"), texture(0xB2, 0x2B, "Moss"));
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);

            let windows = texture_windows(&mut app);
            assert_eq!(
                windows.len(),
                2,
                "the second texture reused the first window"
            );
            let shown: Vec<crate::floater::FloaterKey> =
                windows.into_iter().map(|(_window, key)| key).collect();
            assert!(shown.contains(&texture_preview_key(TextureKey::from(first.asset_id))));
            assert!(shown.contains(&texture_preview_key(TextureKey::from(second.asset_id))));
            let open_keys = keys(&mut app);
            assert!(open_keys.contains(&texture_preview_key(TextureKey::from(first.asset_id))));
            assert!(open_keys.contains(&texture_preview_key(TextureKey::from(second.asset_id))));
        }

        /// Two inventory items pointing at **one** texture are one window: the
        /// window is about the picture, not about the item naming it.
        #[test]
        fn two_items_sharing_a_texture_share_a_window() {
            let (first, second) = (
                texture(0xA1, 0x1A, "Bark"),
                texture(0xB2, 0x1A, "Bark copy"),
            );
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);

            assert_eq!(
                texture_windows(&mut app).len(),
                1,
                "one picture, one window — whichever item was opened"
            );
        }

        /// Re-opening a texture already up raises it and fetches nothing: the
        /// second Open must not put "(loading)" back over a decoded image.
        #[test]
        fn reopening_a_texture_does_not_refetch_it() {
            let item = texture(0xA1, 0x1A, "Bark");
            let mut app = properties_app();
            open(&mut app, &item);
            app.update();
            assert_eq!(fetches(&mut app), 1, "the first open fetches");
            open(&mut app, &item);
            app.update();

            assert_eq!(texture_windows(&mut app).len(), 1);
            assert_eq!(
                fetches(&mut app),
                0,
                "the re-open fetched the texture again"
            );
        }

        /// Each window fills the placeholder **it** spawned: a decode answers
        /// the window that asked for that texture and leaves the other waiting.
        #[test]
        fn a_decode_fills_only_the_window_waiting_for_it() -> Result<(), TestError> {
            let (first, second) = (texture(0xA1, 0x1A, "Bark"), texture(0xB2, 0x2B, "Moss"));
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);
            let decoded = std::sync::Arc::new(DecodedTexture::new(
                1,
                1,
                4,
                DiscardLevel::FULL,
                bytes::Bytes::from_static(&[255, 255, 255, 255]),
                None,
            ));
            app.world_mut()
                .resource_mut::<DecodedTextures>()
                .insert(TextureKey::from(first.asset_id), decoded);
            app.update();

            let waiting: Vec<TextureKey> = app
                .world_mut()
                .query::<&PendingUiTexture>()
                .iter(app.world())
                .map(PendingUiTexture::key)
                .collect();
            assert_eq!(
                waiting,
                vec![TextureKey::from(second.asset_id)],
                "the decode did not fill exactly the window that asked for it"
            );
            let filled = app
                .world_mut()
                .query::<&ImageNode>()
                .iter(app.world())
                .count();
            assert_eq!(filled, 1, "the decoded image is not on exactly one box");
            Ok(())
        }

        /// Two animations are two windows, each on its own animation.
        #[test]
        fn two_animations_open_two_windows() {
            let (first, second) = (animation(0xA1, 0x1A, "Wave"), animation(0xB2, 0x2B, "Bow"));
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);

            let windows = animation_windows(&mut app);
            assert_eq!(
                windows.len(),
                2,
                "the second animation reused the first window"
            );
            let shown: Vec<AssetKey> = windows.iter().map(|(_window, key)| *key).collect();
            assert!(shown.contains(&AssetKey::from(first.asset_id)));
            assert!(shown.contains(&AssetKey::from(second.asset_id)));
            let open_keys = keys(&mut app);
            assert!(open_keys.contains(&animation_preview_key(AssetKey::from(first.asset_id))));
            assert!(open_keys.contains(&animation_preview_key(AssetKey::from(second.asset_id))));
        }

        /// Closing one preview leaves the other open on its own subject.
        #[test]
        fn closing_one_preview_leaves_the_other() -> Result<(), TestError> {
            let (first, second) = (texture(0xA1, 0x1A, "Bark"), texture(0xB2, 0x2B, "Moss"));
            let mut app = properties_app();
            open(&mut app, &first);
            open(&mut app, &second);
            let target = texture_windows(&mut app)
                .into_iter()
                .find_map(|(window, key)| {
                    (key == texture_preview_key(TextureKey::from(first.asset_id))).then_some(window)
                })
                .ok_or("the first texture has no window")?;

            app.world_mut()
                .resource_mut::<Messages<FloaterCommand>>()
                .write(FloaterCommand {
                    floater: target,
                    op: FloaterOp::Close,
                });
            app.update();

            let left = texture_windows(&mut app);
            assert_eq!(left.len(), 1);
            assert_eq!(
                left.into_iter().next().map(|(_window, key)| key),
                Some(texture_preview_key(TextureKey::from(second.asset_id)))
            );
            Ok(())
        }
    }
}
