//! The General tab's **land transactions** (`viewer-land-transactions`): the
//! reference's button row of `LLPanelLandGeneral` — Sell Land… / Cancel Land
//! Sale, Allow Deed to Group with Owner Makes Contribution With Deed and
//! Deed…, Buy Land…, Buy For Group…, Buy Pass…, and Abandon Land… or Reclaim
//! Land… — with the sale lines under the price (who it is for sale to, and
//! whether the objects go with it), and the land pie's Buy Pass, which asks
//! the same confirmation of the parcel under the click.
//!
//! # Who may do what
//!
//! [`transaction_gates`] is the reference's `LLPanelLandGeneral::refresh`
//! over `LLViewerParcelMgr::isParcelOwnedByAgent`,
//! `isParcelModifiableByAgent` and `canAgentBuyParcel`, pure and tested. A
//! button the agent may not use greys rather than hides, except where the
//! reference swaps one for another: Sell Land and Cancel Land Sale show only
//! to whoever may sell (one or the other, by whether the parcel is for sale),
//! and the region's owner sees Reclaim Land where everybody else sees Abandon
//! Land. Nothing is offered on a window whose parcel is in a region the agent
//! has left, or in the read-only place-profile mode.
//!
//! # What goes out
//!
//! - **Sell Land…** opens the Sell Land window ([`crate::sell_land`]).
//! - **Cancel Land Sale** sends the grid's last record of the parcel with the
//!   sale taken off (`FOR_SALE` cleared, price 0, no authorised buyer), as the
//!   reference's `onClickStopSellLand` does — the record, not the window's
//!   draft, so a half-made edit does not go out with it.
//! - **Deed…** asks `DeedLandToGroup` (or `…WithContribution`, by the parcel's
//!   contribute flag), then sends `ParcelDeedToGroup` to the parcel's group.
//! - **Buy Land…** and **Buy For Group…** open the Buy Land window on the
//!   parcel ([`OpenBuyLand`]).
//! - **Buy Pass…** asks `LandBuyPass`, then sends `ParcelBuyPass`.
//! - **Abandon Land…** asks `ReleaseLandWarning`, then sends `ParcelRelease`.
//! - **Reclaim Land…** sends `ParcelReclaim` straight away, as the reference.
//!
//! The two deed checkboxes are draft fields like every other flag on the
//! floater, committed by **Apply**; the reference commits each tick at once.
//! Deed… follows the parcel's stored flag, so a tick takes effect once
//! applied, as in the reference once its own commit is echoed.
//!
//! The grid answers none of these that this window waits for: Second Life
//! refuses a deed without rights with an alert and says nothing to a release
//! or reclaim without them, and OpenSim says nothing to any
//! (`book/src/gridspec/land.md` § Transactions). The parcel's next record is
//! what moves the tab.
//!
//! # Deliberate differences
//!
//! - **The ban that refuses a pass is per parcel.** The reference keeps one
//!   `mCollisionBanned` for the session, set by any ban-line push and never
//!   cleared, so being banned from one parcel greys Buy Pass everywhere after.
//!   Here a pass is refused only for a parcel a `Banned` ban line was pushed
//!   for ([`PassBans`]).
//! - **Buy Land does not read the agent's maturity preference.** The
//!   reference's `canAgentBuyParcel` greys it on a region rated above what the
//!   agent's preference admits; the Buy Land window and the grid refuse that
//!   purchase instead.
//! - **No Linden Sale and no Scripts….** The first is a god's auction tool
//!   with its own floater; the second is the script-limits window
//!   (`viewer-script-limits`).
//!
//! Reference (Firestorm, read-only): `llfloaterland.cpp`
//! (`LLPanelLandGeneral`), `llviewerparcelmgr.cpp` (`startReleaseLand`,
//! `reclaimParcel`, `deedLandToGroup`, `buyPass`, `canAgentBuyParcel`,
//! `isParcelOwnedByAgent`, `isParcelModifiableByAgent`), `menu_pie_land.xml`.

use std::collections::HashSet;

use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use sl_client_bevy::{
    AgentKey, CircuitId, Command, GroupKey, LindenAmount, OwnerKey, ParcelFlags, ParcelInfo,
    ParcelStatus, RegionFlags, ScopedParcelId, SlCommand, SlCurrentRegion, SlEvent, SlIdentity,
    SlParcel, SlRegionFlags, SlRegionIdentity, SlSessionEvent, Uuid, group_powers,
};
use sl_viewer_social::AgentGodLevel;
use sl_viewer_ui_core::skin::TEXT_CLASS;

use super::{
    AboutLandCheck, AboutLandState, AboutLandUi, BUTTON_BACKGROUND, BUTTON_BORDER, CheckKind,
    DIM_LABEL_COLOR, LABEL_COLOR, spawn_key_label, spawn_row,
};
use crate::floater::FloaterHost;
use crate::intents::{BuyLandParcel, BuyParcelPassAt, OpenBuyLand};
use crate::notifications::{NotificationResponse, OkCancel, ShowNotification, TemplateRef};
use crate::sell_land::OpenSellLand;
use crate::social::GroupsModel;
use crate::ui_checkbox::{CheckboxSpec, spawn_checkbox};
use crate::ui_name_link::{NameLink, NameLinkSpec, NameTarget, set_name_link, spawn_name_link};
use crate::ui_spawn::{ButtonSpec, UiLabel, spawn_button};
use crate::world_api::AvatarState;

/// The deed confirmation (`LLViewerParcelMgr::deedLandToGroup`).
const DEED_LAND: TemplateRef<OkCancel> = TemplateRef::new("DeedLandToGroup");

/// The deed confirmation when the owner contributes the land with it.
const DEED_LAND_WITH_CONTRIBUTION: TemplateRef<OkCancel> =
    TemplateRef::new("DeedLandToGroupWithContribution");

/// The abandon confirmation (`startReleaseLand`).
const RELEASE_LAND: TemplateRef<OkCancel> = TemplateRef::new("ReleaseLandWarning");

/// The pass confirmation (`onClickBuyPass`).
const BUY_PASS: TemplateRef<OkCancel> = TemplateRef::new("LandBuyPass");

/// The first `ParcelPropertiesRequest` sequence id the land pie's Buy Pass asks
/// under, counting down: clear of About Land's (from -100 000), Buy Land's
/// (from -200 000), the land tool's and the reference's own constants, and of
/// the grid's unsolicited pushes (0 and up).
const BUY_PASS_SEQ_ID: i32 = -300_000;

// ---------------------------------------------------------------------------
// The rules, pure.
// ---------------------------------------------------------------------------

/// What the agent's rights over a parcel rest on besides the parcel itself.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the agent and region, each read by its own rule"
)]
pub(super) struct LandStanding<'a> {
    /// The agent.
    pub(super) agent: AgentKey,
    /// The agent's groups and its powers in them.
    pub(super) groups: &'a GroupsModel,
    /// Whether the simulator has granted the agent god powers.
    pub(super) god: bool,
    /// The parcel's region's owner, when the region said.
    pub(super) region_owner: Option<Uuid>,
    /// Whether the agent manages the parcel's estate (`canManageEstate`).
    pub(super) manages_estate: bool,
    /// Whether the region forbids reselling land (`BLOCK_LAND_RESELL`).
    pub(super) blocks_resale: bool,
    /// Whether a ban line has said the agent is banned from the parcel.
    pub(super) pass_banned: bool,
}

impl LandStanding<'_> {
    /// `LLAgent::hasPowerInGroup`: a god holds every power.
    fn has_power(&self, group: GroupKey, power: u64) -> bool {
        self.god || self.groups.has_power(group, power)
    }

    /// `LLAgent::isInGroup`: a god is in every group.
    fn in_group(&self, group: GroupKey) -> bool {
        self.god || self.groups.is_member(group)
    }

    /// `LLViewerParcelMgr::isParcelOwnedByAgent`: a god, the owner, or a
    /// holder of `power` in the group that owns it.
    fn owns(&self, parcel: &ParcelInfo, power: u64) -> bool {
        if self.god || parcel.owner == OwnerKey::Agent(self.agent) {
            return true;
        }
        if is_public(parcel) {
            return false;
        }
        self.has_power(GroupKey::from(parcel.owner.uuid()), power)
    }

    /// `LLViewerParcelMgr::isParcelModifiableByAgent`: owned, and by its
    /// owner only while leased.
    fn may_modify(&self, parcel: &ParcelInfo, power: u64) -> bool {
        self.owns(parcel, power)
            && !(parcel.owner == OwnerKey::Agent(self.agent)
                && !self.god
                && parcel.status != ParcelStatus::Leased)
    }

    /// `LLViewerParcelMgr::canAgentBuyParcel`, short of its maturity check
    /// (see the module documentation).
    fn can_buy(
        &self,
        parcel: &ParcelInfo,
        for_group: bool,
        active_group: Option<GroupKey>,
    ) -> bool {
        if is_public(parcel) {
            return true;
        }
        let for_sale = parcel.flags().contains(ParcelFlags::FOR_SALE)
            && (parcel.sale_price.as_ref().is_some_and(|price| price.0 > 0)
                || parcel.auth_buyer_id.is_some());
        let empowered = !for_group
            || active_group.is_some_and(|group| self.has_power(group, group_powers::LAND_DEED));
        let new_owner = if for_group {
            active_group.map(|group| group.uuid())
        } else {
            Some(self.agent.uuid())
        };
        let is_owner = new_owner == Some(parcel.owner.uuid());
        let authorized = parcel.auth_buyer_id.is_none_or(|buyer| {
            let group = GroupKey::from(buyer.uuid());
            buyer == self.agent
                || (self.has_power(group, group_powers::LAND_DEED)
                    && self.has_power(group, group_powers::LAND_SET_SALE_INFO))
        });
        for_sale && !is_owner && authorized && empowered
    }
}

/// Whether nobody owns `parcel` (`LLParcel::isPublic`).
const fn is_public(parcel: &ParcelInfo) -> bool {
    parcel.owner.uuid().is_nil()
}

/// Which of the transaction controls the agent may use on a parcel, and which
/// of the swapped pairs shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one independent gate per control, as the reference's refresh sets each"
)]
pub(super) struct TransactionGates {
    /// Sell Land… shows (the parcel is not for sale and the agent may sell).
    pub(super) show_sell: bool,
    /// Cancel Land Sale shows (it is for sale and the agent may sell).
    pub(super) show_cancel_sale: bool,
    /// Allow Deed to Group may be ticked.
    pub(super) deed_check: bool,
    /// Owner Makes Contribution With Deed may be ticked.
    pub(super) contribute_check: bool,
    /// Deed… may be pressed.
    pub(super) deed: bool,
    /// Buy Land… may be pressed.
    pub(super) buy: bool,
    /// Buy For Group… may be pressed.
    pub(super) buy_for_group: bool,
    /// Buy Pass… may be pressed.
    pub(super) buy_pass: bool,
    /// The agent owns the region: Reclaim Land shows in Abandon Land's place.
    pub(super) region_owner: bool,
    /// Abandon Land… may be pressed.
    pub(super) release: bool,
    /// Reclaim Land… may be pressed.
    pub(super) reclaim: bool,
}

/// The gates of `parcel` for an agent of `standing` whose active group is
/// `active_group`, with the deed checkbox's draft value `draft_flags` —
/// `LLPanelLandGeneral::refresh`.
pub(super) fn transaction_gates(
    parcel: &ParcelInfo,
    draft_flags: ParcelFlags,
    standing: &LandStanding,
    active_group: Option<GroupKey>,
) -> TransactionGates {
    let flags = parcel.flags();
    let not_auctioned = parcel.auction_id == 0;
    let owner_is_region_owner = standing.region_owner == Some(parcel.owner.uuid());
    // An estate manager may sell only what the estate owner holds.
    let estate_manager_sellable = not_auctioned && standing.manages_estate && owner_is_region_owner;
    let owner_sellable = !standing.blocks_resale
        && not_auctioned
        && standing.may_modify(parcel, group_powers::LAND_SET_SALE_INFO);
    let can_be_sold = owner_sellable || estate_manager_sellable;
    let for_sale = flags.contains(ParcelFlags::FOR_SALE);

    let own_parcel = parcel.owner == OwnerKey::Agent(standing.agent);
    // Allowing the deed takes only owning it and being in its group; doing it
    // takes the group's deed power.
    let enable_deed = own_parcel && parcel.group.is_some_and(|group| standing.in_group(group));
    let group_owned = matches!(parcel.owner, OwnerKey::Group(_));
    let deed = flags.contains(ParcelFlags::ALLOW_DEED_TO_GROUP)
        && parcel
            .group
            .is_some_and(|group| standing.has_power(group, group_powers::LAND_DEED))
        && !group_owned;

    let region_owner = standing.region_owner == Some(standing.agent.uuid());
    let release = standing.owns(parcel, group_powers::LAND_RELEASE)
        || (standing.manages_estate && !owner_is_region_owner);
    TransactionGates {
        show_sell: !for_sale && can_be_sold,
        show_cancel_sale: for_sale && can_be_sold,
        deed_check: enable_deed,
        contribute_check: enable_deed && draft_flags.contains(ParcelFlags::ALLOW_DEED_TO_GROUP),
        deed,
        buy: standing.can_buy(parcel, false, active_group),
        buy_for_group: standing.can_buy(parcel, true, active_group),
        buy_pass: !own_parcel && pass_offered(parcel, standing.pass_banned),
        region_owner,
        release: !region_owner && release,
        reclaim: region_owner && !is_public(parcel) && !own_parcel,
    }
}

/// Whether a pass to `parcel` may be bought by an agent whom a ban line has
/// (`banned`) or has not said is banned from it — the reference's
/// `LLPanelLandGeneral::enableBuyPass`, which the land pie's Buy Pass asks.
#[must_use]
pub const fn pass_offered(parcel: &ParcelInfo, banned: bool) -> bool {
    parcel.flags().contains(ParcelFlags::USE_PASS_LIST) && !banned
}

/// The record that takes `parcel` off sale — `onClickStopSellLand`.
pub(super) fn sale_cancelled(parcel: &ParcelInfo) -> sl_client_bevy::ParcelUpdate {
    let mut update = parcel.to_update();
    update.parcel_flags = update.parcel_flags.difference(ParcelFlags::FOR_SALE);
    update.sale_price = Some(LindenAmount(0));
    update.auth_buyer_id = None;
    update
}

/// The pass confirmation for `parcel`, as the reference words its arguments.
fn pass_question(parcel: &ParcelInfo) -> ShowNotification {
    ShowNotification::new(BUY_PASS.name())
        .arg("COST", parcel.pass_price.0.to_string())
        .arg("PARCEL_NAME", parcel.name.clone())
        .arg("TIME", format!("{:.2}", parcel.pass_hours))
}

// ---------------------------------------------------------------------------
// State.
// ---------------------------------------------------------------------------

/// The parcels a ban line said the agent is banned from, by the circuit it
/// came in on — what refuses a pass to them (see the module documentation).
#[derive(Resource, Debug, Default)]
pub struct PassBans {
    /// The banned parcels.
    banned: HashSet<ScopedParcelId>,
}

impl PassBans {
    /// Whether the agent is known to be banned from `parcel`.
    #[must_use]
    pub fn is_banned(&self, parcel: ScopedParcelId) -> bool {
        self.banned.contains(&parcel)
    }
}

/// A transaction waiting on its confirmation: what goes out on **OK**.
#[derive(Debug, Clone)]
struct PendingTransaction {
    /// The confirmation raised for it.
    confirm: TemplateRef<OkCancel>,
    /// What to send.
    command: Command,
}

/// The transaction confirmation in flight, if any — one slot, as the return
/// confirmations keep: they are modal alerts, and an answer names the
/// template rather than the window that raised it.
#[derive(Resource, Debug, Default)]
struct TransactionConfirm(Option<PendingTransaction>);

impl TransactionConfirm {
    /// Raise `question` and keep `command` until it is answered.
    fn ask(
        &mut self,
        notifications: &mut Messages<ShowNotification>,
        confirm: TemplateRef<OkCancel>,
        question: ShowNotification,
        command: Command,
    ) {
        notifications.write(question);
        self.0 = Some(PendingTransaction { confirm, command });
    }
}

/// The land pie's Buy Pass waiting for the simulator to say which parcel its
/// point is on.
#[derive(Resource, Debug)]
struct PassLookup {
    /// The next sequence id to ask under.
    next: i32,
    /// The sequence id awaited, if any.
    pending: Option<i32>,
}

impl Default for PassLookup {
    fn default() -> Self {
        Self {
            next: BUY_PASS_SEQ_ID,
            pending: None,
        }
    }
}

/// A press-dispatch tag on the transaction buttons.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TransactionAction {
    /// Sell Land….
    Sell,
    /// Cancel Land Sale.
    CancelSale,
    /// Deed….
    Deed,
    /// Buy Land….
    Buy,
    /// Buy For Group….
    BuyForGroup,
    /// Buy Pass….
    BuyPass,
    /// Abandon Land….
    Release,
    /// Reclaim Land….
    Reclaim,
}

/// The retained handles of the transaction controls.
#[derive(Debug, Default)]
pub(super) struct TransactionHandles {
    /// Sell Land….
    sell: Option<Entity>,
    /// Cancel Land Sale.
    cancel_sale: Option<Entity>,
    /// The "For sale to:" row.
    buyer_row: Option<Entity>,
    /// The authorised buyer's name link (Anyone when unset).
    buyer: Option<Entity>,
    /// "Objects included in sale" / "…not included…".
    objects_line: Option<Entity>,
    /// Allow Deed to Group.
    deed_check: Option<Entity>,
    /// Owner Makes Contribution With Deed.
    contribute_check: Option<Entity>,
    /// Deed….
    deed: Option<Entity>,
    /// Buy Land….
    buy: Option<Entity>,
    /// Buy For Group….
    buy_for_group: Option<Entity>,
    /// Buy Pass….
    buy_pass: Option<Entity>,
    /// Abandon Land….
    release: Option<Entity>,
    /// Reclaim Land….
    reclaim: Option<Entity>,
}

// ---------------------------------------------------------------------------
// Plugin.
// ---------------------------------------------------------------------------

/// Registers the transactions' resources and systems; added by
/// [`super::AboutLandPlugin`].
pub(super) fn build(app: &mut App) {
    app.init_resource::<PassBans>()
        .init_resource::<TransactionConfirm>()
        .init_resource::<PassLookup>()
        .init_resource::<AvatarState>()
        .add_message::<OpenBuyLand>()
        .add_message::<OpenSellLand>()
        .add_message::<BuyParcelPassAt>()
        .add_systems(
            Update,
            (
                note_pass_bans,
                buy_pass_at,
                answer_transaction_confirmations,
            )
                .chain(),
        )
        .add_systems(
            Update,
            update_transactions
                .after(super::update_general_tab)
                .run_if(any_with_component::<AboutLandState>),
        );
}

// ---------------------------------------------------------------------------
// Structure.
// ---------------------------------------------------------------------------

/// Build the transaction controls: Sell Land… and Cancel Land Sale into
/// `sale_row` beside the sale line, and below it in `panel` the sale's buyer
/// and objects lines, the deed row and the buy / release row.
pub(super) fn build_transaction_rows(
    commands: &mut Commands,
    panel: Entity,
    sale_row: Entity,
    font_size: f32,
) -> TransactionHandles {
    let mut handles = TransactionHandles {
        sell: Some(spawn_transaction_button(
            commands,
            sale_row,
            "about-land-sell-land",
            TransactionAction::Sell,
            font_size,
        )),
        cancel_sale: Some(spawn_transaction_button(
            commands,
            sale_row,
            "about-land-cancel-sale",
            TransactionAction::CancelSale,
            font_size,
        )),
        ..TransactionHandles::default()
    };
    let buyer_row = spawn_row(commands, panel);
    spawn_key_label(
        commands,
        buyer_row,
        "about-land-for-sale-to",
        DIM_LABEL_COLOR,
        font_size,
    );
    handles.buyer = Some(spawn_name_link(
        commands,
        buyer_row,
        NameLinkSpec::new("about-land-loading", "about-land-anyone").with_font_size(font_size),
    ));
    handles.buyer_row = Some(buyer_row);
    handles.objects_line = Some(
        commands
            .spawn((
                Text::new(String::new()),
                crate::ui_font::UiFont::Sans.at(font_size),
                sl_viewer_ui_core::skin::text_role(DIM_LABEL_COLOR),
                Pickable::IGNORE,
                ChildOf(panel),
            ))
            .id(),
    );

    let deed_row = spawn_row(commands, panel);
    handles.deed_check = Some(spawn_deed_check(
        commands,
        deed_row,
        "about-land-allow-deed",
        ParcelFlags::ALLOW_DEED_TO_GROUP,
        font_size,
    ));
    handles.deed = Some(spawn_transaction_button(
        commands,
        deed_row,
        "about-land-deed",
        TransactionAction::Deed,
        font_size,
    ));
    let contribute_row = spawn_row(commands, panel);
    handles.contribute_check = Some(spawn_deed_check(
        commands,
        contribute_row,
        "about-land-contribute-with-deed",
        ParcelFlags::CONTRIBUTE_WITH_DEED,
        font_size,
    ));

    let buy_row = spawn_row(commands, panel);
    for (field, key, action) in [
        (
            &mut handles.buy,
            "about-land-buy-land",
            TransactionAction::Buy,
        ),
        (
            &mut handles.buy_for_group,
            "about-land-buy-for-group",
            TransactionAction::BuyForGroup,
        ),
        (
            &mut handles.buy_pass,
            "about-land-buy-pass",
            TransactionAction::BuyPass,
        ),
        (
            &mut handles.release,
            "about-land-abandon-land",
            TransactionAction::Release,
        ),
        (
            &mut handles.reclaim,
            "about-land-reclaim-land",
            TransactionAction::Reclaim,
        ),
    ] {
        *field = Some(spawn_transaction_button(
            commands, buy_row, key, action, font_size,
        ));
    }
    handles
}

/// A transaction button, greyed until [`update_transactions`] opens it.
fn spawn_transaction_button(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    action: TransactionAction,
    font_size: f32,
) -> Entity {
    let button = spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::key(label_key),
            format!("about-land-button:{label_key}"),
        )
        .colors(BUTTON_BACKGROUND, BUTTON_BORDER)
        .label_color(LABEL_COLOR)
        .font_size(font_size)
        .label_class(TEXT_CLASS),
    )
    .button;
    commands
        .entity(button)
        .insert((action, InteractionDisabled))
        .observe(on_transaction_press);
    button
}

/// One of the two deed checkboxes: a draft flag like the Options tab's, but
/// opened by [`update_transactions`] on the deed's own rule rather than by
/// ownership alone.
fn spawn_deed_check(
    commands: &mut Commands,
    parent: Entity,
    label_key: &'static str,
    flag: ParcelFlags,
    font_size: f32,
) -> Entity {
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
        .insert((
            AboutLandCheck {
                kind: CheckKind::Flag(flag),
            },
            InteractionDisabled,
        ))
        .observe(super::on_about_land_check);
    checkbox.checkbox
}

// ---------------------------------------------------------------------------
// Systems.
// ---------------------------------------------------------------------------

/// What the transaction systems read of the agent and its region.
#[derive(bevy::ecs::system::SystemParam)]
struct StandingFacts<'w, 's> {
    /// Who we are.
    identity: Res<'w, SlIdentity>,
    /// The agent's groups.
    groups: Res<'w, GroupsModel>,
    /// The god level; absent in a host without the notices.
    god: Option<Res<'w, AgentGodLevel>>,
    /// The bans the ban lines told of.
    bans: Res<'w, PassBans>,
    /// The agent's region.
    region: Query<
        'w,
        's,
        (
            Option<&'static SlRegionIdentity>,
            Option<&'static SlRegionFlags>,
        ),
        With<SlCurrentRegion>,
    >,
}

impl StandingFacts<'_, '_> {
    /// The agent's standing on `state`'s parcel, or `None` where it may do
    /// nothing there: no agent, a read-only window, or a parcel in a region
    /// the agent has left.
    fn of<'a>(
        &'a self,
        state: &'a AboutLandState,
    ) -> Option<(LandStanding<'a>, &'a ParcelInfo, ScopedParcelId)> {
        let agent = self.identity.agent_id?;
        let parcel = state.parcel.as_ref()?;
        if state.read_only || !state.is_on_agent_region(&self.identity) {
            return None;
        }
        let scoped = state.scoped(&self.identity)?;
        // A region not yet described leaves its owner, its estate and its
        // flags unknown, which grants nothing of theirs.
        let found = self.region.single().ok();
        let region = found
            .and_then(|(region, _flags)| region)
            .map(|region| &region.0);
        let flags = found.and_then(|(_region, flags)| flags);
        Some((
            LandStanding {
                agent,
                groups: &self.groups,
                god: self.god.as_deref().is_some_and(|level| level.is_god()),
                region_owner: region.and_then(sl_client_bevy::RegionIdentity::owner),
                manages_estate: region.is_some_and(|region| region.is_estate_manager),
                blocks_resale: flags
                    .is_some_and(|flags| flags.0.contains(RegionFlags::BLOCK_LAND_RESELL)),
                pass_banned: self.bans.is_banned(scoped),
            },
            parcel,
            scoped,
        ))
    }

    /// `state`'s gates: none where [`of`](Self::of) allows nothing.
    fn gates(&self, state: &AboutLandState) -> TransactionGates {
        self.of(state)
            .map_or_else(TransactionGates::default, |(standing, parcel, _)| {
                transaction_gates(
                    parcel,
                    state.draft.parcel_flags,
                    &standing,
                    self.groups.active(),
                )
            })
    }
}

/// Keep each window's transaction controls in step with its parcel and the
/// agent's rights: which of the swapped buttons shows, which controls are
/// open, and the sale's buyer and objects lines.
fn update_transactions(
    windows: Query<(&AboutLandState, &AboutLandUi)>,
    facts: StandingFacts,
    writes: TransactionViewWrites,
    translator: crate::i18n::Translator,
    mut commands: Commands,
) {
    let TransactionViewWrites {
        disabled,
        mut nodes,
        mut links,
        mut texts,
    } = writes;
    for (state, ui) in &windows {
        let handles = &ui.general_handles.transactions;
        let gates = facts.gates(state);
        let for_sale = state
            .parcel
            .as_ref()
            .is_some_and(|parcel| parcel.flags().contains(ParcelFlags::FOR_SALE));
        for (entity, shown) in [
            (handles.sell, gates.show_sell),
            (handles.cancel_sale, gates.show_cancel_sale),
            (handles.buyer_row, for_sale),
            (handles.objects_line, for_sale),
            (handles.release, !gates.region_owner),
            (handles.reclaim, gates.region_owner),
        ] {
            set_displayed(&mut nodes, entity, shown);
        }
        for (entity, open) in [
            (handles.sell, gates.show_sell),
            (handles.cancel_sale, gates.show_cancel_sale),
            (handles.deed_check, gates.deed_check),
            (handles.contribute_check, gates.contribute_check),
            (handles.deed, gates.deed),
            (handles.buy, gates.buy),
            (handles.buy_for_group, gates.buy_for_group),
            (handles.buy_pass, gates.buy_pass),
            (handles.release, gates.release),
            (handles.reclaim, gates.reclaim),
        ] {
            let Some(entity) = entity else {
                continue;
            };
            let is_disabled = disabled.contains(entity);
            if open && is_disabled {
                commands.entity(entity).remove::<InteractionDisabled>();
            } else if !open && !is_disabled {
                commands.entity(entity).insert(InteractionDisabled);
            }
        }
        let Some(parcel) = state.parcel.as_ref() else {
            continue;
        };
        set_name_link(
            &mut links,
            handles.buyer,
            NameTarget::from_option(true, parcel.auth_buyer_id),
        );
        let objects_key = if parcel.flags().contains(ParcelFlags::SELL_PARCEL_OBJECTS) {
            "about-land-sale-with-objects"
        } else {
            "about-land-sale-without-objects"
        };
        if let Some(line) = handles.objects_line
            && let Ok((mut text, _color)) = texts.get_mut(line)
        {
            crate::ui_text::set_text(&mut text, &translator.get(objects_key));
        }
    }
}

/// The nodes [`update_transactions`] reads and writes.
#[derive(bevy::ecs::system::SystemParam)]
struct TransactionViewWrites<'w, 's> {
    /// Which controls are greyed.
    disabled: Query<'w, 's, (), With<InteractionDisabled>>,
    /// The swapped controls' layout.
    nodes: Query<'w, 's, &'static mut Node>,
    /// The buyer's name link.
    links: Query<'w, 's, &'static mut NameLink>,
    /// The objects line.
    texts: Query<'w, 's, (&'static mut Text, &'static mut TextColor)>,
}

/// Show or take `entity` out of the layout, writing the node only on a change.
fn set_displayed(nodes: &mut Query<&mut Node>, entity: Option<Entity>, shown: bool) {
    let Some(entity) = entity else {
        return;
    };
    let Ok(mut node) = nodes.get_mut(entity) else {
        return;
    };
    let display = if shown { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
}

/// Where a transaction press goes.
#[derive(bevy::ecs::system::SystemParam)]
struct TransactionSinks<'w> {
    /// The confirmation waiting on an answer.
    confirm: ResMut<'w, TransactionConfirm>,
    /// The confirmations.
    notifications: Option<ResMut<'w, Messages<ShowNotification>>>,
    /// The wire.
    commands: Option<ResMut<'w, Messages<SlCommand>>>,
    /// The Buy Land window.
    buy_land: Option<ResMut<'w, Messages<OpenBuyLand>>>,
    /// The Sell Land window.
    sell_land: Option<ResMut<'w, Messages<OpenSellLand>>>,
    /// Resident names, for the contribution's confirmation.
    avatars: Res<'w, AvatarState>,
}

/// Act on a press of a transaction button, in the window it was pressed in —
/// judged again by its gate, since a press can reach a button the same frame
/// its gate closes.
fn on_transaction_press(
    press: On<PointerPress>,
    actions: Query<&TransactionAction>,
    windows: Query<&AboutLandState>,
    host: FloaterHost,
    facts: StandingFacts,
    sinks: TransactionSinks,
) {
    if press.button != PointerButton::Primary {
        return;
    }
    let Ok(action) = actions.get(press.entity) else {
        return;
    };
    let Some(state) = host
        .of(press.entity)
        .and_then(|window| windows.get(window).ok())
    else {
        return;
    };
    let gates = facts.gates(state);
    let Some((_standing, parcel, scoped)) = facts.of(state) else {
        return;
    };
    let TransactionSinks {
        mut confirm,
        notifications,
        commands,
        buy_land,
        sell_land,
        avatars,
    } = sinks;
    let (Some(mut notifications), Some(mut commands)) = (notifications, commands) else {
        warn!("land transactions: no notification or command queue in this host");
        return;
    };
    match action {
        TransactionAction::Sell if gates.show_sell => {
            if let Some(mut sell_land) = sell_land {
                sell_land.write(OpenSellLand {
                    parcel: scoped,
                    info: Box::new(parcel.clone()),
                });
            }
        }
        TransactionAction::CancelSale if gates.show_cancel_sale => {
            let mut update = sale_cancelled(parcel);
            update.local_id = scoped.id();
            commands.write(SlCommand(Command::UpdateParcel(Box::new(update))));
        }
        TransactionAction::Deed if gates.deed => {
            let Some(group) = parcel.group else {
                return;
            };
            let group_name = facts
                .groups
                .group_name(group)
                .map(str::to_owned)
                .unwrap_or_default();
            let area = parcel.area.0.to_string();
            let with_contribution = parcel.flags().contains(ParcelFlags::CONTRIBUTE_WITH_DEED);
            let (template, question) = if with_contribution {
                let owner = match parcel.owner {
                    OwnerKey::Agent(agent) => avatars.label_text(agent),
                    OwnerKey::Group(group) => facts
                        .groups
                        .group_name(group)
                        .map(str::to_owned)
                        .unwrap_or_default(),
                };
                (
                    DEED_LAND_WITH_CONTRIBUTION,
                    ShowNotification::new(DEED_LAND_WITH_CONTRIBUTION.name()).arg("NAME", owner),
                )
            } else {
                (DEED_LAND, ShowNotification::new(DEED_LAND.name()))
            };
            confirm.ask(
                &mut notifications,
                template,
                question.arg("AREA", area).arg("GROUP_NAME", group_name),
                Command::DeedParcelToGroup {
                    local_id: scoped,
                    group_id: group,
                },
            );
        }
        TransactionAction::Buy | TransactionAction::BuyForGroup => {
            let for_group = *action == TransactionAction::BuyForGroup;
            let open = if for_group {
                gates.buy_for_group
            } else {
                gates.buy
            };
            let (Some((x, y)), true) = (parcel.point_inside(), open) else {
                return;
            };
            if let Some(mut buy_land) = buy_land {
                buy_land.write(OpenBuyLand {
                    parcel: BuyLandParcel::AtPoint { x, y },
                    for_group,
                });
            }
        }
        TransactionAction::BuyPass if gates.buy_pass => {
            confirm.ask(
                &mut notifications,
                BUY_PASS,
                pass_question(parcel),
                Command::BuyParcelPass { local_id: scoped },
            );
        }
        TransactionAction::Release if gates.release => {
            confirm.ask(
                &mut notifications,
                RELEASE_LAND,
                ShowNotification::new(RELEASE_LAND.name()).arg("AREA", parcel.area.0.to_string()),
                Command::ReleaseParcel { local_id: scoped },
            );
        }
        TransactionAction::Reclaim if gates.reclaim => {
            commands.write(SlCommand(Command::ReclaimParcel { local_id: scoped }));
        }
        _refused => {}
    }
}

/// Send a confirmed transaction (`deedAlertCB`, `releaseAlertCB`,
/// `cbBuyPass`). Not gated on an open window: the answer may come after the
/// window closed, and the reference's callback still sends.
fn answer_transaction_confirmations(
    mut responses: MessageReader<NotificationResponse>,
    mut confirm: ResMut<TransactionConfirm>,
    mut commands: MessageWriter<SlCommand>,
) {
    for response in responses.read() {
        let Some(pending) = confirm
            .0
            .take_if(|pending| response.is_for(pending.confirm))
        else {
            continue;
        };
        if response.answer(pending.confirm) == Some(OkCancel::Ok) {
            commands.write(SlCommand(pending.command));
        }
    }
}

/// Remember each parcel a `Banned` ban line was pushed for.
fn note_pass_bans(
    mut events: MessageReader<SlEvent>,
    identity: Res<SlIdentity>,
    mut bans: ResMut<PassBans>,
) {
    for event in events.read() {
        if let SlSessionEvent::ParcelProperties(parcel) = &event.0
            && parcel.collision() == Some(sl_client_bevy::ParcelCollision::Banned)
            && let Some(circuit) = identity.circuit_id
        {
            bans.banned
                .insert(ScopedParcelId::new(circuit, parcel.local_id));
        }
    }
}

/// The land pie's Buy Pass: confirm a pass to the parcel under the click, read
/// from the region's known parcels or, when it is not among them, asked of the
/// simulator and confirmed when it answers.
fn buy_pass_at(
    mut requests: MessageReader<BuyParcelPassAt>,
    mut events: MessageReader<SlEvent>,
    mut lookup: ResMut<PassLookup>,
    known: KnownParcels,
    mut confirm: ResMut<TransactionConfirm>,
    mut notifications: ResMut<Messages<ShowNotification>>,
    mut commands: MessageWriter<SlCommand>,
) {
    for request in requests.read() {
        if let Some(parcel) = known.at(request.x, request.y) {
            offer_pass(&parcel, &known, &mut confirm, &mut notifications);
            continue;
        }
        let sequence_id = lookup.next;
        lookup.next = lookup.next.wrapping_sub(1);
        lookup.pending = Some(sequence_id);
        commands.write(SlCommand(Command::RequestParcelProperties {
            west: request.x,
            south: request.y,
            east: request.x,
            north: request.y,
            sequence_id,
            snap_selection: false,
        }));
    }
    for event in events.read() {
        if let SlSessionEvent::ParcelProperties(parcel) = &event.0
            && lookup.pending == Some(parcel.sequence_id)
        {
            lookup.pending = None;
            offer_pass(parcel, &known, &mut confirm, &mut notifications);
        }
    }
}

/// Raise the pass confirmation for `parcel`, when it sells passes to the agent.
fn offer_pass(
    parcel: &ParcelInfo,
    known: &KnownParcels,
    confirm: &mut TransactionConfirm,
    notifications: &mut Messages<ShowNotification>,
) {
    let Some(circuit) = known.identity.circuit_id else {
        return;
    };
    let scoped = ScopedParcelId::new(circuit, parcel.local_id);
    if !pass_offered(parcel, known.bans.is_banned(scoped)) {
        info!(
            "land menu: parcel {} sells no pass to this agent",
            parcel.local_id.0
        );
        return;
    }
    confirm.ask(
        notifications,
        BUY_PASS,
        pass_question(parcel),
        Command::BuyParcelPass { local_id: scoped },
    );
}

/// The parcels the agent's region has told of, to find the one under a point.
#[derive(bevy::ecs::system::SystemParam)]
pub struct KnownParcels<'w, 's> {
    /// Who we are (the circuit a parcel id is scoped by).
    identity: Res<'w, SlIdentity>,
    /// The bans the ban lines told of.
    bans: Res<'w, PassBans>,
    /// The agent's region.
    region: Query<'w, 's, Entity, With<SlCurrentRegion>>,
    /// Every known parcel, under its region.
    parcels: Query<'w, 's, (&'static SlParcel, &'static ChildOf)>,
}

impl std::fmt::Debug for KnownParcels<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KnownParcels").finish_non_exhaustive()
    }
}

impl KnownParcels<'_, '_> {
    /// The known parcel of the agent's region holding the region-local point
    /// `(x, y)`, if any.
    #[must_use]
    pub fn at(&self, x: f32, y: f32) -> Option<ParcelInfo> {
        let region = self.region.single().ok()?;
        self.parcels
            .iter()
            .find(|(parcel, parent)| parent.parent() == region && parcel.0.contains_point(x, y))
            .map(|(parcel, _parent)| parcel.0.clone())
    }

    /// Whether the land pie's Buy Pass is offered at `(x, y)`: when the parcel
    /// there is known, by [`pass_offered`]; when it is not, offered, and the
    /// simulator's answer decides.
    #[must_use]
    pub fn pass_offered_at(&self, x: f32, y: f32) -> bool {
        let Some(parcel) = self.at(x, y) else {
            return true;
        };
        let banned = self.identity.circuit_id.is_some_and(|circuit: CircuitId| {
            self.bans
                .is_banned(ScopedParcelId::new(circuit, parcel.local_id))
        });
        pass_offered(&parcel, banned)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, GroupKey, GroupMembership, LandArea, LindenAmount, OwnerKey, ParcelFlags,
        ParcelInfo, ParcelStatus, TextureKey, Uuid, group_powers,
    };

    use super::{LandStanding, TransactionGates, sale_cancelled, transaction_gates};
    use crate::social::GroupsModel;

    /// The agent.
    fn me() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xA9))
    }

    /// Somebody else.
    fn neighbour() -> AgentKey {
        AgentKey::from(Uuid::from_u128(0xB7))
    }

    /// The parcel's group.
    fn club() -> GroupKey {
        GroupKey::from(Uuid::from_u128(0xC1))
    }

    /// The region's owner.
    fn landlord() -> Uuid {
        Uuid::from_u128(0xE5)
    }

    /// Membership of the parcel's group with `powers`.
    fn membership(powers: u64) -> GroupsModel {
        let mut model = GroupsModel::default();
        model.apply_memberships(&[GroupMembership {
            group_id: club(),
            group_powers: powers,
            accept_notices: true,
            group_insignia_id: TextureKey::from(Uuid::nil()),
            contribution: LandArea(0),
            group_name: "Club".to_owned(),
        }]);
        model
    }

    /// The agent's standing with `groups`, on a region it neither owns nor
    /// manages.
    fn standing(groups: &GroupsModel) -> LandStanding<'_> {
        LandStanding {
            agent: me(),
            groups,
            god: false,
            region_owner: Some(landlord()),
            manages_estate: false,
            blocks_resale: false,
            pass_banned: false,
        }
    }

    /// A leased parcel of `owner`'s, set to the club, with `flags`.
    fn parcel(owner: OwnerKey, flags: ParcelFlags) -> ParcelInfo {
        let mut parcel = crate::about_land::test_parcel();
        parcel.owner = owner;
        parcel.group = Some(club());
        parcel.status = ParcelStatus::Leased;
        parcel.raw_parcel_flags = flags.bits();
        parcel
    }

    /// The gates with no draft change.
    fn gates(parcel: &ParcelInfo, standing: &LandStanding) -> TransactionGates {
        transaction_gates(parcel, parcel.flags(), standing, Some(club()))
    }

    /// The owner of a leased parcel may sell it, allow its deed and abandon
    /// it, and may not buy it or a pass to it.
    #[test]
    fn an_owner_sells_and_abandons_but_does_not_buy() {
        let groups = membership(0);
        let own = parcel(OwnerKey::Agent(me()), ParcelFlags::USE_PASS_LIST);
        let gates = gates(&own, &standing(&groups));
        assert_eq!(
            gates,
            TransactionGates {
                show_sell: true,
                deed_check: true,
                release: true,
                ..TransactionGates::default()
            }
        );
    }

    /// Land not leased (a sale pending) is the owner's to abandon but not to
    /// sell, as `isParcelModifiableByAgent` says.
    #[test]
    fn an_unleased_parcel_is_not_the_owners_to_sell() {
        let groups = membership(0);
        let mut own = parcel(OwnerKey::Agent(me()), ParcelFlags::from_bits(0));
        own.status = ParcelStatus::LeasePending;
        let gates = gates(&own, &standing(&groups));
        assert!(!gates.show_sell && !gates.show_cancel_sale);
        assert!(gates.release);
    }

    /// A region that blocks resale stops the owner selling, not the estate
    /// manager selling the estate owner's land.
    #[test]
    fn resale_blocks_owners_but_not_the_estate() {
        let groups = membership(0);
        let mut blocked = standing(&groups);
        blocked.blocks_resale = true;
        let own = parcel(OwnerKey::Agent(me()), ParcelFlags::from_bits(0));
        assert!(!gates(&own, &blocked).show_sell);

        let mut manager = blocked;
        manager.manages_estate = true;
        let estate = parcel(
            OwnerKey::Agent(AgentKey::from(landlord())),
            ParcelFlags::FOR_SALE,
        );
        let estate_gates = gates(&estate, &manager);
        assert!(estate_gates.show_cancel_sale && !estate_gates.show_sell);
        // A manager may abandon anybody's land but the estate owner's.
        assert!(!estate_gates.release);
        let tenant = parcel(OwnerKey::Agent(neighbour()), ParcelFlags::from_bits(0));
        assert!(gates(&tenant, &manager).release);
    }

    /// The deed is allowed by ticking the box and done by the group's deed
    /// power, and the contribution box opens on the draft's tick.
    #[test]
    fn the_deed_takes_the_flag_and_the_power() {
        let without = membership(0);
        let own = parcel(OwnerKey::Agent(me()), ParcelFlags::ALLOW_DEED_TO_GROUP);
        assert!(!gates(&own, &standing(&without)).deed);
        let with = membership(group_powers::LAND_DEED);
        let allowed = gates(&own, &standing(&with));
        assert!(allowed.deed && allowed.contribute_check);
        let unticked = parcel(OwnerKey::Agent(me()), ParcelFlags::from_bits(0));
        let gated = transaction_gates(
            &unticked,
            ParcelFlags::from_bits(0),
            &standing(&with),
            Some(club()),
        );
        assert!(!gated.deed && gated.deed_check && !gated.contribute_check);
        let ticked = transaction_gates(
            &unticked,
            ParcelFlags::ALLOW_DEED_TO_GROUP,
            &standing(&with),
            Some(club()),
        );
        assert!(
            ticked.contribute_check && !ticked.deed,
            "the deed waits for Apply"
        );
        // Group land cannot be deeded again.
        let group_land = parcel(OwnerKey::Group(club()), ParcelFlags::ALLOW_DEED_TO_GROUP);
        assert!(!gates(&group_land, &standing(&with)).deed);
        // Not in the parcel's group: the box stays shut.
        let outsider = GroupsModel::default();
        assert!(!gates(&own, &standing(&outsider)).deed_check);
    }

    /// Somebody else's parcel for sale may be bought, for the group only with
    /// the active group's deed power, and not when set to sell to another.
    #[test]
    fn a_parcel_for_sale_may_be_bought() {
        let groups = membership(0);
        let mut offered = parcel(OwnerKey::Agent(neighbour()), ParcelFlags::FOR_SALE);
        offered.sale_price = Some(LindenAmount(500));
        let gates_now = gates(&offered, &standing(&groups));
        assert!(gates_now.buy && !gates_now.buy_for_group);
        let deeders = membership(group_powers::LAND_DEED);
        assert!(gates(&offered, &standing(&deeders)).buy_for_group);
        offered.auth_buyer_id = Some(AgentKey::from(Uuid::from_u128(0x77)));
        assert!(!gates(&offered, &standing(&groups)).buy);
        offered.auth_buyer_id = Some(me());
        assert!(gates(&offered, &standing(&groups)).buy);
        // Not for sale at L$0 without a buyer named.
        offered.auth_buyer_id = None;
        offered.sale_price = Some(LindenAmount(0));
        assert!(!gates(&offered, &standing(&groups)).buy);
        // Public land is always to be claimed.
        let public = parcel(
            OwnerKey::Agent(AgentKey::from(Uuid::nil())),
            ParcelFlags::from_bits(0),
        );
        assert!(gates(&public, &standing(&groups)).buy);
    }

    /// A pass is offered on somebody else's pass-selling parcel, unless a ban
    /// line said the agent is banned from it.
    #[test]
    fn a_pass_needs_a_pass_list_and_no_ban() {
        let groups = membership(0);
        let passes = parcel(OwnerKey::Agent(neighbour()), ParcelFlags::USE_PASS_LIST);
        assert!(gates(&passes, &standing(&groups)).buy_pass);
        let mut banned = standing(&groups);
        banned.pass_banned = true;
        assert!(!gates(&passes, &banned).buy_pass);
        let none = parcel(OwnerKey::Agent(neighbour()), ParcelFlags::from_bits(0));
        assert!(!gates(&none, &standing(&groups)).buy_pass);
    }

    /// The region's owner sees Reclaim in Abandon's place, for land somebody
    /// else holds.
    #[test]
    fn the_region_owner_reclaims_rather_than_abandons() {
        let groups = membership(0);
        let mut owner = standing(&groups);
        owner.region_owner = Some(me().uuid());
        let tenant = parcel(OwnerKey::Agent(neighbour()), ParcelFlags::from_bits(0));
        let gates_now = gates(&tenant, &owner);
        assert!(gates_now.region_owner && gates_now.reclaim && !gates_now.release);
        let own = parcel(OwnerKey::Agent(me()), ParcelFlags::from_bits(0));
        assert!(!gates(&own, &owner).reclaim);
    }

    /// Cancelling a sale clears the flag, the price and the buyer, and keeps
    /// everything else as the grid last said.
    #[test]
    fn a_cancelled_sale_keeps_the_rest_of_the_record() {
        let mut offered = parcel(
            OwnerKey::Agent(me()),
            ParcelFlags::FOR_SALE.union(ParcelFlags::ALLOW_FLY),
        );
        offered.sale_price = Some(LindenAmount(900));
        offered.auth_buyer_id = Some(neighbour());
        let update = sale_cancelled(&offered);
        assert!(!update.parcel_flags.contains(ParcelFlags::FOR_SALE));
        assert!(update.parcel_flags.contains(ParcelFlags::ALLOW_FLY));
        assert_eq!(update.sale_price, Some(LindenAmount(0)));
        assert_eq!(update.auth_buyer_id, None);
        assert_eq!(update.name, offered.name);
    }
}
