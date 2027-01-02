//! The **offers & invites toast host** (`viewer-dialog-offers-invites`): the
//! accept / decline cards the grid throws at the user over
//! `ImprovedInstantMessage` — an **inventory offer**, a **teleport offer / lure**,
//! a **friendship offer** and a **group-membership invitation**.
//!
//! # What it renders
//!
//! `sl-proto` decodes each of these as an
//! [`SlSessionEvent::InstantMessageReceived`] with a distinguishing
//! [`ImDialog`]. This host reads the event stream and, for each of the
//! offer / invite dialogs, raises a card into the **shared notification-host
//! channel** ([`crate::notification_host`]) — top-trailing, priority-ordered,
//! overflow-cycled, so it stacks alongside the catalogue toasts and the sibling
//! script-dialog / permission cards:
//!
//! - **Inventory offer** ([`ImDialog::InventoryOffered`] /
//!   [`ImDialog::TaskInventoryOffered`]): "{giver} has given you an item", the
//!   item name, with **Accept** (file it into the type-appropriate folder),
//!   **Decline** (route it to Trash) and **Block** (mute the giver + decline).
//! - **Teleport offer / lure** ([`ImDialog::LureUser`]): "{offerer} has offered
//!   to teleport you", the offer message, the destination's rating when the
//!   offer states one (Second Life's do, in the binary bucket; OpenSim's do
//!   not), with **Teleport** (accept the lure) and **Decline**. One rated above
//!   the user's maturity preference asks to change that instead, with **Change
//!   and Continue**, which accepts the lure once the grid has the new
//!   preference; one the account may not see at all raises a tip with nothing
//!   to press and is declined for the user.
//! - **Teleport request** ([`ImDialog::TeleportRequest`]): "{requester} is
//!   requesting to be teleported to your location", the request's message,
//!   with **Offer Teleport** (answer with an ordinary offer) and **Decline**.
//!   The protocol has no reply to a request on either grid: yes is an offer,
//!   and no is silence, so Decline and the close **×** send nothing.
//! - **Friendship offer** ([`ImDialog::FriendshipOffered`]): "{agent} is offering
//!   to be your friend", any custom message, with **Accept** (file the calling
//!   card) and **Decline**.
//! - **Group invitation** ([`ImDialog::GroupInvitation`]): "{inviter} has invited
//!   you to join a group", the invite message, any membership fee, with **Join**
//!   (accept the invitation) and **Decline**.
//! - **Calling-card offer** ([`SlSessionEvent::CallingCardOffered`], its own
//!   `OfferCallingCard` message rather than an IM): "{agent} is offering their
//!   calling card", with **Accept** (file it in Calling Cards) and **Decline**.
//!   As in the reference, one from a muted sender or one that arrives under Do
//!   Not Disturb is declined at once rather than held, and the offer waits for
//!   its sender's name before it is shown.
//!
//! Each card **sticks** ([`NotificationKind::Alert`]) until the user answers it.
//! The close **×** declines conservatively (never silently accepting), sending
//! the same protocol reply as the Decline button so no offer is left dangling on
//! the simulator. Like the sibling script dialogs a card is **not persisted**
//! across a relog; an offer that was stored-and-forwarded while the agent was
//! offline re-arrives as a fresh offline IM at login (drained by the session), so
//! nothing is lost by keeping the toast session-local.
//!
//! # What never reaches a card
//!
//! Two filters sit in front of the cards. The alerts-tab auto-accept
//! ([`SETTING_AUTO_ACCEPT_INVENTORY`]) files an inventory offer silently, and
//! the standing **auto-reject modes** ([`crate::auto_reject`]) answer a whole
//! class of offer — every teleport offer, every friendship request, every group
//! invitation — with the mode's canned reply plus the ordinary wire decline, so
//! the sender is answered and nothing is left pending on the simulator. Both run
//! ahead of the Do Not Disturb deferral: an offer that is being answered
//! automatically has nothing to defer.
//!
//! # The protocol replies
//!
//! Each button writes the reply [`Command`] the offer's protocol already models:
//! [`Command::AcceptInventoryOffer`] / [`Command::DeclineInventoryOffer`],
//! [`Command::AcceptTeleportLure`] / [`Command::DeclineTeleportLure`],
//! [`Command::AcceptFriendship`] / [`Command::DeclineFriendship`], and
//! [`Command::AcceptGroupInvitation`] / [`Command::DeclineGroupInvitation`]. The
//! two replies that need a destination folder (accept an inventory offer, accept
//! friendship) resolve it from the live [`InventoryModel`] **at click time** —
//! by then the login inventory fetch has completed — falling back to the agent
//! root when the type-specific system folder is absent.
//!
//! Free-text can appear in an offer body (an inventory item name, a lure /
//! friendship / invite message), so this host — like the script dialog and group
//! notice — pairs with a body-linkification follow-up
//! ([[viewer-url-linkification]]); until that lands the body renders as plain
//! text.

use std::borrow::Cow;

use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button};
use bevy_flair::style::components::ClassList;

use sl_client_bevy::{
    AgentKey, AssetType, Command, FolderType, FriendKey, ImDialog, InstantMessage,
    InventoryFolderKey, InventoryItemOrFolderKey, InventoryOffer, LureId, Maturity, MuteList,
    MuteType, SlCommand, SlEvent, SlSessionEvent, TransactionId,
};

use crate::i18n::{TransArgs, Translator};
use crate::intents::RequestBlock;
use crate::inventory::InventoryModel;
use crate::notification_host::{
    NotificationChannelRoot, ResolveNotification, ToastSpec, adopt_toast,
};
use crate::notifications::{
    NotificationKind, NotificationManager, NotificationPriority, OfferAnswer, ShowNotification,
    ToastButton,
};
use crate::skin::BUTTON_CLASS;
use crate::skin::role_class;
use crate::skin_palette::SkinPalette;
use crate::ui::{column, row};
use crate::ui_element::{ElementCx, UiAction};
use crate::ui_font::UiFont;
use crate::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use crate::world_api::rlv::{
    RlvTeleportCancelLock, SETTING_FORBID_GIVE_TO_RLV, rlv_flag, rlv_is_enabled,
};
use crate::world_api::rlv_gate::RlvGate;
use crate::world_api::rlv_inventory::{
    RlvNotifyLine, is_give_to_rlv_offer, offered_name_for_notice,
};
use crate::world_api::{
    MaturityCeiling, MaturityPreferenceSettled, SetMaturityPreference, highest_shown_maturity,
    may_choose_maturity,
};
use sl_viewer_inventory::rlv_share::{RlvGiveAccepted, shared_root_folder};
use sl_viewer_ui_core::glyph;
use sl_viewer_ui_core::semantic::{Role, Semantic};

/// The catalogue-template sentinel an inventory-offer card reports as. Like the
/// sibling bespoke cards these are not real [`crate::notifications::NOTIFICATIONS`]
/// entries — the cards are bespoke — but the shared toast machinery wants a stable
/// name for its history / response bookkeeping. Named for the reference
/// `UserGiveItem` notification.
const INVENTORY_OFFER_TEMPLATE: &str = "UserGiveItem";

// Bound by the preferences alerts tab, so the key lives in
// `sl-viewer-settings`; the default is declared just below.
pub use sl_viewer_settings::keys::offers_invites::SETTING_AUTO_ACCEPT_INVENTORY;

/// Startup: declare [`SETTING_AUTO_ACCEPT_INVENTORY`] (default off).
fn register_offers_settings(settings: Option<ResMut<crate::settings::ViewerSettings>>) {
    let Some(mut settings) = settings else {
        return;
    };
    settings.register_in(
        &[crate::notifications::NOTIFICATIONS_SECTION],
        SETTING_AUTO_ACCEPT_INVENTORY,
        sl_settings::SettingValue::Bool(false),
        "setting-desc-AutoAcceptNewInventory",
    );
}

/// The template sentinel a teleport-offer card reports as, named for the
/// reference `TeleportOffered` notification.
const TELEPORT_OFFER_TEMPLATE: &str = "TeleportOffered";

/// The template sentinel of a teleport-offer card that asks to change the
/// maturity preference, named for the reference notification.
const TELEPORT_OFFER_EXCLUDED_TEMPLATE: &str = "TeleportOffered_MaturityExceeded";

/// The catalogue tip that tells of a teleport offer the account may not take.
const TELEPORT_OFFER_CLOSED_TEMPLATE: &str = "TeleportOffered_MaturityBlocked";

/// The template sentinel a teleport-request card reports as, named for the
/// reference `TeleportRequest` notification.
const TELEPORT_REQUEST_TEMPLATE: &str = "TeleportRequest";

/// The template sentinel a friendship-offer card reports as, named for the
/// reference `OfferFriendship` notification.
const FRIENDSHIP_OFFER_TEMPLATE: &str = "OfferFriendship";

/// The template sentinel a group-invitation card reports as, named for the
/// reference `JoinGroup` notification.
const GROUP_INVITE_TEMPLATE: &str = "JoinGroup";

/// The template sentinel a calling-card offer card reports as, named for the
/// reference `OfferCallingCard` notification.
const CALLING_CARD_TEMPLATE: &str = "OfferCallingCard";

/// The element id the calling-card offer gallery specimen reports under.
const CALLING_CARD_ELEMENT: &str = "calling-card-offer-toast";

/// The element id the inventory-offer gallery specimen and its inert actions
/// report under.
const INVENTORY_OFFER_ELEMENT: &str = "inventory-offer-toast";

/// The element id the teleport-offer gallery specimen reports under.
const TELEPORT_OFFER_ELEMENT: &str = "teleport-offer-toast";

/// The element id the friendship-offer gallery specimen reports under.
const FRIENDSHIP_OFFER_ELEMENT: &str = "friendship-offer-toast";

/// The element id the group-invitation gallery specimen reports under.
const GROUP_INVITE_ELEMENT: &str = "group-invite-toast";

/// The skin class a card wears (`.sk-toast`), so it inherits the shared toast
/// surface styling.
const CARD_CLASS: &str = "sk-toast";

/// The skin class the body text wears (`.sk-toast-text`).
const TEXT_CLASS: &str = "sk-toast-text";

/// A card's widest allowed width, in logical pixels.
const CARD_MAX_WIDTH: f32 = 360.0;

/// A card's inner padding, in logical pixels.
const CARD_PADDING: f32 = 10.0;

/// A card's border width, in logical pixels — the offer accent is painted on it.
const CARD_BORDER: f32 = 2.0;

/// The gap between a card's stacked rows, in logical pixels.
const CARD_ROW_GAP: f32 = 6.0;

/// The gap between the action buttons, in logical pixels.
const BUTTON_GAP: f32 = 6.0;

/// The card body / button text size, in logical pixels.
const FONT_SIZE: f32 = 14.0;

/// The heading line's text size, in logical pixels.
const HEADING_FONT_SIZE: f32 = 15.0;

/// The width bound for a full-width text line, spanning the card content width
/// less its padding and border — so a wrapped paragraph is the sole inline
/// occupant of a decoration-free box (the `viewer-text-node-padding-measure`
/// constraint).
const FULL_TEXT_MAX_WIDTH: f32 = CARD_MAX_WIDTH - 2.0 * CARD_PADDING - 2.0 * CARD_BORDER;

/// A card's fallback background, used when no skin is loaded — the skin's
/// `.sk-toast` (`var(--surface-bg)`) overrides it.
const CARD_BACKGROUND: Color = Color::srgba(0.10, 0.12, 0.16, 0.98);

/// A card's fallback body text colour — the skin's `.sk-toast-text` overrides it.
const TEXT_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// A dimmer secondary text colour (the fee line, the item / message detail).
const DIM_TEXT_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// A button's fallback background — the skin's `.sk-button` overrides it.
const BUTTON_BACKGROUND: Color = Color::srgb(0.16, 0.19, 0.25);

/// A button's fallback border — the skin's `.sk-button` overrides it.
const BUTTON_BORDER: Color = Color::srgb(0.40, 0.50, 0.62);

/// The inventory-offer accent — a green (a gift), distinct from the sibling
/// cards so the four offer kinds read apart.
const GIFT_ACCENT: Color = Color::srgb(0.45, 0.78, 0.52);

/// The teleport-offer accent — an azure (go there).
const LURE_ACCENT: Color = Color::srgb(0.40, 0.72, 0.92);

/// The friendship-offer accent — a rose.
const FRIEND_ACCENT: Color = Color::srgb(0.92, 0.56, 0.74);

/// The group-invitation accent — a gold.
const GROUP_ACCENT: Color = Color::srgb(0.86, 0.72, 0.36);

/// The calling-card offer accent — a teal, a card to keep.
const CALLING_CARD_ACCENT: Color = Color::srgb(0.38, 0.78, 0.74);

/// The calling-card offer heading glyph (a card index, the inventory's own
/// calling-card glyph).
const CALLING_CARD_GLYPH: &str = "\u{1f4c7}";

/// The inventory-offer heading glyph (a wrapped gift).
const GIFT_GLYPH: &str = "\u{1f381}";

/// The teleport-offer heading glyph (a round pushpin — a location).
const LURE_GLYPH: &str = "\u{1f4cd}";

/// The friendship-offer heading glyph (a handshake).
const FRIEND_GLYPH: &str = "\u{1f91d}";

/// The group-invitation heading glyph (two busts — people).
const GROUP_GLYPH: &str = "\u{1f465}";

/// The plugin: drives the offer / invite cards into the shared notification
/// channel.
#[derive(Debug)]
pub struct OffersInvitesPlugin;

impl Plugin for OffersInvitesPlugin {
    /// Ingest received offer / invite `ImprovedInstantMessage`s into the shared
    /// toast channel.
    fn build(&self, app: &mut App) {
        app.init_resource::<DeferredOffers>()
            .init_resource::<PendingCallingCards>()
            .init_resource::<RlvTeleportCancelLock>()
            .init_resource::<LureAwaitingPreference>()
            // Written for the inventory, the RLV intake, the toasts and the
            // preferences; registered here too so the cards run in a host
            // without them.
            .add_message::<RlvGiveAccepted>()
            .add_message::<RlvNotifyLine>()
            .add_message::<ShowNotification>()
            .add_message::<SetMaturityPreference>()
            .add_message::<MaturityPreferenceSettled>()
            .add_systems(Startup, register_offers_settings)
            .add_systems(
                Update,
                (
                    ingest_offers_invites,
                    ingest_calling_card_offers,
                    take_awaited_lure,
                ),
            );
    }
}

/// Offer / invite cards held back while **Do Not Disturb** is on
/// ([`crate::presence`]), the bespoke-card sibling of the catalogue toast queue
/// in [`crate::notification_host`]: the offer IM is kept verbatim and its card
/// is built for real when the mode is switched off, so an offer is deferred,
/// never dropped. The protocol needs no reply until the user answers, so a held
/// offer stays valid — the same as one the user simply has not clicked yet.
#[derive(Resource, Debug, Default)]
struct DeferredOffers {
    /// The offer / invite IMs held back, oldest first.
    held: Vec<InstantMessage>,
    /// Whether Do Not Disturb was on last frame, so the drain runs on the
    /// falling edge only.
    was_busy: bool,
}

/// Where an offer card is put, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the channel root it is
/// spawned under, the manager that owns the toast, the commands that build
/// it, and where an offer answered without a card is reported to RLV.
#[derive(bevy::ecs::system::SystemParam)]
struct OfferSinks<'w, 's> {
    /// The notification channel the card is spawned under.
    channel: Option<Res<'w, NotificationChannelRoot>>,
    /// The manager that owns the toast.
    manager: ResMut<'w, NotificationManager>,
    /// What builds the card.
    commands: Commands<'w, 's>,
    /// A give-to-`#RLV` folder accepted without a card, for the inventory to
    /// file.
    gives: MessageWriter<'w, RlvGiveAccepted>,
    /// What became of an object's give-to-`#RLV` offer, for `@notify`.
    notices: MessageWriter<'w, RlvNotifyLine>,
    /// Holds a teleport RLV accepted unasked to the end.
    teleport_lock: ResMut<'w, RlvTeleportCancelLock>,
    /// Tells of a teleport offer the account may not take.
    show: MessageWriter<'w, ShowNotification>,
}

/// What an offer is judged by, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the settings that hold the
/// auto-accept and auto-reject policies, our do-not-disturb state, the friend
/// and group rosters an offer is classified against, and the inventory an
/// auto-accepted item is filed into.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct OfferFacts<'w, 's> {
    /// What RLV's `@shownames` leaves of a sender's name.
    display: crate::world_api::rlv_display::RlvDisplayFilter<'w, 's>,
    /// The name cache the anonym of a hidden sender is taken from.
    avatars: Option<Res<'w, crate::world_api::AvatarState>>,
    /// The auto-accept / auto-reject settings.
    settings: Option<Res<'w, crate::settings::ViewerSettings>>,
    /// Our presence, which defers an offer while do-not-disturb is on.
    presence: Option<Res<'w, crate::social::PresenceState>>,
    /// The friend roster, which the from-friends-only policies split on.
    friends: Option<Res<'w, crate::social::FriendsModel>>,
    /// The group roster, likewise for a group invite.
    groups: Option<Res<'w, crate::social::GroupsModel>>,
    /// The inventory an auto-accepted item is filed into.
    inventory: Res<'w, InventoryModel>,
    /// The mute list, which answers an offer from a muted sender before
    /// anything else does ([`muted_offer`]).
    mutes: Option<Res<'w, crate::social::MuteModel>>,
    /// The account's highest maturity rating, which a teleport offer's
    /// destination is held against.
    ceiling: Option<Res<'w, MaturityCeiling>>,
}

impl OfferFacts<'_, '_> {
    /// Whether the user may be taken where the teleport offer `im` leads.
    fn lure_access(&self, im: &InstantMessage) -> LureAccess {
        LureAccess::of(
            im,
            highest_shown_maturity(self.settings.as_deref(), self.ceiling.as_deref()),
            self.ceiling.as_deref().and_then(|ceiling| ceiling.0),
        )
    }

    /// `im` with its sender named as RLV's `@shownames` lets a card name them
    /// ([`RlvDisplayFilter::sender_name`](crate::world_api::rlv_display::RlvDisplayFilter::sender_name)):
    /// a nearby hidden resident's offer, request or invitation comes from their
    /// anonym (`LLOfferInfo`, `LLIMProcessing::processNewMessage`).
    fn named_sender<'im>(&self, im: &'im InstantMessage) -> Cow<'im, InstantMessage> {
        let Some(avatars) = self.avatars.as_deref() else {
            return Cow::Borrowed(im);
        };
        match self
            .display
            .sender_name(avatars, im.from_agent_id, &im.from_agent_name)
        {
            Cow::Borrowed(name) if name == im.from_agent_name => Cow::Borrowed(im),
            name => {
                let mut named = im.clone();
                named.from_agent_name = name.into_owned();
                Cow::Owned(named)
            }
        }
    }
}

/// Read the event stream; for each received offer / invite IM, build its card and
/// raise it into the shared toast channel (or, for an inventory offer under
/// [`SETTING_AUTO_ACCEPT_INVENTORY`], file it silently).
fn ingest_offers_invites(
    mut events: MessageReader<SlEvent>,
    mut sinks: OfferSinks,
    translator: Translator,
    facts: OfferFacts,
    mut deferred: ResMut<DeferredOffers>,
    mut sl: MessageWriter<SlCommand>,
    rlv: RlvGate,
) {
    let Some(channel) = sinks.channel.as_deref().copied() else {
        return;
    };
    let auto_accept = facts
        .settings
        .as_deref()
        .and_then(|settings| {
            settings
                .store()
                .get_bool(SETTING_AUTO_ACCEPT_INVENTORY)
                .ok()
        })
        .unwrap_or(false);
    let policy = crate::auto_reject::RejectPolicy::from_settings(facts.settings.as_deref());
    // Do Not Disturb defers the cards and replays them on the way out, so this
    // frame's work is the fresh offers plus, on the falling edge, the held ones.
    let busy = facts
        .presence
        .as_deref()
        .is_some_and(crate::social::PresenceState::is_do_not_disturb);
    let mut pending: Vec<InstantMessage> = if !busy && deferred.was_busy {
        let held = std::mem::take(&mut deferred.held);
        if !held.is_empty() {
            info!(
                "offers: do-not-disturb ended, showing {} deferred offer(s)",
                held.len()
            );
        }
        held
    } else {
        Vec::new()
    };
    deferred.was_busy = busy;
    for event in events.read() {
        let SlSessionEvent::InstantMessageReceived(im) = &event.0 else {
            continue;
        };
        if matches!(
            im.dialog,
            ImDialog::InventoryOffered
                | ImDialog::TaskInventoryOffered
                | ImDialog::LureUser
                | ImDialog::TeleportRequest
                | ImDialog::FriendshipOffered
                | ImDialog::GroupInvitation
        ) {
            pending.push((**im).clone());
        }
    }
    for im in &pending {
        // An offer from a muted sender is answered as the reference answers it
        // and never reaches the screen.
        if let Some(muted) = facts
            .mutes
            .as_deref()
            .and_then(|mutes| muted_offer(im, mutes.list()))
        {
            answer_muted_offer(im, muted, &facts.inventory, &mut sl);
            if muted == MutedOffer::Decline
                && let Some(offer) = im.inventory_offer()
            {
                RlvGive::of(im, &offer, facts.settings.as_deref()).declined(&mut sinks.notices);
            }
            continue;
        }
        // RLV's say over a teleport offer or request, in the reference's order
        // (`llimprocessing.cpp:1972-2190`): `@accepttp` / `@accepttprequest`
        // accept it over Do Not Disturb and the auto-reject modes alike; else
        // an auto-reject mode answers it; else `@tplure` / `@tprequest`
        // refuse it and tell the sender; else its words are hidden when the
        // user may not read the sender or know where they are.
        //
        // An offer the maturity preference or the account shuts out is not
        // accepted unasked: the user is asked, or told, all the same.
        let teleport = RlvTeleport::of(im.dialog);
        let access = facts.lure_access(im);
        let auto_accepted =
            teleport.and_then(|teleport| Some((teleport, teleport.auto_accepted(&rlv, im)?)));
        let rlv_accepts = auto_accepted.is_some();
        if let Some((teleport, answer)) = auto_accepted
            && access == LureAccess::Open
        {
            info!(
                "offers: RLV accepts the teleport {teleport:?} from {} unasked",
                im.from_agent_id
            );
            if teleport == RlvTeleport::Offer {
                // The user is held to it: the teleport offers no Cancel
                // (`setCanCancelTp(false)`). Accepting a request only sends
                // an offer, which moves nobody.
                sinks.teleport_lock.lock();
            }
            sl.write(SlCommand(answer));
            continue;
        }
        // The standing auto-reject modes (`crate::auto_reject`) answer a whole
        // class of offer before it can raise a card: the canned reply goes out,
        // the offer is declined on the wire, and nothing reaches the screen.
        if !rlv_accepts && let Some(class) = offer_class(im.dialog) {
            let is_friend = facts
                .friends
                .as_deref()
                .is_some_and(|friends| friends.is_friend(im.from_agent_id));
            let already_member = im.group_invitation().is_some_and(|invite| {
                facts
                    .groups
                    .as_deref()
                    .is_some_and(|groups| groups.is_member(invite.group_id))
            });
            if let Some(kind) =
                crate::auto_reject::reject_for(policy, class, is_friend, already_member)
            {
                auto_reject_offer(im, kind, facts.settings.as_deref(), &mut sl);
                continue;
            }
        }
        let mut shown = Cow::Borrowed(im);
        if let Some(teleport) = teleport {
            if !teleport.allowed(&rlv, im.from_agent_id) {
                info!(
                    "offers: RLV refuses the teleport {teleport:?} from {}",
                    im.from_agent_id
                );
                sl.write(SlCommand(Command::AutoResponse {
                    to_agent_id: im.from_agent_id,
                    message: rlv.blocked_tplurerequest_remote(),
                }));
                continue;
            }
            if rlv.hides_teleport_message(im.from_agent_id) && !im.message.is_empty() {
                shown.to_mut().message = translator.get("offer-teleport-message-hidden");
            }
        }
        let im: &InstantMessage = &shown;
        // The card names the sender as RLV lets it (held back under Do Not
        // Disturb as it came, so the name is judged when it is shown).
        let named = facts.named_sender(im);
        let card: &InstantMessage = &named;
        match im.dialog {
            ImDialog::InventoryOffered | ImDialog::TaskInventoryOffered => {
                // An agent's gift is in the inventory already, and Second
                // Life says so with nothing but the offer: fetch the folder
                // it was filed in, as the reference fetches the item.
                if let Some(fetch) = im
                    .inventory_offer()
                    .and_then(|offer| gift_fetch(&facts.inventory, &offer))
                {
                    sl.write(SlCommand(fetch));
                }
                // The alerts-tab auto-accept (the reference
                // `AutoAcceptNewInventory`): file the item silently instead of
                // raising the card. An unresolvable destination (inventory
                // skeleton still loading) falls back to the card so the offer
                // is never dropped. This runs *before* the do-not-disturb
                // deferral: silently filing an item interrupts nobody, so
                // there is nothing to defer. A folder RLV files into `#RLV`
                // is never taken silently (`isGiveToRLVOffer` holds it back).
                let give = im
                    .inventory_offer()
                    .map(|offer| RlvGive::of(im, &offer, facts.settings.as_deref()))
                    .unwrap_or_default();
                if auto_accept
                    && !give.holds_back_auto_accept(&facts.inventory)
                    && let Some(offer) = im.inventory_offer()
                    && inventory_destination(&facts.inventory, offer.asset_type).is_some()
                {
                    accept_inventory_offer(
                        &facts.inventory,
                        offer,
                        &give,
                        &mut sl,
                        &mut sinks.gives,
                        &mut sinks.notices,
                    );
                    continue;
                }
                if busy {
                    deferred.held.push(im.clone());
                    continue;
                }
                if let Some(built) =
                    spawn_inventory_offer_card(&mut sinks.commands, &translator, card, give)
                {
                    adopt_offer_card(&mut sinks.commands, &channel, &mut sinks.manager, built);
                }
            }
            // Answered without the user, so Do Not Disturb defers nothing.
            ImDialog::LureUser if access == LureAccess::Closed => {
                info!(
                    "offers: declining the teleport offer from {}, whose destination the account may not see",
                    im.from_agent_id
                );
                for reply in closed_lure_replies(im, &translator) {
                    sl.write(SlCommand(reply));
                }
                sinks.show.write(closed_lure_tip(card, &translator));
            }
            ImDialog::LureUser
            | ImDialog::TeleportRequest
            | ImDialog::FriendshipOffered
            | ImDialog::GroupInvitation
                if busy =>
            {
                deferred.held.push(im.clone());
            }
            ImDialog::TeleportRequest => {
                if let Some(built) =
                    spawn_teleport_request_card(&mut sinks.commands, &translator, card)
                {
                    adopt_offer_card(&mut sinks.commands, &channel, &mut sinks.manager, built);
                }
            }
            ImDialog::LureUser => {
                let excluded = match access {
                    LureAccess::Excluded(rating) => Some(rating),
                    LureAccess::Open | LureAccess::Closed => None,
                };
                if let Some(built) =
                    spawn_lure_card(&mut sinks.commands, &translator, card, excluded)
                {
                    adopt_offer_card(&mut sinks.commands, &channel, &mut sinks.manager, built);
                }
            }
            ImDialog::FriendshipOffered => {
                if let Some(built) = spawn_friendship_card(&mut sinks.commands, &translator, card) {
                    adopt_offer_card(&mut sinks.commands, &channel, &mut sinks.manager, built);
                }
            }
            ImDialog::GroupInvitation => {
                if let Some(built) = spawn_group_invite_card(&mut sinks.commands, &translator, card)
                {
                    adopt_offer_card(&mut sinks.commands, &channel, &mut sinks.manager, built);
                }
            }
            _ => {}
        }
    }
}

/// What the reference does with an offer from a muted sender
/// (`LLIMProcessing::processNewMessage`, `inventory_offer_handler`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MutedOffer {
    /// Declined on the wire: an inventory offer (`IOR_MUTE`, `IOR_DECLINE`)
    /// and a friendship offer (the `OfferFriendship` notification forced to
    /// Decline).
    Decline,
    /// Dropped unanswered: a teleport offer or request, and a group
    /// invitation from a muted group or inviter.
    Ignore,
}

/// Whether `im` is an offer from a sender `mutes` blocks, and what the
/// reference does with it then. An inventory offer is muted by any entry for
/// its giver, or a by-name entry for its name (`isMuted(id, name)` and
/// `isMuted(null, name)`); the rest by the text-chat test every message
/// gets (`isMuted(from, name, flagTextChat)`) — for an invitation the group
/// is the sender, and its inviter is tried by name.
fn muted_offer(im: &InstantMessage, mutes: &MuteList) -> Option<MutedOffer> {
    let from = im.from_agent_id.uuid();
    let name = im.from_agent_name.as_str();
    match im.dialog {
        ImDialog::InventoryOffered | ImDialog::TaskInventoryOffered => (mutes.is_muted(from)
            || (!name.is_empty() && mutes.has_by_name(name)))
        .then_some(MutedOffer::Decline),
        ImDialog::FriendshipOffered => mutes.text_muted(from, name).then_some(MutedOffer::Decline),
        ImDialog::LureUser | ImDialog::TeleportRequest => {
            mutes.text_muted(from, name).then_some(MutedOffer::Ignore)
        }
        // The group is the sender and the inviter comes as a name only, so a
        // resident blocked by id is found by that name in any of its forms
        // (`LLMuteList::isMuted(username)` — Second Life writes the inviter
        // `first.last`).
        ImDialog::GroupInvitation => {
            (mutes.text_muted(from, name) || mutes.agent_named(name)).then_some(MutedOffer::Ignore)
        }
        _ => None,
    }
}

/// Answer an offer from a muted sender as [`muted_offer`] decided, and log
/// it so the user can see what the mute list swallowed. The reference also
/// sends its busy reply to a muted group's invitation; it is addressed to the
/// group, which reads no reply, so none is sent here.
fn answer_muted_offer(
    im: &InstantMessage,
    muted: MutedOffer,
    inventory: &InventoryModel,
    sl: &mut MessageWriter<SlCommand>,
) {
    info!(
        "offers: {:?} from muted {} ({}) {}",
        im.dialog,
        im.from_agent_name,
        im.from_agent_id,
        match muted {
            MutedOffer::Decline => "declined",
            MutedOffer::Ignore => "ignored",
        }
    );
    if muted == MutedOffer::Ignore {
        return;
    }
    if im.dialog == ImDialog::FriendshipOffered {
        if let Some(decline) = decline_command(im, crate::auto_reject::RejectKind::Friendship) {
            sl.write(SlCommand(decline));
        }
    } else if let Some(offer) = im.inventory_offer() {
        decline_inventory(inventory, &offer, sl);
    } else {
        warn!("offers: a muted inventory offer could not be read, so it was not declined");
    }
}

/// The auto-reject class an offer dialog falls under, or `None` for one no
/// reject mode covers (an inventory offer — the reject family is about *people*
/// reaching for the user's attention, and an item can simply be auto-filed or
/// left on screen).
const fn offer_class(dialog: ImDialog) -> Option<crate::auto_reject::OfferClass> {
    match dialog {
        ImDialog::LureUser | ImDialog::TeleportRequest => {
            Some(crate::auto_reject::OfferClass::Teleport)
        }
        ImDialog::FriendshipOffered => Some(crate::auto_reject::OfferClass::Friendship),
        ImDialog::GroupInvitation => Some(crate::auto_reject::OfferClass::GroupInvite),
        _other => None,
    }
}

/// Answer an auto-rejected offer: send the mode's canned reply (when it has one
/// and the user has not blanked it), then decline it on the wire so nothing is
/// left pending on the simulator, and log what was swallowed — a mode that eats
/// offers invisibly should at least leave a trail.
fn auto_reject_offer(
    im: &InstantMessage,
    kind: crate::auto_reject::RejectKind,
    settings: Option<&crate::settings::ViewerSettings>,
    sl: &mut MessageWriter<SlCommand>,
) {
    info!(
        "offers: auto-rejecting {:?} from {} ({:?})",
        im.dialog, im.from_agent_name, kind
    );
    if let Some(message) = crate::auto_reject::response_text(settings, kind) {
        sl.write(SlCommand(Command::AutoResponse {
            to_agent_id: im.from_agent_id,
            message,
        }));
    }
    if let Some(decline) = decline_command(im, kind) {
        sl.write(SlCommand(decline));
    }
}

/// The wire decline an auto-rejected offer sends — the same reply the user's own
/// Decline button would have written. A teleport *request* has none: it carries
/// no lure to decline, so the canned reply is the whole answer.
fn decline_command(im: &InstantMessage, kind: crate::auto_reject::RejectKind) -> Option<Command> {
    use crate::auto_reject::RejectKind;
    match kind {
        RejectKind::Teleport if im.dialog == ImDialog::LureUser => {
            Some(Command::DeclineTeleportLure {
                from_agent_id: im.from_agent_id,
                lure_id: LureId::from(im.id),
            })
        }
        RejectKind::Teleport => None,
        RejectKind::Friendship => Some(Command::DeclineFriendship {
            transaction_id: TransactionId::from(im.id),
            friend_id: FriendKey::from(im.from_agent_id.uuid()),
            use_offline_cap: im.answered_over_capabilities(),
        }),
        RejectKind::GroupInvite | RejectKind::AlreadyJoinedGroup => {
            let invite = im.group_invitation()?;
            Some(Command::DeclineGroupInvitation {
                group_id: invite.group_id,
                transaction_id: TransactionId::from(invite.transaction_id),
                use_offline_cap: im.answered_over_capabilities(),
            })
        }
    }
}

/// The resolved content of one offer / invite card, ready to render — the live
/// path resolves the decoded IM + i18n into this; the gallery specimens build it
/// from literals, so both render through the one [`build_offer_card`] (the
/// registry rule, [`crate::ui_element`]).
struct OfferContent {
    /// The accent painted on the card border and the default (accept) button.
    accent: Color,
    /// The heading glyph shown before the heading text.
    glyph: String,
    /// The heading line ("Inventory Offer", "Group Invitation", …).
    heading: String,
    /// The body paragraphs — the "who / what" lead, then any detail (item name,
    /// offer message, fee), each a width-bounded wrapping box.
    lines: Vec<String>,
    /// The accept button label ("Accept" / "Teleport" / "Join").
    accept_label: String,
    /// The decline button label ("Decline").
    decline_label: String,
    /// The Block (mute) button label, or `None` when the card omits Block.
    block_label: Option<String>,
}

/// The entities [`build_offer_card`] produced that a caller wires: the card root,
/// the accept / decline boxes, the optional Block box, and the close box.
#[derive(Debug, Clone, Copy)]
struct OfferCard {
    /// The card root node (left with no parent — the caller adopts it).
    root: Entity,
    /// The accept button box.
    accept: Entity,
    /// The decline button box.
    decline: Entity,
    /// The Block (mute) button box, when the card carries one.
    block: Option<Entity>,
    /// The close (×) button box.
    close: Entity,
}

/// Build an offer / invite card's node tree from resolved [`OfferContent`],
/// returning the entities a caller wires. The **root is left with no parent**:
/// the live host adopts it into the shared toast channel via [`adopt_toast`], the
/// gallery specimen parents it under its cell.
fn build_offer_card(commands: &mut Commands, content: &OfferContent) -> OfferCard {
    let root = commands
        .spawn((
            Node {
                max_width: Val::Px(CARD_MAX_WIDTH),
                padding: UiRect::all(Val::Px(CARD_PADDING)),
                border: UiRect::all(Val::Px(CARD_BORDER)),
                ..column(Val::Px(CARD_ROW_GAP))
            },
            BackgroundColor(CARD_BACKGROUND),
            BorderColor::all(content.accent),
            ClassList::new_with_classes([CARD_CLASS]),
            Pickable {
                should_block_lower: true,
                is_hoverable: true,
            },
            Name::new("offer-invite-card"),
        ))
        .id();

    // Close (×), top-trailing — the early-dismiss (conservative decline)
    // affordance.
    let close = spawn_close_button(commands, root);

    // The heading row: the accent glyph then the heading text.
    let heading_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                ..row(Val::Px(6.0))
            },
            Pickable::IGNORE,
            Name::new("offer-invite-heading"),
            ChildOf(root),
        ))
        .id();
    commands.spawn((
        Text::new(content.glyph.clone()),
        UiFont::Sans.at(HEADING_FONT_SIZE),
        TextColor(content.accent),
        Pickable::IGNORE,
        ChildOf(heading_row),
    ));
    commands.spawn((
        Text::new(content.heading.clone()),
        UiFont::Sans.at(HEADING_FONT_SIZE),
        TextColor(TEXT_COLOR),
        ClassList::new_with_classes([TEXT_CLASS]),
        Pickable::IGNORE,
        ChildOf(heading_row),
    ));

    // The body paragraphs — the lead in primary text, any following detail dim —
    // each a width-bounded box so a long line wraps within the card.
    for (index, line) in content.lines.iter().enumerate() {
        let color = if index == 0 {
            TEXT_COLOR
        } else {
            DIM_TEXT_COLOR
        };
        spawn_bounded_text(commands, root, line, FONT_SIZE, color);
    }

    // The bottom action row: accept (the accent default), decline, then the
    // optional Block, trailing-aligned.
    let action_row = commands
        .spawn((
            Node {
                flex_wrap: FlexWrap::Wrap,
                row_gap: Val::Px(BUTTON_GAP),
                justify_content: JustifyContent::End,
                ..row(Val::Px(BUTTON_GAP))
            },
            Name::new("offer-invite-actions"),
            ChildOf(root),
        ))
        .id();
    let accept = spawn_action_button(
        commands,
        action_row,
        OfferAnswer::Accept,
        &content.accept_label,
        content.accent,
        1,
    );
    let decline = spawn_action_button(
        commands,
        action_row,
        OfferAnswer::Decline,
        &content.decline_label,
        BUTTON_BORDER,
        2,
    );
    let block = content.block_label.as_ref().map(|label| {
        spawn_action_button(
            commands,
            action_row,
            OfferAnswer::Block,
            label,
            BUTTON_BORDER,
            3,
        )
    });

    OfferCard {
        root,
        accept,
        decline,
        block,
        close,
    }
}

/// An offer card built and wired by one of the `spawn_*_card` functions, with
/// what [`adopt_offer_card`] needs to raise it.
struct BuiltOffer {
    /// The card's entities.
    card: OfferCard,
    /// What it shows.
    content: OfferContent,
    /// The template it reports as.
    template: &'static str,
    /// Its line in the notification history.
    history: String,
}

/// Adopt a built card into the shared toast channel as a sticky
/// [`Alert`](NotificationKind::Alert), recording a history line. Shared by all
/// five kinds.
fn adopt_offer_card(
    commands: &mut Commands,
    channel: &NotificationChannelRoot,
    manager: &mut NotificationManager,
    built: BuiltOffer,
) {
    let BuiltOffer {
        card,
        content,
        template,
        history,
    } = built;
    adopt_toast(
        commands,
        manager,
        channel,
        card.root,
        ToastSpec {
            kind: NotificationKind::Alert,
            priority: NotificationPriority::Normal,
            template,
            default_button: None,
            history_body: history,
            buttons: [
                Some(ToastButton::answer(
                    OfferAnswer::Accept,
                    content.accept_label.clone(),
                )),
                Some(ToastButton::answer(
                    OfferAnswer::Decline,
                    content.decline_label.clone(),
                )),
                content
                    .block_label
                    .as_ref()
                    .map(|label| ToastButton::answer(OfferAnswer::Block, label.clone())),
            ]
            .into_iter()
            .flatten()
            .collect(),
        },
    );
}

/// Build and wire an **inventory-offer** card. Accept files the item into the
/// type-appropriate system folder (agent root when there is none), Decline routes
/// it to Trash, and Block mutes the giver and declines. Accept / Decline resolve
/// their destination folder from the live [`InventoryModel`] at click time.
fn spawn_inventory_offer_card(
    commands: &mut Commands,
    translator: &Translator,
    im: &InstantMessage,
    give: RlvGive,
) -> Option<BuiltOffer> {
    let offer = im.inventory_offer()?;
    let lead = translator.format(
        "offer-inventory-from",
        &TransArgs::new().text("name", &im.from_agent_name),
    );
    let content = OfferContent {
        accent: GIFT_ACCENT,
        glyph: GIFT_GLYPH.to_owned(),
        heading: translator.get("offer-inventory-heading"),
        lines: vec![lead.clone(), format!("\u{201c}{}\u{201d}", im.message)],
        accept_label: translator.get("offer-button-accept"),
        decline_label: translator.get("offer-button-decline"),
        block_label: Some(translator.get("offer-button-block")),
    };
    let card = build_offer_card(commands, &content);
    let built = BuiltOffer {
        card,
        content,
        template: INVENTORY_OFFER_TEMPLATE,
        history: lead,
    };

    let root = card.root;
    let giver = offer.from_agent_id;
    let giver_name = im.from_agent_name.clone();

    // Accept: resolve the destination folder from the live inventory and file the
    // item into it (agent root when the type folder is absent); a give-to-`#RLV`
    // folder goes on into `#RLV`.
    let accepted = give.clone();
    commands.entity(card.accept).observe(
        move |_activate: On<Activate>,
              inventory: Res<InventoryModel>,
              mut sl: MessageWriter<SlCommand>,
              mut gives: MessageWriter<RlvGiveAccepted>,
              mut notices: MessageWriter<RlvNotifyLine>,
              mut resolves: MessageWriter<ResolveNotification>| {
            accept_inventory_offer(
                &inventory,
                offer,
                &accepted,
                &mut sl,
                &mut gives,
                &mut notices,
            );
            resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
        },
    );

    // Decline: route the item to Trash.
    let declined = give.clone();
    commands.entity(card.decline).observe(
        move |_activate: On<Activate>,
              inventory: Res<InventoryModel>,
              mut sl: MessageWriter<SlCommand>,
              mut notices: MessageWriter<RlvNotifyLine>,
              mut resolves: MessageWriter<ResolveNotification>| {
            decline_inventory(&inventory, &offer, &mut sl);
            declined.declined(&mut notices);
            resolves.write(ResolveNotification::chose(root, OfferAnswer::Decline));
        },
    );

    // Block: decline the item and mute the giver (the sending agent, or the owner
    // of the sending object for a task offer).
    if let Some(block) = card.block {
        let blocked = give.clone();
        commands.entity(block).observe(
            move |_activate: On<Activate>,
                  inventory: Res<InventoryModel>,
                  mut sl: MessageWriter<SlCommand>,
                  mut notices: MessageWriter<RlvNotifyLine>,
                  mut blocks: MessageWriter<RequestBlock>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                decline_inventory(&inventory, &offer, &mut sl);
                blocked.declined(&mut notices);
                blocks.write(RequestBlock::new(
                    giver.uuid(),
                    giver_name.clone(),
                    MuteType::Agent,
                ));
                resolves.write(ResolveNotification::chose(root, OfferAnswer::Block));
            },
        );
    }

    // Close ×: conservative decline (route to Trash), never a silent accept.
    commands.entity(card.close).observe(
        move |_activate: On<Activate>,
              inventory: Res<InventoryModel>,
              mut sl: MessageWriter<SlCommand>,
              mut notices: MessageWriter<RlvNotifyLine>,
              mut resolves: MessageWriter<ResolveNotification>| {
            decline_inventory(&inventory, &offer, &mut sl);
            give.declined(&mut notices);
            resolves.write(ResolveNotification::dismissed(root));
        },
    );
    Some(built)
}

/// What RLV makes of an inventory offer: the reference's "give to `#RLV`"
/// (`RlvInventory::isGiveToRLVOffer` and the RLVa blocks of
/// `LLOfferInfo::inventory_offer_callback`, `llviewermessage.cpp:2262`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RlvGive {
    /// RLV is on and the offer is a folder named `#RLV/~…`: its fate is
    /// reported to `@notify`, whatever becomes of it.
    prefixed: bool,
    /// …and `RestrainedLoveForbidGiveToRLV` is off, so it is filed into
    /// `#RLV` on the accept.
    file: bool,
    /// The folder's name, quotes left off.
    folder_name: String,
    /// The name an object's offer gives for a notice; `None` for an agent's,
    /// which is never reported, and for one without a location (OpenSim).
    notice_name: Option<String>,
}

impl RlvGive {
    /// What RLV makes of `offer`, under `settings`.
    fn of(
        im: &InstantMessage,
        offer: &InventoryOffer,
        settings: Option<&crate::settings::ViewerSettings>,
    ) -> Self {
        let text = im.message.as_str();
        let prefixed = rlv_is_enabled(settings)
            && is_give_to_rlv_offer(text, offer.asset_type == AssetType::Folder, offer.from_task);
        if !prefixed {
            return Self::default();
        }
        let notice_name = offer
            .from_task
            .then(|| offered_name_for_notice(text))
            .flatten();
        let folder_name = if offer.from_task {
            notice_name
                .or_else(|| text.strip_prefix('\'')?.strip_suffix('\''))
                .unwrap_or(text)
        } else {
            text
        };
        Self {
            prefixed,
            file: !rlv_flag(settings, SETTING_FORBID_GIVE_TO_RLV),
            folder_name: folder_name.to_owned(),
            notice_name: notice_name.map(str::to_owned),
        }
    }

    /// The offer is filed into `#RLV` and there is one, which the reference
    /// requires before it holds the offer back from auto-accept.
    fn holds_back_auto_accept(&self, inventory: &InventoryModel) -> bool {
        self.file && shared_root_folder(inventory).is_some()
    }

    /// Tell the `@notify` subscribers the offer was declined.
    fn declined(&self, notices: &mut MessageWriter<RlvNotifyLine>) {
        if self.prefixed
            && let Some(name) = &self.notice_name
        {
            notices.write(RlvNotifyLine(format!("declined inv_offer {name}")));
        }
    }
}

/// Accept an inventory offer into the folder for its type — or, for a
/// give-to-`#RLV` object's offer, into `#RLV` — and have a give-to-`#RLV`
/// folder filed, or report it accepted elsewhere where filing is forbidden.
fn accept_inventory_offer(
    inventory: &InventoryModel,
    offer: InventoryOffer,
    give: &RlvGive,
    sl: &mut MessageWriter<SlCommand>,
    gives: &mut MessageWriter<RlvGiveAccepted>,
    notices: &mut MessageWriter<RlvNotifyLine>,
) {
    let into_rlv = (give.file && offer.from_task)
        .then(|| shared_root_folder(inventory))
        .flatten();
    if let Some(folder_id) = into_rlv.or_else(|| inventory_destination(inventory, offer.asset_type))
    {
        sl.write(SlCommand(Command::AcceptInventoryOffer {
            offer,
            folder_id,
        }));
    }
    if give.file {
        gives.write(RlvGiveAccepted {
            offer_id: offer.transaction_id,
            folder: match offer.item_id {
                Some(InventoryItemOrFolderKey::Folder(folder)) => Some(folder),
                _ => None,
            },
            name: give.folder_name.clone(),
            from_object: offer.from_task,
        });
    } else if give.prefixed
        && let Some(name) = &give.notice_name
    {
        notices.write(RlvNotifyLine(format!("accepted_in_inv inv_offer {name}")));
    }
}

/// The system folder a freshly accepted inventory offer of a given asset type is
/// filed into — the type-appropriate folder, or the agent root when the asset
/// type has no same-named system folder or the type folder has not loaded.
fn inventory_destination(
    inventory: &InventoryModel,
    asset_type: AssetType,
) -> Option<InventoryFolderKey> {
    let folder_type = FolderType::default_for(asset_type);
    let typed = if matches!(folder_type, FolderType::None) {
        None
    } else {
        inventory.folder_by_type(folder_type)
    };
    typed.or_else(|| inventory.folder_by_type(FolderType::RootInventory))
}

/// The fetch that brings an agent's gift into the model: its type's folder
/// (the root for a folder), where both grids file it when the offer is made
/// (`book/src/gridspec/inventory.md` § Giving). `None` for an object's offer,
/// which files nothing until it is accepted, and when the folder is unknown.
fn gift_fetch(inventory: &InventoryModel, offer: &InventoryOffer) -> Option<Command> {
    if offer.from_task {
        return None;
    }
    let folder = match offer.item_id? {
        InventoryItemOrFolderKey::Item(_) => inventory_destination(inventory, offer.asset_type)?,
        InventoryItemOrFolderKey::Folder(_) => {
            inventory.folder_by_type(FolderType::RootInventory)?
        }
    };
    Some(Command::FetchInventoryFolders(vec![folder]))
}

/// Write the decline reply for an inventory offer, routing the item to Trash (the
/// agent root when Trash has not loaded). A missing destination drops the reply
/// rather than sending a nil folder.
///
/// An agent's gift is already in the inventory when its offer arrives, on both
/// grids, and Second Life does nothing with the decline
/// (`book/src/gridspec/inventory.md` § Giving): so the gift the offer names is
/// moved to the Trash here as well, as the reference's `LLDiscardAgentOffer`
/// does. OpenSim moves it there on the decline itself, and the second move
/// finds it there. An object's offer names nothing filed yet.
fn decline_inventory(
    inventory: &InventoryModel,
    offer: &InventoryOffer,
    sl: &mut MessageWriter<SlCommand>,
) {
    let trash = inventory
        .folder_by_type(FolderType::Trash)
        .or_else(|| inventory.folder_by_type(FolderType::RootInventory));
    if let Some(trash_folder_id) = trash {
        sl.write(SlCommand(Command::DeclineInventoryOffer {
            offer: *offer,
            trash_folder_id,
        }));
        if let Some(discard) = discard_command(offer, trash_folder_id) {
            sl.write(SlCommand(discard));
        }
    }
}

/// The move that discards a declined agent's gift into `trash`, or `None`
/// for an offer that names nothing filed (an object's).
fn discard_command(offer: &InventoryOffer, trash: InventoryFolderKey) -> Option<Command> {
    if offer.from_task {
        return None;
    }
    Some(match offer.item_id? {
        InventoryItemOrFolderKey::Item(item_id) => Command::MoveInventoryItem {
            item_id,
            folder_id: trash,
            new_name: String::new(),
        },
        InventoryItemOrFolderKey::Folder(folder_id) => Command::MoveInventoryFolder {
            folder_id,
            parent_id: trash,
        },
    })
}

/// Whether the user may be taken where a teleport offer leads, by the
/// destination's maturity rating: the reference's choice between its three
/// `TeleportOffered` notifications (`LLIMProcessing::processNewMessage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LureAccess {
    /// Yes, or the offer states no rating (every OpenSim offer).
    Open,
    /// Not with the present preference, which excludes this rating, but the
    /// account may choose to see it.
    Excluded(Maturity),
    /// The account may not see the rating at all.
    Closed,
}

impl LureAccess {
    /// Judge the offer `im` for an account that is shown ratings up to
    /// `preferred` and may choose up to `ceiling`.
    fn of(im: &InstantMessage, preferred: Maturity, ceiling: Option<Maturity>) -> Self {
        let Some(rating @ (Maturity::Mature | Maturity::Adult)) = im
            .lure_destination()
            .map(|destination| destination.maturity)
        else {
            return Self::Open;
        };
        if !may_choose_maturity(rating, ceiling) {
            Self::Closed
        } else if rating.permitted_by(preferred) {
            Self::Open
        } else {
            Self::Excluded(rating)
        }
    }
}

/// What the offerer of a teleport the account may not take is sent: a line
/// saying so, and the decline (`teleport_region_info_cb`). The line is an
/// ordinary instant message; the decline itself reaches nobody on either grid.
fn closed_lure_replies(im: &InstantMessage, translator: &Translator) -> [Command; 2] {
    [
        Command::InstantMessage {
            to_agent_id: im.from_agent_id,
            message: translator.get("offer-teleport-closed-reply"),
        },
        Command::DeclineTeleportLure {
            from_agent_id: im.from_agent_id,
            lure_id: LureId::from(im.id),
        },
    ]
}

/// The tip that tells the user of a teleport offer the account may not take.
fn closed_lure_tip(im: &InstantMessage, translator: &Translator) -> ShowNotification {
    ShowNotification::new(TELEPORT_OFFER_CLOSED_TEMPLATE)
        .arg("NAME_SLURL", im.from_agent_name.clone())
        .arg("MESSAGE", im.message.clone())
        .arg(
            "MATURITY_STR",
            lure_rating_key(im)
                .map(|key| translator.get(key))
                .unwrap_or_default(),
        )
}

/// A teleport offer the user took by agreeing to change their maturity
/// preference, held until the grid has the new one: it refuses a lure sent
/// ahead of that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AwaitedLure {
    /// The preference asked for.
    asked: Maturity,
    /// The destination's rating.
    rating: Maturity,
    /// Who made the offer.
    from_agent_id: AgentKey,
    /// The offer.
    lure_id: LureId,
}

impl AwaitedLure {
    /// What turns the offer down.
    const fn decline(self) -> Command {
        Command::DeclineTeleportLure {
            from_agent_id: self.from_agent_id,
            lure_id: self.lure_id,
        }
    }
}

/// The [`AwaitedLure`], if there is one.
#[derive(Resource, Debug, Default)]
struct LureAwaitingPreference(Option<AwaitedLure>);

/// What taking an excluded teleport offer needs, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam).
#[derive(bevy::ecs::system::SystemParam)]
struct ExcludedLureTaker<'w> {
    /// Where the preference is kept.
    settings: Option<Res<'w, crate::settings::ViewerSettings>>,
    /// The account's highest rating.
    ceiling: Option<Res<'w, MaturityCeiling>>,
    /// The offer held until the grid has the preference.
    awaiting: ResMut<'w, LureAwaitingPreference>,
    /// Asks for the new preference.
    preference: MessageWriter<'w, SetMaturityPreference>,
}

impl ExcludedLureTaker<'_> {
    /// Take the offer `lure_id`, whose destination the preference excluded
    /// when its card was raised: raise the preference to `rating` and hold the
    /// offer until the grid has it. A preference raised since then is not
    /// lowered, and the offer is taken at once.
    fn take(
        &mut self,
        rating: Maturity,
        from_agent_id: AgentKey,
        lure_id: LureId,
        sl: &mut MessageWriter<SlCommand>,
    ) {
        let preferred = highest_shown_maturity(self.settings.as_deref(), self.ceiling.as_deref());
        let shown = rating.permitted_by(preferred);
        // While another offer waits, the setting is ahead of the grid.
        if shown && self.awaiting.0.is_none() {
            sl.write(SlCommand(Command::AcceptTeleportLure { lure_id }));
            return;
        }
        let asked = if shown { preferred } else { rating };
        self.preference.write(SetMaturityPreference(asked));
        let replaced = self.awaiting.0.replace(AwaitedLure {
            asked,
            rating,
            from_agent_id,
            lure_id,
        });
        // One can only go to one place: the offer taken last.
        if let Some(replaced) = replaced {
            sl.write(SlCommand(replaced.decline()));
        }
    }
}

/// Take the offer that waited for the grid to store a new maturity preference,
/// or decline it where the grid would not: the preference's own conversation
/// has told the user of that.
fn take_awaited_lure(
    mut events: MessageReader<SlEvent>,
    mut settled: MessageReader<MaturityPreferenceSettled>,
    mut awaiting: ResMut<LureAwaitingPreference>,
    mut sl: MessageWriter<SlCommand>,
) {
    // A login starts over: the offer was made to the last session.
    if events
        .read()
        .any(|event| matches!(event.0, SlSessionEvent::Account(_)))
    {
        awaiting.0 = None;
    }
    for outcome in settled.read() {
        let Some(lure) = awaiting.0.take_if(|lure| lure.asked == outcome.asked) else {
            continue;
        };
        sl.write(SlCommand(if lure.rating.permitted_by(outcome.stored) {
            Command::AcceptTeleportLure {
                lure_id: lure.lure_id,
            }
        } else {
            info!(
                "offers: declining the teleport offer from {}: the grid kept the maturity preference {:?}",
                lure.from_agent_id, outcome.stored
            );
            lure.decline()
        }));
    }
}

/// Build and wire a **teleport-offer / lure** card. Teleport accepts the lure
/// (teleporting to the offer's location), Decline sends the lure-declined reply.
///
/// `excluded` is the destination's rating where the maturity preference shuts
/// it out: the card then asks to change that, and its accept button does so
/// before it takes the offer ([`ExcludedLureTaker`]).
fn spawn_lure_card(
    commands: &mut Commands,
    translator: &Translator,
    im: &InstantMessage,
    excluded: Option<Maturity>,
) -> Option<BuiltOffer> {
    let from_agent_id = im.from_agent_id;
    let lure_id = LureId::from(im.id);
    let lead = translator.format(
        "offer-teleport-from",
        &TransArgs::new().text("name", &im.from_agent_name),
    );
    let mut lines = vec![lead.clone()];
    if !im.message.is_empty() {
        lines.push(im.message.clone());
    }
    if let Some(rating) = lure_rating_key(im) {
        lines.push(translator.format(
            "offer-teleport-rating",
            &TransArgs::new().text("rating", &translator.get(rating)),
        ));
        if excluded.is_some() {
            lines.push(translator.format(
                "offer-teleport-excluded",
                &TransArgs::new().text("rating", &translator.get(rating).to_lowercase()),
            ));
        }
    }
    let content = OfferContent {
        accent: LURE_ACCENT,
        glyph: LURE_GLYPH.to_owned(),
        heading: translator.get("offer-teleport-heading"),
        lines,
        accept_label: translator.get(if excluded.is_some() {
            "offer-button-change-and-continue"
        } else {
            "offer-button-teleport"
        }),
        decline_label: translator.get("offer-button-decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    let built = BuiltOffer {
        card,
        content,
        template: if excluded.is_some() {
            TELEPORT_OFFER_EXCLUDED_TEMPLATE
        } else {
            TELEPORT_OFFER_TEMPLATE
        },
        history: lead,
    };

    let root = card.root;

    // Accept: teleport to the offered location, with the preference that lets
    // the user in.
    if let Some(rating) = excluded {
        commands.entity(card.accept).observe(
            move |_activate: On<Activate>,
                  mut taker: ExcludedLureTaker,
                  mut sl: MessageWriter<SlCommand>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                taker.take(rating, from_agent_id, lure_id, &mut sl);
                resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
            },
        );
    } else {
        commands.entity(card.accept).observe(
            move |_activate: On<Activate>,
                  mut sl: MessageWriter<SlCommand>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                sl.write(SlCommand(Command::AcceptTeleportLure { lure_id }));
                resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
            },
        );
    }

    // Decline (and the conservative close ×): send the lure-declined reply.
    for (button, answer) in [
        (card.decline, Some(OfferAnswer::Decline)),
        (card.close, None),
    ] {
        commands.entity(button).observe(
            move |_activate: On<Activate>,
                  mut sl: MessageWriter<SlCommand>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                sl.write(SlCommand(Command::DeclineTeleportLure {
                    from_agent_id,
                    lure_id,
                }));
                resolves.write(ResolveNotification::answered(root, answer));
            },
        );
    }
    Some(built)
}

/// The locale key naming the rating of the region a teleport offer leads to,
/// when the offer states one.
///
/// Second Life's offers do, in their binary bucket, and the reference viewer
/// shows it on the offer so the user knows before pressing Teleport; OpenSim's
/// bucket is empty and its offers say nothing of the destination.
fn lure_rating_key(im: &InstantMessage) -> Option<&'static str> {
    match im.lure_destination()?.maturity {
        Maturity::Pg => Some("offer-rating-general"),
        Maturity::Mature => Some("offer-rating-moderate"),
        Maturity::Adult => Some("offer-rating-adult"),
        _unrated => None,
    }
}

/// Build and wire a **teleport-request** card: somebody asking to be offered a
/// teleport. Offer Teleport answers with an ordinary offer to the requester.
///
/// Decline and the close × send **nothing**: there is no message that turns a
/// request down, on either grid — the reference viewer's No button is silent
/// too — so the card is simply dismissed.
fn spawn_teleport_request_card(
    commands: &mut Commands,
    translator: &Translator,
    im: &InstantMessage,
) -> Option<BuiltOffer> {
    let requester = im.from_agent_id;
    let lead = translator.format(
        "offer-teleport-request-from",
        &TransArgs::new().text("name", &im.from_agent_name),
    );
    let mut lines = vec![lead.clone()];
    if !im.message.is_empty() {
        lines.push(im.message.clone());
    }
    let content = OfferContent {
        accent: LURE_ACCENT,
        glyph: LURE_GLYPH.to_owned(),
        heading: translator.get("offer-teleport-request-heading"),
        lines,
        accept_label: translator.get("offer-button-offer-teleport"),
        decline_label: translator.get("offer-button-decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    let built = BuiltOffer {
        card,
        content,
        template: TELEPORT_REQUEST_TEMPLATE,
        history: lead,
    };

    let root = card.root;

    // Accept: the answer to a request is an offer.
    commands.entity(card.accept).observe(
        move |_activate: On<Activate>,
              mut sl: MessageWriter<SlCommand>,
              mut resolves: MessageWriter<ResolveNotification>| {
            sl.write(SlCommand(teleport_request_answer(requester)));
            resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
        },
    );

    // Decline and the close ×: nothing to send.
    for (button, answer) in [
        (card.decline, Some(OfferAnswer::Decline)),
        (card.close, None),
    ] {
        commands.entity(button).observe(
            move |_activate: On<Activate>, mut resolves: MessageWriter<ResolveNotification>| {
                resolves.write(ResolveNotification::answered(root, answer));
            },
        );
    }
    Some(built)
}

/// Which of the two teleport IMs RLV is asked about — they answer to different
/// behaviours, and are accepted differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RlvTeleport {
    /// A teleport offer (`IM_LURE_USER`): `@accepttp`, `@tplure`.
    Offer,
    /// A teleport request (`IM_TELEPORT_REQUEST`): `@accepttprequest`,
    /// `@tprequest`.
    Request,
}

impl RlvTeleport {
    /// The teleport IM `dialog` is, if it is one.
    const fn of(dialog: ImDialog) -> Option<Self> {
        match dialog {
            ImDialog::LureUser => Some(Self::Offer),
            ImDialog::TeleportRequest => Some(Self::Request),
            _other => None,
        }
    }

    /// The answer RLV gives `im` without asking the user — accepting the
    /// offer, or answering the request with an offer, as the card's own
    /// accept button would — or `None` when the user is to be asked.
    fn auto_accepted(self, rlv: &RlvGate, im: &InstantMessage) -> Option<Command> {
        match self {
            Self::Offer => rlv.auto_accepts_teleport_offer(im.from_agent_id).then(|| {
                Command::AcceptTeleportLure {
                    lure_id: LureId::from(im.id),
                }
            }),
            Self::Request => rlv
                .auto_accepts_teleport_request(im.from_agent_id)
                .then(|| teleport_request_answer(im.from_agent_id)),
        }
    }

    /// Whether RLV lets the user take this up at all (`@tplure`,
    /// `@tprequest`).
    fn allowed(self, rlv: &RlvGate, sender: AgentKey) -> bool {
        match self {
            Self::Offer => rlv.allows_teleport_offer(sender),
            Self::Request => rlv.allows_teleport_request(sender),
        }
    }
}

/// What agreeing to a teleport request sends: an offer to the requester, with
/// no message of its own.
fn teleport_request_answer(requester: AgentKey) -> Command {
    Command::OfferTeleport {
        targets: vec![requester],
        message: String::new(),
    }
}

/// Build and wire a **friendship-offer** card. Accept adds the friend (filing the
/// calling card resolved from the live inventory), Decline sends the
/// friendship-declined reply.
fn spawn_friendship_card(
    commands: &mut Commands,
    translator: &Translator,
    im: &InstantMessage,
) -> Option<BuiltOffer> {
    let transaction_id = TransactionId::from(im.id);
    // The reference answers an offer that was kept while the agent was away
    // over the AcceptFriendship / DeclineFriendship capabilities wherever the
    // region grants them (`friendship_offer_callback`), whichever road brought
    // it: an offer read over `ReadOfflineMsgs` has no transaction id to answer
    // over UDP.
    let use_offline_cap = im.answered_over_capabilities();
    let lead = translator.format(
        "offer-friendship-from",
        &TransArgs::new().text("name", &im.from_agent_name),
    );
    let mut lines = vec![lead.clone()];
    if !im.message.is_empty() {
        lines.push(im.message.clone());
    }
    let content = OfferContent {
        accent: FRIEND_ACCENT,
        glyph: FRIEND_GLYPH.to_owned(),
        heading: translator.get("offer-friendship-heading"),
        lines,
        accept_label: translator.get("offer-button-accept"),
        decline_label: translator.get("offer-button-decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    let built = BuiltOffer {
        card,
        content,
        template: FRIENDSHIP_OFFER_TEMPLATE,
        history: lead,
    };

    let root = card.root;
    let friend_id = FriendKey::from(im.from_agent_id.uuid());

    // Accept: resolve the calling-card folder from the live inventory and add the
    // friend (agent root when there is no Calling Cards folder).
    commands.entity(card.accept).observe(
        move |_activate: On<Activate>,
              inventory: Res<InventoryModel>,
              mut sl: MessageWriter<SlCommand>,
              mut resolves: MessageWriter<ResolveNotification>| {
            if let Some(calling_card_folder) = calling_card_folder(&inventory) {
                sl.write(SlCommand(Command::AcceptFriendship {
                    transaction_id,
                    friend_id,
                    calling_card_folder,
                    use_offline_cap,
                }));
                // The session adds the friend as it accepts, and says so in no
                // friend event: re-read the buddy list, after the accept.
                sl.write(SlCommand(Command::QueryFriends));
            }
            resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
        },
    );

    // Decline (and the conservative close ×): send the friendship-declined reply.
    for (button, answer) in [
        (card.decline, Some(OfferAnswer::Decline)),
        (card.close, None),
    ] {
        commands.entity(button).observe(
            move |_activate: On<Activate>,
                  mut sl: MessageWriter<SlCommand>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                sl.write(SlCommand(Command::DeclineFriendship {
                    transaction_id,
                    friend_id,
                    use_offline_cap,
                }));
                resolves.write(ResolveNotification::answered(root, answer));
            },
        );
    }
    Some(built)
}

/// A calling card another resident offered us (`OfferCallingCard`), as the
/// session reported it: who offers it, and the transaction to answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CallingCardOffer {
    /// The resident offering their card.
    from: AgentKey,
    /// The offer's transaction, echoed by the accept or decline.
    transaction: TransactionId,
}

/// Calling-card offers whose sender's name has not resolved yet, oldest first.
///
/// The card names the sender, and the offer carries only an id. The reference
/// reads the name off the sender's avatar object and drops an offer from
/// anyone not in view with a warning (`process_offer_callingcard`); here the
/// name is asked of the name cache, which knows every resident it has heard
/// of, and the offer waits for the answer — so an offer from someone out of
/// view is shown rather than lost.
#[derive(Resource, Debug, Default)]
struct PendingCallingCards {
    /// The offers waiting for their sender's name.
    waiting: Vec<CallingCardOffer>,
}

/// What becomes of a calling-card offer ([`judge_calling_card`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum CallingCardVerdict {
    /// Declined at once: the sender is muted, or Do Not Disturb is on.
    Decline,
    /// Kept until the sender's name resolves.
    Wait,
    /// Asked about, on a card naming the sender.
    Ask {
        /// The sender's name as the card shows it.
        name: String,
    },
}

/// Judge a calling-card offer as the reference does
/// (`process_offer_callingcard`): one from a resident whose text chat is
/// muted, or one that arrives while Do Not Disturb is on, is declined at once;
/// anything else asks, once the sender has a name to ask with.
///
/// `shown` is the sender's name as surfaces draw it and `legacy` their grid
/// name, which a by-name mute matches. A mute by id needs no name, so a muted
/// sender is declined even while their name is still unknown.
fn judge_calling_card(
    from: AgentKey,
    shown: Option<&str>,
    legacy: Option<&str>,
    busy: bool,
    mutes: Option<&MuteList>,
) -> CallingCardVerdict {
    let muted =
        mutes.is_some_and(|mutes| mutes.text_muted(from.uuid(), legacy.unwrap_or_default()));
    if busy || muted {
        return CallingCardVerdict::Decline;
    }
    match shown {
        Some(name) => CallingCardVerdict::Ask {
            name: name.to_owned(),
        },
        None => CallingCardVerdict::Wait,
    }
}

/// The replies that turn a calling-card offer down: the decline, and — when Do
/// Not Disturb is on and a reply is configured — the busy reply to the sender,
/// as the reference's decline sends it (`send_do_not_disturb_message`).
fn calling_card_decline(offer: CallingCardOffer, busy_reply: Option<String>) -> Vec<Command> {
    let mut replies = vec![Command::DeclineCallingCard(offer.transaction)];
    if let Some(message) = busy_reply {
        replies.push(Command::AutoResponse {
            to_agent_id: offer.from,
            message,
        });
    }
    replies
}

/// The Do Not Disturb reply owed to `sender` by a declined calling card:
/// `None` unless the mode is on and its reply is not blanked.
fn calling_card_busy_reply(
    presence: Option<&crate::social::PresenceState>,
    settings: Option<&crate::settings::ViewerSettings>,
    sets: Option<&crate::contact_sets::ContactSets>,
    sender: AgentKey,
) -> Option<String> {
    if !presence.is_some_and(crate::social::PresenceState::is_do_not_disturb) {
        return None;
    }
    crate::presence::reply_text(
        settings,
        sets,
        sender,
        crate::presence::ReplyMode::DoNotDisturb,
    )
}

/// What a calling-card offer's decline reads besides the offer, bundled as
/// one [`SystemParam`](bevy::ecs::system::SystemParam): the presence that
/// says whether a busy reply is owed, and the settings and contact sets that
/// hold its text.
#[derive(Debug, bevy::ecs::system::SystemParam)]
struct BusyReplyFacts<'w> {
    /// Our presence — Do Not Disturb.
    presence: Option<Res<'w, crate::social::PresenceState>>,
    /// The configured busy reply.
    settings: Option<Res<'w, crate::settings::ViewerSettings>>,
    /// A contact set's own busy reply for the sender.
    sets: Option<Res<'w, crate::contact_sets::ContactSets>>,
}

impl BusyReplyFacts<'_> {
    /// The busy reply owed to `sender`, if any ([`calling_card_busy_reply`]).
    fn reply_to(&self, sender: AgentKey) -> Option<String> {
        calling_card_busy_reply(
            self.presence.as_deref(),
            self.settings.as_deref(),
            self.sets.as_deref(),
            sender,
        )
    }
}

/// Who a calling-card offer is from, bundled as one
/// [`SystemParam`](bevy::ecs::system::SystemParam): the offers still waiting
/// for a name, the name cache that answers them, and the mute list that
/// declines a blocked sender.
#[derive(bevy::ecs::system::SystemParam)]
struct CallingCardSenders<'w> {
    /// The offers waiting for their sender's name.
    pending: ResMut<'w, PendingCallingCards>,
    /// The name cache a sender's name is read from and asked of.
    avatars: Option<ResMut<'w, crate::world_api::AvatarState>>,
    /// The mute list.
    mutes: Option<Res<'w, crate::social::MuteModel>>,
}

/// Read calling-card offers off the event stream and answer each as
/// [`judge_calling_card`] decides: decline it, raise its card, or ask the name
/// cache for its sender and look again next frame.
fn ingest_calling_card_offers(
    mut events: MessageReader<SlEvent>,
    mut sinks: OfferSinks,
    translator: Translator,
    busy_facts: BusyReplyFacts,
    senders: CallingCardSenders,
    mut sl: MessageWriter<SlCommand>,
    display: crate::world_api::rlv_display::RlvDisplayFilter,
) {
    let CallingCardSenders {
        mut pending,
        mut avatars,
        mutes,
    } = senders;
    for event in events.read() {
        if let SlSessionEvent::CallingCardOffered {
            offering_agent,
            transaction,
        } = &event.0
        {
            pending.waiting.push(CallingCardOffer {
                from: *offering_agent,
                transaction: *transaction,
            });
        }
    }
    if pending.waiting.is_empty() {
        return;
    }
    let Some(channel) = sinks.channel.as_deref().copied() else {
        return;
    };
    let busy = busy_facts
        .presence
        .as_deref()
        .is_some_and(crate::social::PresenceState::is_do_not_disturb);
    let mutes = mutes.as_deref().map(crate::social::MuteModel::list);
    let mut still_waiting = Vec::new();
    for offer in std::mem::take(&mut pending.waiting) {
        let record = avatars
            .as_deref()
            .and_then(|avatars| avatars.name_record(offer.from));
        let verdict = judge_calling_card(
            offer.from,
            record.and_then(crate::world_api::NameRecord::preferred_name),
            record.and_then(|record| record.legacy.as_deref()),
            busy,
            mutes,
        );
        match verdict {
            CallingCardVerdict::Decline => {
                info!(
                    "offers: calling card from {} declined ({})",
                    offer.from,
                    if busy { "do not disturb" } else { "muted" }
                );
                for reply in calling_card_decline(offer, busy_facts.reply_to(offer.from)) {
                    sl.write(SlCommand(reply));
                }
            }
            CallingCardVerdict::Wait => {
                if let Some(avatars) = avatars.as_deref_mut() {
                    avatars.request_name(offer.from);
                } else {
                    warn!(
                        "offers: calling card from {} waits for a name, but there is no name cache",
                        offer.from
                    );
                }
                still_waiting.push(offer);
            }
            CallingCardVerdict::Ask { name } => {
                let name = match avatars.as_deref() {
                    Some(avatars) => display.sender_name(avatars, offer.from, &name).into_owned(),
                    None => name,
                };
                let built = spawn_calling_card_card(&mut sinks.commands, &translator, offer, &name);
                adopt_offer_card(&mut sinks.commands, &channel, &mut sinks.manager, built);
            }
        }
    }
    pending.waiting = still_waiting;
}

/// Build and wire a **calling-card offer** card. Accept files the card in the
/// Calling Cards folder (the agent root when there is none), Decline and the
/// close × turn it down — with the busy reply, should Do Not Disturb have come
/// on since the card was raised.
fn spawn_calling_card_card(
    commands: &mut Commands,
    translator: &Translator,
    offer: CallingCardOffer,
    name: &str,
) -> BuiltOffer {
    let lead = translator.format(
        "offer-calling-card-from",
        &TransArgs::new().text("name", name),
    );
    let content = OfferContent {
        accent: CALLING_CARD_ACCENT,
        glyph: CALLING_CARD_GLYPH.to_owned(),
        heading: translator.get("offer-calling-card-heading"),
        lines: vec![lead.clone(), translator.get("offer-calling-card-detail")],
        accept_label: translator.get("offer-button-accept"),
        decline_label: translator.get("offer-button-decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    let built = BuiltOffer {
        card,
        content,
        template: CALLING_CARD_TEMPLATE,
        history: lead,
    };

    let root = card.root;

    // Accept: file the card, then fetch the folder it lands in.
    commands.entity(card.accept).observe(
        move |_activate: On<Activate>,
              inventory: Res<InventoryModel>,
              mut sl: MessageWriter<SlCommand>,
              mut resolves: MessageWriter<ResolveNotification>| {
            match calling_card_folder(&inventory) {
                Some(calling_card_folder) => {
                    sl.write(SlCommand(Command::AcceptCallingCard {
                        transaction_id: offer.transaction,
                        calling_card_folder,
                    }));
                    sl.write(SlCommand(Command::FetchInventoryFolders(vec![
                        calling_card_folder,
                    ])));
                }
                None => warn!(
                    "offers: no inventory folder to file {}'s calling card in, so it was not accepted",
                    offer.from
                ),
            }
            resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
        },
    );

    // Decline (and the conservative close ×).
    for (button, answer) in [
        (card.decline, Some(OfferAnswer::Decline)),
        (card.close, None),
    ] {
        commands.entity(button).observe(
            move |_activate: On<Activate>,
                  busy_facts: BusyReplyFacts,
                  mut sl: MessageWriter<SlCommand>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                for reply in calling_card_decline(offer, busy_facts.reply_to(offer.from)) {
                    sl.write(SlCommand(reply));
                }
                resolves.write(ResolveNotification::answered(root, answer));
            },
        );
    }
    built
}

/// The folder an accepted calling card is filed in: Calling Cards, else the
/// agent root, else `None` while the inventory has not loaded.
fn calling_card_folder(inventory: &InventoryModel) -> Option<InventoryFolderKey> {
    inventory
        .folder_by_type(FolderType::CallingCard)
        .or_else(|| inventory.folder_by_type(FolderType::RootInventory))
}

/// Build and wire a **group-membership invitation** card. Join accepts the
/// invitation (the simulator enrolls the agent and charges any fee), Decline
/// sends the invitation-declined reply.
fn spawn_group_invite_card(
    commands: &mut Commands,
    translator: &Translator,
    im: &InstantMessage,
) -> Option<BuiltOffer> {
    let invite = im.group_invitation()?;
    let lead = translator.format(
        "offer-group-from",
        &TransArgs::new().text("name", &invite.inviter_name),
    );
    let mut lines = vec![lead.clone()];
    if !invite.message.is_empty() {
        lines.push(invite.message.clone());
    }
    if invite.membership_fee > 0 {
        lines.push(translator.format(
            "offer-group-fee",
            &TransArgs::new().text("fee", &invite.membership_fee.to_string()),
        ));
    }
    let content = OfferContent {
        accent: GROUP_ACCENT,
        glyph: GROUP_GLYPH.to_owned(),
        heading: translator.get("offer-group-heading"),
        lines,
        accept_label: translator.get("offer-button-join"),
        decline_label: translator.get("offer-button-decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    let built = BuiltOffer {
        card,
        content,
        template: GROUP_INVITE_TEMPLATE,
        history: lead,
    };

    let root = card.root;
    let group_id = invite.group_id;
    let transaction_id = TransactionId::from(invite.transaction_id);
    let use_offline_cap = im.answered_over_capabilities();

    // Accept: join the group.
    commands.entity(card.accept).observe(
        move |_activate: On<Activate>,
              mut sl: MessageWriter<SlCommand>,
              mut resolves: MessageWriter<ResolveNotification>| {
            sl.write(SlCommand(Command::AcceptGroupInvitation {
                group_id,
                transaction_id,
                use_offline_cap,
            }));
            resolves.write(ResolveNotification::chose(root, OfferAnswer::Accept));
        },
    );

    // Decline (and the conservative close ×): send the invitation-declined reply.
    for (button, answer) in [
        (card.decline, Some(OfferAnswer::Decline)),
        (card.close, None),
    ] {
        commands.entity(button).observe(
            move |_activate: On<Activate>,
                  mut sl: MessageWriter<SlCommand>,
                  mut resolves: MessageWriter<ResolveNotification>| {
                sl.write(SlCommand(Command::DeclineGroupInvitation {
                    group_id,
                    transaction_id,
                    use_offline_cap,
                }));
                resolves.write(ResolveNotification::answered(root, answer));
            },
        );
    }
    Some(built)
}

/// Spawn one bottom-row action button (accept / decline / Block), bordered in the
/// given accent (the accept default wears the card accent, the rest the neutral
/// button border). Returns the clickable box for the caller to wire onto.
///
/// `button` is the answer it gives — whatever the accepting button reads
/// (Accept, Teleport, Join), it answers [`OfferAnswer::Accept`] — and the
/// button is addressed by that answer's name whatever its caption says in the
/// viewer's language.
fn spawn_action_button(
    commands: &mut Commands,
    parent: Entity,
    button: OfferAnswer,
    label: &str,
    border: Color,
    tab: i32,
) -> Entity {
    ui_spawn::spawn_button(
        commands,
        parent,
        ButtonSpec::bordered(
            UiLabel::literal(label),
            format!("offer-invite-action:{}", button.name()),
        )
        .kind(ButtonKind::Headless)
        .tab_index(tab)
        .padding(10.0, 5.0)
        .border(2.0)
        .colors(BUTTON_BACKGROUND, border)
        .label_color(TEXT_COLOR)
        .font_size(FONT_SIZE),
    )
    .button
}

/// Spawn the close (×) button in a top-trailing row, returning its box for the
/// caller to wire onto.
fn spawn_close_button(commands: &mut Commands, card: Entity) -> Entity {
    let close_row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::End,
                ..row(Val::ZERO)
            },
            Name::new("offer-invite-close-row"),
            ChildOf(card),
        ))
        .id();
    commands
        .spawn((
            Button,
            TabIndex(0),
            Node {
                padding: UiRect::axes(Val::Px(6.0), Val::Px(1.0)),
                ..default()
            },
            ClassList::new_with_classes([BUTTON_CLASS]),
            // The × says nothing in words, so the button is named.
            Semantic::new(Role::Button).name_key("notification-button-close"),
            Name::new("offer-invite-close"),
            ChildOf(close_row),
        ))
        .with_child((
            // The skin's `glyph::DISMISS` mark.
            glyph::glyph_host(
                glyph::DISMISS,
                UiFont::Sans.at(FONT_SIZE),
                role_class(TEXT_COLOR),
            ),
            TextColor(TEXT_COLOR),
        ))
        .id()
}

/// A width-bounded text line: the caller's text as the sole child of a
/// decoration-free box, so it wraps within the card (the
/// `viewer-text-node-padding-measure` constraint). An empty string spawns nothing.
fn spawn_bounded_text(
    commands: &mut Commands,
    parent: Entity,
    text: &str,
    font_size: f32,
    color: Color,
) {
    if text.is_empty() {
        return;
    }
    let box_entity = commands
        .spawn((
            Node {
                max_width: Val::Px(FULL_TEXT_MAX_WIDTH),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id();
    commands.spawn((
        Text::new(text.to_owned()),
        UiFont::Sans.at(font_size),
        TextColor(color),
        ClassList::new_with_classes([TEXT_CLASS]),
        Pickable::IGNORE,
        ChildOf(box_entity),
    ));
}

/// The gallery / `ui_test` specimen (inventory offer): a static agent give, so the
/// heading / lead / item / action layout is swept login-free (a live card needs
/// another agent to make the offer). Registered in `crate::ui_element::ELEMENTS`;
/// its buttons report an inert [`UiAction`].
pub fn spawn_inventory_offer_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = OfferContent {
        accent: GIFT_ACCENT,
        glyph: GIFT_GLYPH.to_owned(),
        heading: cx.text("Inventory Offer"),
        lines: vec![
            cx.text("Giver Resident has given you an item:"),
            cx.text("\u{201c}Welcome Gift\u{201d}"),
        ],
        accept_label: cx.text("Accept"),
        decline_label: cx.text("Decline"),
        block_label: Some(cx.text("Block")),
    };
    let card = build_offer_card(commands, &content);
    commands.entity(card.root).insert(ChildOf(parent));
    wire_specimen_actions(commands, &card, INVENTORY_OFFER_ELEMENT);
    card.root
}

/// The gallery / `ui_test` specimen (teleport offer).
pub fn spawn_teleport_offer_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = OfferContent {
        accent: LURE_ACCENT,
        glyph: LURE_GLYPH.to_owned(),
        heading: cx.text("Teleport Offer"),
        lines: vec![
            cx.text("Guide Resident has offered to teleport you to their location:"),
            cx.text("Come see the new build!"),
        ],
        accept_label: cx.text("Teleport"),
        decline_label: cx.text("Decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    commands.entity(card.root).insert(ChildOf(parent));
    wire_specimen_actions(commands, &card, TELEPORT_OFFER_ELEMENT);
    card.root
}

/// The gallery / `ui_test` specimen (friendship offer).
pub fn spawn_friendship_offer_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = OfferContent {
        accent: FRIEND_ACCENT,
        glyph: FRIEND_GLYPH.to_owned(),
        heading: cx.text("Friendship Offer"),
        lines: vec![
            cx.text("Neighbour Resident is offering to be your friend."),
            cx.text("We met at the sandbox — let's stay in touch!"),
        ],
        accept_label: cx.text("Accept"),
        decline_label: cx.text("Decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    commands.entity(card.root).insert(ChildOf(parent));
    wire_specimen_actions(commands, &card, FRIENDSHIP_OFFER_ELEMENT);
    card.root
}

/// The gallery / `ui_test` specimen (group invitation), with a membership fee.
pub fn spawn_group_invite_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = OfferContent {
        accent: GROUP_ACCENT,
        glyph: GROUP_GLYPH.to_owned(),
        heading: cx.text("Group Invitation"),
        lines: vec![
            cx.text("Officer Resident has invited you to join a group:"),
            cx.text("Explorers of the Grid"),
            cx.text("There is a fee of L$ 25 to join this group."),
        ],
        accept_label: cx.text("Join"),
        decline_label: cx.text("Decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    commands.entity(card.root).insert(ChildOf(parent));
    wire_specimen_actions(commands, &card, GROUP_INVITE_ELEMENT);
    card.root
}

/// The gallery / `ui_test` specimen (calling-card offer).
pub fn spawn_calling_card_offer_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let content = OfferContent {
        accent: CALLING_CARD_ACCENT,
        glyph: CALLING_CARD_GLYPH.to_owned(),
        heading: cx.text("Calling Card Offer"),
        lines: vec![
            cx.text("Neighbour Resident is offering their calling card."),
            cx.text(
                "This will add a bookmark in your inventory so you can quickly IM this resident.",
            ),
        ],
        accept_label: cx.text("Accept"),
        decline_label: cx.text("Decline"),
        block_label: None,
    };
    let card = build_offer_card(commands, &content);
    commands.entity(card.root).insert(ChildOf(parent));
    wire_specimen_actions(commands, &card, CALLING_CARD_ELEMENT);
    card.root
}

/// Wire a specimen card's buttons to inert [`UiAction`]s (the registry rule: a
/// specimen reaches no session), keyed by the given element id.
fn wire_specimen_actions(commands: &mut Commands, card: &OfferCard, element: &'static str) {
    for (button, action) in [
        (Some(card.accept), "accept"),
        (Some(card.decline), "decline"),
        (card.block, "block"),
        (Some(card.close), "close"),
    ] {
        let Some(button) = button else {
            continue;
        };
        commands.entity(button).observe(
            move |_activate: On<Activate>, mut actions: MessageWriter<UiAction>| {
                actions.write(UiAction { element, action });
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BuiltOffer, CallingCardOffer, CallingCardVerdict, ExcludedLureTaker, LureAccess,
        LureAwaitingPreference, MutedOffer, RlvGive, RlvGiveAccepted, RlvNotifyLine,
        calling_card_busy_reply, calling_card_decline, closed_lure_replies, closed_lure_tip,
        decline_command, discard_command, judge_calling_card, lure_rating_key, muted_offer,
        offer_class, spawn_calling_card_card, spawn_friendship_card, spawn_group_invite_card,
        spawn_inventory_offer_card, spawn_lure_card, spawn_teleport_request_card,
        take_awaited_lure, teleport_request_answer,
    };
    use crate::auto_reject::{OfferClass, RejectKind};
    use crate::i18n::{Translator, install_untranslated};
    use crate::intents::RequestBlock;
    use crate::inventory::InventoryModel;
    use crate::notification_host::ResolveNotification;
    use crate::world_api::{
        MaturityCeiling, MaturityPreferenceSettled, SETTING_PREFERRED_MATURITY,
        SetMaturityPreference,
    };
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::prelude::{App, Commands, Entity, In, MessageWriter, Messages, Name, Update};
    use bevy::ui_widgets::Activate;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{
        AgentKey, Command, FolderInfo, FolderState, FolderType, FriendKey, GroupKey, ImDialog,
        InstantMessage, InventoryFolderKey, LureId, Maturity, RegionCoordinates, SlCommand,
        SlEvent, TransactionId, Uuid,
    };
    use sl_settings::{SettingValue, SettingsStore};
    use sl_viewer_settings::ViewerSettings;

    /// A card builder, as the five `spawn_*_card` functions are.
    type Spawn = fn(&mut Commands, &Translator, &InstantMessage) -> Option<BuiltOffer>;

    /// Build `im`'s card with `spawn` in a bare app, click the button named
    /// `button` and return the answer its resolve carries — `Ok(None)` for a
    /// resolve that chose nothing.
    fn click(spawn: Spawn, im: InstantMessage, button: &str) -> Result<Option<String>, String> {
        let app = click_in(InventoryModel::default(), spawn, im, button)?;
        let messages = app.world().resource::<Messages<ResolveNotification>>();
        let mut resolves = messages.get_cursor();
        let resolve = resolves
            .read(messages)
            .last()
            .ok_or_else(|| format!("{button} resolved nothing"))?;
        Ok(resolve.button.as_deref().map(ToOwned::to_owned))
    }

    /// An ordinary teleport offer's card.
    fn lure_card(
        commands: &mut Commands,
        translator: &Translator,
        im: &InstantMessage,
    ) -> Option<BuiltOffer> {
        spawn_lure_card(commands, translator, im, None)
    }

    /// The card of a teleport offer whose Moderate destination the preference
    /// excludes.
    fn excluded_lure_card(
        commands: &mut Commands,
        translator: &Translator,
        im: &InstantMessage,
    ) -> Option<BuiltOffer> {
        spawn_lure_card(commands, translator, im, Some(Maturity::Mature))
    }

    /// An item offer's card, as no RLV offer.
    fn item_card(
        commands: &mut Commands,
        translator: &Translator,
        im: &InstantMessage,
    ) -> Option<BuiltOffer> {
        spawn_inventory_offer_card(commands, translator, im, RlvGive::default())
    }

    /// Build `im`'s card with `spawn` in a bare app over `inventory`, click the
    /// button named `button` and hand back the app.
    fn click_in(
        inventory: InventoryModel,
        spawn: Spawn,
        im: InstantMessage,
        button: &str,
    ) -> Result<App, String> {
        let mut app = App::new();
        app.add_message::<ResolveNotification>()
            .add_message::<SlCommand>()
            .add_message::<RequestBlock>()
            .add_message::<RlvGiveAccepted>()
            .add_message::<RlvNotifyLine>()
            .add_message::<SetMaturityPreference>()
            .init_resource::<LureAwaitingPreference>()
            .insert_resource(inventory);
        install_untranslated(&mut app);
        let built = app
            .world_mut()
            .run_system_once_with(
                move |In(im): In<InstantMessage>,
                      mut commands: Commands,
                      translator: Translator| {
                    spawn(&mut commands, &translator, &im).is_some()
                },
                im,
            )
            .map_err(|error| error.to_string())?;
        if !built {
            return Err("the message built no card".to_owned());
        }
        let mut named = app.world_mut().query::<(Entity, &Name)>();
        let entity = named
            .iter(app.world())
            .find(|(_entity, name)| name.as_str() == button)
            .map(|(entity, _name)| entity)
            .ok_or_else(|| format!("no button named {button}"))?;
        app.world_mut().trigger(Activate {
            entity,
            button: None,
        });
        Ok(app)
    }

    /// The text Second Life gives an object's offer of a folder.
    const GIVE_TEXT: &str = "'#RLV/~cuffs'  ( http://slurl.com/secondlife/Mauve/128/128/22 )";

    /// An object's give-to-`#RLV` offer of a folder.
    fn give_offer() -> InstantMessage {
        let mut im = offer(
            ImDialog::TaskInventoryOffered,
            Uuid::from_u128(0x6009),
            Uuid::from_u128(0x7b),
        );
        im.message = GIVE_TEXT.to_owned();
        // A folder (asset type 8), and nothing else, as an object's offer is.
        im.binary_bucket = vec![8];
        im
    }

    /// The card of [`give_offer`], filed into `#RLV`.
    fn give_card(
        commands: &mut Commands,
        translator: &Translator,
        im: &InstantMessage,
    ) -> Option<BuiltOffer> {
        let give = RlvGive {
            prefixed: true,
            file: true,
            folder_name: "#RLV/~cuffs".to_owned(),
            notice_name: Some("#RLV/~cuffs".to_owned()),
        };
        spawn_inventory_offer_card(commands, translator, im, give)
    }

    /// An inventory with `#RLV` (0x20) beside Objects (0x30).
    fn inventory_with_rlv() -> InventoryModel {
        let folder = |id: u128, parent: Option<u128>, name: &str, folder_type| FolderInfo {
            folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
            parent_id: parent.map(|parent| InventoryFolderKey::from(Uuid::from_u128(parent))),
            name: name.to_owned(),
            folder_type,
            version: 1,
            state: FolderState::Loaded { version: 1 },
        };
        let mut model = InventoryModel::default();
        model.merge_folders(
            &[
                folder(0x10, None, "My Inventory", FolderType::RootInventory),
                folder(0x20, Some(0x10), "#RLV", FolderType::None),
                folder(0x21, Some(0x20), "Outfit", FolderType::None),
                folder(0x30, Some(0x10), "Objects", FolderType::Object),
            ],
            false,
        );
        model
    }

    /// Accepting an object's give-to-`#RLV` folder accepts it into `#RLV` and
    /// hands it to the inventory to file; declining it reports the decline.
    #[test]
    fn a_give_to_rlv_offer_is_accepted_into_rlv_and_its_decline_reported() -> Result<(), String> {
        let app = click_in(
            inventory_with_rlv(),
            give_card,
            give_offer(),
            "offer-invite-action:Accept",
        )?;
        let commands = app.world().resource::<Messages<SlCommand>>();
        let accepts: Vec<_> = commands
            .get_cursor()
            .read(commands)
            .filter_map(|command| match &command.0 {
                Command::AcceptInventoryOffer { folder_id, .. } => Some(*folder_id),
                _ => None,
            })
            .collect();
        assert_eq!(
            accepts,
            vec![InventoryFolderKey::from(Uuid::from_u128(0x20))]
        );
        let gives = app.world().resource::<Messages<RlvGiveAccepted>>();
        let given: Vec<_> = gives.get_cursor().read(gives).cloned().collect();
        assert_eq!(
            given,
            vec![RlvGiveAccepted {
                offer_id: Uuid::from_u128(0x7b),
                folder: None,
                name: "#RLV/~cuffs".to_owned(),
                from_object: true,
            }]
        );

        let app = click_in(
            inventory_with_rlv(),
            give_card,
            give_offer(),
            "offer-invite-action:Decline",
        )?;
        let lines = app.world().resource::<Messages<RlvNotifyLine>>();
        let said: Vec<_> = lines
            .get_cursor()
            .read(lines)
            .map(|line| line.0.clone())
            .collect();
        assert_eq!(said, vec!["declined inv_offer #RLV/~cuffs".to_owned()]);
        Ok(())
    }

    /// An offer is a give-to-`#RLV` one only with RLV on, and filed only while
    /// `RestrainedLoveForbidGiveToRLV` is off; an agent's is never reported.
    #[test]
    fn what_rlv_makes_of_an_offer_follows_the_settings() -> Result<(), String> {
        use crate::world_api::rlv::{SETTING_FORBID_GIVE_TO_RLV, SETTING_MAIN, register_settings};
        use sl_settings::Scope;

        let im = give_offer();
        let offer = im.inventory_offer().ok_or("not an offer")?;
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        assert_eq!(
            RlvGive::of(&im, &offer, Some(&settings)),
            RlvGive::default()
        );

        settings.set(Scope::Global, SETTING_MAIN, SettingValue::Bool(true));
        let give = RlvGive::of(&im, &offer, Some(&settings));
        assert_eq!(
            give,
            RlvGive {
                prefixed: true,
                file: true,
                folder_name: "#RLV/~cuffs".to_owned(),
                notice_name: Some("#RLV/~cuffs".to_owned()),
            }
        );

        // OpenSim quotes the name and says nothing of where the object is.
        let mut opensim = im.clone();
        opensim.message = "'#RLV/~cuffs'".to_owned();
        let give = RlvGive::of(&opensim, &offer, Some(&settings));
        assert_eq!(
            (give.file, give.folder_name.as_str(), give.notice_name),
            (true, "#RLV/~cuffs", None)
        );

        settings.set(
            Scope::Global,
            SETTING_FORBID_GIVE_TO_RLV,
            SettingValue::Bool(true),
        );
        let give = RlvGive::of(&im, &offer, Some(&settings));
        assert!(give.prefixed && !give.file, "{give:?}");
        Ok(())
    }

    /// The buttons every offer card has, and the answer each records.
    const ANSWERS: [(&str, Option<&str>); 3] = [
        ("offer-invite-action:Accept", Some("Accept")),
        ("offer-invite-action:Decline", Some("Decline")),
        ("offer-invite-close", None),
    ];

    /// **The filed bug, for the offers.** Every kind's Accept and Decline
    /// record the button — the decline and the close share an observer, and
    /// only the decline chose — and the close records no choice.
    #[test]
    fn every_offer_records_the_button_clicked() -> Result<(), String> {
        let from = Uuid::from_u128(0x6009);
        let id = Uuid::from_u128(0x7b);
        let mut item_offer = offer(ImDialog::InventoryOffered, from, id);
        // A notecard (asset type 7), then the item's id.
        item_offer.binary_bucket = core::iter::once(7_u8)
            .chain(Uuid::from_u128(0x17e).into_bytes())
            .collect();
        let cards: [(&str, Spawn, InstantMessage); 6] = [
            ("item", item_card, item_offer.clone()),
            ("lure", lure_card, offer(ImDialog::LureUser, from, id)),
            ("excluded lure", excluded_lure_card, rated_lure("M", 0x7b)),
            (
                "teleport request",
                spawn_teleport_request_card,
                offer(ImDialog::TeleportRequest, from, id),
            ),
            (
                "friendship",
                spawn_friendship_card,
                offer(ImDialog::FriendshipOffered, from, id),
            ),
            (
                "group invite",
                spawn_group_invite_card,
                offer(ImDialog::GroupInvitation, from, id),
            ),
        ];
        for (kind, spawn, im) in cards {
            for (button, answer) in ANSWERS {
                assert_eq!(
                    click(spawn, im.clone(), button)?,
                    answer.map(ToOwned::to_owned),
                    "{kind}: {button}"
                );
            }
        }
        assert_eq!(
            click(item_card, item_offer, "offer-invite-action:Block")?,
            Some("Block".to_owned()),
            "item: Block"
        );
        Ok(())
    }

    /// An offer IM of the given dialog, from `from`, carrying `id` as its
    /// dialog-dependent id (a lure id / transaction id) — the shape the reject
    /// path reads.
    fn offer(dialog: ImDialog, from: Uuid, id: Uuid) -> InstantMessage {
        InstantMessage {
            from_agent_id: AgentKey::from(from),
            from_agent_name: "Someone Resident".to_owned(),
            to_agent_id: AgentKey::from(Uuid::from_u128(0xffff)),
            dialog,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(0.0, 0.0, 0.0),
            offline: false,
            timestamp: None,
            id,
            parent_estate_id: 0,
            message: "come over".to_owned(),
            binary_bucket: Vec::new(),
        }
    }

    /// A declined agent's gift is moved to the Trash by the id its offer
    /// names, item or folder; an object's offer names nothing to move.
    #[test]
    fn a_declined_agents_gift_is_discarded_into_the_trash() {
        use sl_client_bevy::{
            AssetType, InventoryFolderKey, InventoryItemOrFolderKey, InventoryKey, InventoryOffer,
        };
        let trash = InventoryFolderKey::from(Uuid::from_u128(0x7a));
        let item = InventoryKey::from(Uuid::from_u128(0x17e));
        let folder = InventoryFolderKey::from(Uuid::from_u128(0xf0));
        let offer = |item_id, from_task| InventoryOffer {
            asset_type: AssetType::Notecard,
            item_id,
            transaction_id: Uuid::from_u128(0x7b),
            from_agent_id: AgentKey::from(Uuid::from_u128(0x6009)),
            from_task,
        };
        assert!(matches!(
            discard_command(&offer(Some(InventoryItemOrFolderKey::Item(item)), false), trash),
            Some(Command::MoveInventoryItem { item_id, folder_id, ref new_name })
                if item_id == item && folder_id == trash && new_name.is_empty()
        ));
        assert!(matches!(
            discard_command(
                &offer(Some(InventoryItemOrFolderKey::Folder(folder)), false),
                trash
            ),
            Some(Command::MoveInventoryFolder { folder_id, parent_id })
                if folder_id == folder && parent_id == trash
        ));
        assert!(discard_command(&offer(None, true), trash).is_none());
    }

    /// A muted sender's inventory and friendship offers are declined, its
    /// teleport offers and a muted group's invitations ignored; a by-name
    /// mute reaches an inventory offer and an inviter's name; a sender who
    /// is muted but allowed text chat still offers friendship.
    #[test]
    fn offers_from_the_muted_are_answered_as_the_reference_answers_them() {
        use sl_client_bevy::{MuteEntry, MuteFlags, MuteList, MuteType};
        let troll = Uuid::from_u128(0x71);
        let group = Uuid::from_u128(0x72);
        let mut mutes = MuteList::new();
        mutes.note_mute(MuteEntry {
            id: troll,
            name: "Troll Resident".to_owned(),
            mute_type: MuteType::Agent,
            flags: MuteFlags::default(),
        });
        mutes.note_mute(MuteEntry {
            id: Uuid::nil(),
            name: "Named Spammer".to_owned(),
            mute_type: MuteType::ByName,
            flags: MuteFlags::default(),
        });
        let from = |dialog, sender| offer(dialog, sender, Uuid::from_u128(0x73));
        assert_eq!(
            muted_offer(&from(ImDialog::InventoryOffered, troll), &mutes),
            Some(MutedOffer::Decline)
        );
        assert_eq!(
            muted_offer(&from(ImDialog::FriendshipOffered, troll), &mutes),
            Some(MutedOffer::Decline)
        );
        assert_eq!(
            muted_offer(&from(ImDialog::LureUser, troll), &mutes),
            Some(MutedOffer::Ignore)
        );
        assert_eq!(
            muted_offer(&from(ImDialog::TeleportRequest, troll), &mutes),
            Some(MutedOffer::Ignore)
        );
        let stranger = Uuid::from_u128(0x74);
        assert_eq!(
            muted_offer(&from(ImDialog::InventoryOffered, stranger), &mutes),
            None
        );
        let mut named = from(ImDialog::TaskInventoryOffered, stranger);
        named.from_agent_name = "named spammer".to_owned();
        assert_eq!(muted_offer(&named, &mutes), Some(MutedOffer::Decline));
        let mut invitation = from(ImDialog::GroupInvitation, group);
        assert_eq!(muted_offer(&invitation, &mutes), None);
        invitation.from_agent_name = "Named Spammer".to_owned();
        assert_eq!(muted_offer(&invitation, &mutes), Some(MutedOffer::Ignore));
        mutes.note_mute(MuteEntry {
            id: group,
            name: "A Group".to_owned(),
            mute_type: MuteType::Group,
            flags: MuteFlags::default(),
        });
        assert_eq!(
            muted_offer(&from(ImDialog::GroupInvitation, group), &mutes),
            Some(MutedOffer::Ignore)
        );
        let chatty = Uuid::from_u128(0x75);
        mutes.note_mute(MuteEntry {
            id: chatty,
            name: "Chatty Resident".to_owned(),
            mute_type: MuteType::Agent,
            flags: MuteFlags(MuteFlags::ALLOW_TEXT_CHAT),
        });
        assert_eq!(
            muted_offer(&from(ImDialog::FriendshipOffered, chatty), &mutes),
            None
        );
        // A resident blocked by id invites to a group: the group is the
        // sender, the inviter a name (Second Life's `first.last` form), and
        // the reference's username test ignores the exception bits.
        let mut invited_by_chatty = from(ImDialog::GroupInvitation, Uuid::from_u128(0x76));
        invited_by_chatty.from_agent_name = "chatty".to_owned();
        assert_eq!(
            muted_offer(&invited_by_chatty, &mutes),
            Some(MutedOffer::Ignore)
        );
    }

    /// A Second Life offer names its destination's rating in the bucket, and
    /// the card says so; an OpenSim offer's bucket is empty and the card says
    /// nothing, as does a request, which has no destination.
    #[test]
    fn an_offer_that_rates_its_destination_shows_the_rating() {
        let from = Uuid::from_u128(0x11);
        let lure = |bucket: &[u8]| InstantMessage {
            binary_bucket: bucket.to_vec(),
            ..offer(ImDialog::LureUser, from, Uuid::from_u128(0x22))
        };
        assert_eq!(
            lure_rating_key(&lure(b"255232|256512|10|10|42|-1|0|-0|PG \0")),
            Some("offer-rating-general")
        );
        assert_eq!(
            lure_rating_key(&lure(b"255232|256512|10|10|42|-1|0|-0|M \0")),
            Some("offer-rating-moderate")
        );
        assert_eq!(
            lure_rating_key(&lure(b"255232|256512|10|10|42|-1|0|-0|A \0")),
            Some("offer-rating-adult")
        );
        assert_eq!(lure_rating_key(&lure(b"")), None);
        assert_eq!(
            lure_rating_key(&lure(b"255232|256512|10|10|42|-1|0|-0")),
            None
        );
        let request = InstantMessage {
            binary_bucket: b"255232|256512|10|10|42|-1|0|-0|A".to_vec(),
            ..offer(ImDialog::TeleportRequest, from, Uuid::nil())
        };
        assert_eq!(lure_rating_key(&request), None);
    }

    /// A Second Life teleport offer `id` to a region rated `access`.
    fn rated_lure(access: &str, id: u128) -> InstantMessage {
        InstantMessage {
            binary_bucket: format!("255232|256512|10|10|42|-1|0|-0|{access} \0").into_bytes(),
            ..offer(
                ImDialog::LureUser,
                Uuid::from_u128(0x11),
                Uuid::from_u128(id),
            )
        }
    }

    /// An offer is open, excluded by the preference, or closed to the account,
    /// by its destination's rating; one that states none is open.
    #[test]
    fn an_offer_is_judged_by_its_destinations_rating() {
        let judge = |access: &str, preferred, ceiling| {
            LureAccess::of(&rated_lure(access, 1), preferred, ceiling)
        };
        let adult = Some(Maturity::Adult);
        assert_eq!(judge("PG", Maturity::Pg, adult), LureAccess::Open);
        assert_eq!(judge("M", Maturity::Mature, adult), LureAccess::Open);
        assert_eq!(
            judge("M", Maturity::Pg, adult),
            LureAccess::Excluded(Maturity::Mature)
        );
        assert_eq!(
            judge("A", Maturity::Mature, adult),
            LureAccess::Excluded(Maturity::Adult)
        );
        assert_eq!(
            judge("A", Maturity::Mature, Some(Maturity::Mature)),
            LureAccess::Closed
        );
        assert_eq!(
            judge("M", Maturity::Pg, Some(Maturity::Pg)),
            LureAccess::Closed
        );
        // A grid that states no ceiling holds nothing back.
        assert_eq!(
            judge("A", Maturity::Pg, None),
            LureAccess::Excluded(Maturity::Adult)
        );
        let unrated = offer(ImDialog::LureUser, Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(
            LureAccess::of(&unrated, Maturity::Pg, Some(Maturity::Pg)),
            LureAccess::Open
        );
    }

    /// An app whose account may see everything and prefers `preferred`, which
    /// takes offers held for a preference.
    fn preferring_app(preferred: &str) -> App {
        let mut store = SettingsStore::new();
        store
            .register(
                SETTING_PREFERRED_MATURITY,
                SettingValue::String(preferred.to_owned()),
                "rating",
            )
            .ok();
        let mut app = App::new();
        app.add_message::<SlEvent>()
            .add_message::<SlCommand>()
            .add_message::<SetMaturityPreference>()
            .add_message::<MaturityPreferenceSettled>()
            .init_resource::<LureAwaitingPreference>()
            .insert_resource(MaturityCeiling(Some(Maturity::Adult)))
            .insert_resource(ViewerSettings::from_store_for_test(store))
            .add_systems(Update, take_awaited_lure);
        app
    }

    /// Take the offer `id` to a region rated `rating`, as the card's Change and
    /// Continue does.
    fn take(app: &mut App, rating: Maturity, id: u128) -> Result<(), String> {
        app.world_mut()
            .run_system_once(
                move |mut taker: ExcludedLureTaker, mut sl: MessageWriter<SlCommand>| {
                    taker.take(
                        rating,
                        AgentKey::from(Uuid::from_u128(0x11)),
                        LureId::from(Uuid::from_u128(id)),
                        &mut sl,
                    );
                },
            )
            .map_err(|error| error.to_string())
    }

    /// The grid's answer to a changed preference.
    fn settle(app: &mut App, asked: Maturity, stored: Maturity) {
        app.world_mut()
            .write_message(MaturityPreferenceSettled { asked, stored });
        app.update();
    }

    /// The offers accepted (`true`) and declined since the last call.
    fn answered(app: &mut App) -> Vec<(bool, u128)> {
        app.world_mut()
            .resource_mut::<Messages<SlCommand>>()
            .drain()
            .filter_map(|command| match command.0 {
                Command::AcceptTeleportLure { lure_id } => Some((true, lure_id.get().as_u128())),
                Command::DeclineTeleportLure { lure_id, .. } => {
                    Some((false, lure_id.get().as_u128()))
                }
                _ => None,
            })
            .collect()
    }

    /// The preferences asked for since the last call.
    fn asked(app: &mut App) -> Vec<Maturity> {
        app.world_mut()
            .resource_mut::<Messages<SetMaturityPreference>>()
            .drain()
            .map(|SetMaturityPreference(rating)| rating)
            .collect()
    }

    /// An excluded offer is accepted once the grid has the preference that
    /// admits it, not before; where the grid keeps the old one it is declined.
    #[test]
    fn an_excluded_offer_waits_for_the_grid_to_store_the_preference() -> Result<(), String> {
        for (stored, accepted) in [(Maturity::Mature, true), (Maturity::Pg, false)] {
            let mut app = preferring_app("PG");
            take(&mut app, Maturity::Mature, 7)?;
            app.update();
            assert_eq!(asked(&mut app), [Maturity::Mature]);
            assert_eq!(answered(&mut app), [], "nothing is sent ahead of the grid");
            // Somebody else's change is not the answer.
            settle(&mut app, Maturity::Adult, Maturity::Pg);
            assert_eq!(answered(&mut app), []);
            settle(&mut app, Maturity::Mature, stored);
            assert_eq!(answered(&mut app), [(accepted, 7)], "{stored:?}");
            settle(&mut app, Maturity::Mature, stored);
            assert_eq!(answered(&mut app), [], "an offer is answered once");
        }
        Ok(())
    }

    /// A preference raised while the card was open is not lowered: the offer is
    /// taken at once.
    #[test]
    fn a_preference_raised_meanwhile_is_kept() -> Result<(), String> {
        let mut app = preferring_app("A");
        take(&mut app, Maturity::Mature, 7)?;
        assert_eq!(asked(&mut app), []);
        assert_eq!(answered(&mut app), [(true, 7)]);
        Ok(())
    }

    /// Of two offers taken before the grid answers, the later one is meant.
    #[test]
    fn the_offer_taken_last_replaces_one_still_waiting() -> Result<(), String> {
        let mut app = preferring_app("PG");
        take(&mut app, Maturity::Mature, 7)?;
        take(&mut app, Maturity::Mature, 8)?;
        assert_eq!(answered(&mut app), [(false, 7)]);
        settle(&mut app, Maturity::Mature, Maturity::Mature);
        assert_eq!(answered(&mut app), [(true, 8)]);
        Ok(())
    }

    /// An offer the account may not take is answered with a line to its
    /// offerer and the decline, and told to the user as a tip.
    #[test]
    fn a_closed_offer_is_declined_with_a_word_to_its_offerer() -> Result<(), String> {
        let mut app = App::new();
        install_untranslated(&mut app);
        let (replies, tip) = app
            .world_mut()
            .run_system_once(|translator: Translator| {
                let im = rated_lure("A", 7);
                (
                    closed_lure_replies(&im, &translator),
                    closed_lure_tip(&im, &translator),
                )
            })
            .map_err(|error| error.to_string())?;
        let offerer = AgentKey::from(Uuid::from_u128(0x11));
        assert!(
            matches!(
                &replies,
                [
                    Command::InstantMessage { to_agent_id, message },
                    Command::DeclineTeleportLure { from_agent_id, lure_id },
                ] if *to_agent_id == offerer
                    && message == "offer-teleport-closed-reply"
                    && *from_agent_id == offerer
                    && lure_id.get() == Uuid::from_u128(7)
            ),
            "{replies:?}"
        );
        assert_eq!(tip.template, "TeleportOffered_MaturityBlocked");
        assert!(
            crate::notifications::template(tip.template).is_some(),
            "the tip is in the catalogue"
        );
        Ok(())
    }

    /// Agreeing to a teleport request offers the requester a teleport, and
    /// nobody else.
    #[test]
    fn agreeing_to_a_teleport_request_offers_the_requester_a_teleport() {
        let requester = AgentKey::from(Uuid::from_u128(0x33));
        assert!(
            matches!(
                teleport_request_answer(requester),
                Command::OfferTeleport { ref targets, ref message }
                    if targets.as_slice() == [requester] && message.is_empty()
            ),
            "expected an offer to the requester alone"
        );
    }

    /// Every offer dialog a reject mode covers maps to its class; an inventory
    /// offer maps to none, so the modes never touch it.
    #[test]
    fn only_the_covered_dialogs_have_a_class() {
        assert_eq!(offer_class(ImDialog::LureUser), Some(OfferClass::Teleport));
        assert_eq!(
            offer_class(ImDialog::TeleportRequest),
            Some(OfferClass::Teleport)
        );
        assert_eq!(
            offer_class(ImDialog::FriendshipOffered),
            Some(OfferClass::Friendship)
        );
        assert_eq!(
            offer_class(ImDialog::GroupInvitation),
            Some(OfferClass::GroupInvite)
        );
        assert_eq!(offer_class(ImDialog::InventoryOffered), None);
        assert_eq!(offer_class(ImDialog::Message), None);
    }

    /// A rejected lure is declined with its own lure id, so the offerer's
    /// pending teleport is actually cleared rather than left hanging.
    #[test]
    fn a_rejected_lure_is_declined_by_id() {
        let from = Uuid::from_u128(0x11);
        let lure = Uuid::from_u128(0x22);
        let command = decline_command(&offer(ImDialog::LureUser, from, lure), RejectKind::Teleport);
        assert!(
            matches!(
                command,
                Some(Command::DeclineTeleportLure {
                    from_agent_id,
                    lure_id,
                }) if from_agent_id == AgentKey::from(from) && lure_id.get() == lure
            ),
            "expected the lure decline for this offerer and lure id"
        );
    }

    /// A teleport *request* carries no lure, so the canned reply is the whole
    /// answer — there is nothing to decline.
    #[test]
    fn a_rejected_teleport_request_declines_nothing() {
        let im = offer(
            ImDialog::TeleportRequest,
            Uuid::from_u128(0x11),
            Uuid::from_u128(0x22),
        );
        assert!(
            decline_command(&im, RejectKind::Teleport).is_none(),
            "a teleport request carries no lure to decline"
        );
    }

    /// A rejected friendship request is declined under the offer's transaction
    /// id.
    #[test]
    fn a_rejected_friendship_is_declined_by_transaction() {
        let transaction = Uuid::from_u128(0x33);
        let im = offer(
            ImDialog::FriendshipOffered,
            Uuid::from_u128(0x11),
            transaction,
        );
        assert!(
            matches!(
                decline_command(&im, RejectKind::Friendship),
                Some(Command::DeclineFriendship {
                    transaction_id,
                    friend_id,
                    use_offline_cap: false,
                }) if transaction_id == TransactionId::from(transaction)
                    && friend_id == FriendKey::from(Uuid::from_u128(0x11))
            ),
            "expected the friendship decline under the offer's transaction id"
        );
        // The same offer, kept while the agent was away: answered over the
        // DeclineFriendship capability, as the reference does.
        let mut kept = im;
        kept.offline = true;
        assert!(
            matches!(
                decline_command(&kept, RejectKind::Friendship),
                Some(Command::DeclineFriendship {
                    use_offline_cap: true,
                    ..
                })
            ),
            "a kept friendship offer is declined over the capability"
        );
    }

    /// A calling-card offer, from `from`, under transaction `0xca`.
    fn card_offer(from: u128) -> CallingCardOffer {
        CallingCardOffer {
            from: AgentKey::from(Uuid::from_u128(from)),
            transaction: TransactionId::from(Uuid::from_u128(0xca)),
        }
    }

    /// Build a calling-card card for `offer` over `inventory`, click the
    /// button named `button`, and return the answer its resolve chose and the
    /// commands it sent.
    fn click_calling_card(
        offer: CallingCardOffer,
        inventory: InventoryModel,
        button: &str,
    ) -> Result<(Option<String>, Vec<Command>), String> {
        let mut app = App::new();
        app.add_message::<ResolveNotification>()
            .add_message::<SlCommand>()
            .insert_resource(inventory);
        install_untranslated(&mut app);
        app.world_mut()
            .run_system_once(move |mut commands: Commands, translator: Translator| {
                let _built =
                    spawn_calling_card_card(&mut commands, &translator, offer, "Card Resident");
            })
            .map_err(|error| error.to_string())?;
        let mut named = app.world_mut().query::<(Entity, &Name)>();
        let entity = named
            .iter(app.world())
            .find(|(_entity, name)| name.as_str() == button)
            .map(|(entity, _name)| entity)
            .ok_or_else(|| format!("no button named {button}"))?;
        app.world_mut().trigger(Activate {
            entity,
            button: None,
        });
        let resolves = app.world().resource::<Messages<ResolveNotification>>();
        let answer = resolves
            .get_cursor()
            .read(resolves)
            .last()
            .ok_or_else(|| format!("{button} resolved nothing"))?
            .button
            .as_deref()
            .map(ToOwned::to_owned);
        let sent = app.world().resource::<Messages<SlCommand>>();
        let commands = sent
            .get_cursor()
            .read(sent)
            .map(|command| command.0.clone())
            .collect();
        Ok((answer, commands))
    }

    /// An inventory with the given system folders, each id its own number.
    fn inventory_with(folders: &[(u128, FolderType)]) -> InventoryModel {
        let mut inventory = InventoryModel::default();
        let infos: Vec<FolderInfo> = folders
            .iter()
            .map(|&(id, folder_type)| FolderInfo {
                folder_id: InventoryFolderKey::from(Uuid::from_u128(id)),
                parent_id: (folder_type != FolderType::RootInventory)
                    .then(|| InventoryFolderKey::from(Uuid::from_u128(1))),
                name: format!("{folder_type:?}"),
                folder_type,
                version: 1,
                state: FolderState::Unknown,
            })
            .collect();
        inventory.merge_folders(&infos, false);
        inventory
    }

    /// **The filed bug.** An offered calling card is asked about: Accept files
    /// it in Calling Cards and fetches that folder, Decline and the close ×
    /// decline it, and each records its answer as the other offers do.
    #[test]
    fn an_offered_calling_card_is_accepted_or_declined_from_its_card() -> Result<(), String> {
        let offer = card_offer(0x6009);
        let cards = InventoryFolderKey::from(Uuid::from_u128(2));
        let inventory =
            || inventory_with(&[(1, FolderType::RootInventory), (2, FolderType::CallingCard)]);
        let (answer, sent) = click_calling_card(offer, inventory(), "offer-invite-action:Accept")?;
        assert_eq!(answer.as_deref(), Some("Accept"));
        assert!(
            matches!(
                sent.as_slice(),
                [
                    Command::AcceptCallingCard { transaction_id, calling_card_folder },
                    Command::FetchInventoryFolders(fetched),
                ] if *transaction_id == offer.transaction
                    && *calling_card_folder == cards
                    && fetched.as_slice() == [cards]
            ),
            "accept files the card in Calling Cards: {sent:?}"
        );
        for (button, expected) in [
            ("offer-invite-action:Decline", Some("Decline")),
            ("offer-invite-close", None),
        ] {
            let (answer, sent) = click_calling_card(offer, inventory(), button)?;
            assert_eq!(answer.as_deref(), expected, "{button}");
            assert!(
                matches!(
                    sent.as_slice(),
                    [Command::DeclineCallingCard(transaction)] if *transaction == offer.transaction
                ),
                "{button} declines the offer and says nothing else: {sent:?}"
            );
        }
        // No Calling Cards folder: the agent root takes it; no inventory at
        // all: nothing is sent, rather than a nil folder.
        let (_answer, sent) = click_calling_card(
            offer,
            inventory_with(&[(1, FolderType::RootInventory)]),
            "offer-invite-action:Accept",
        )?;
        assert!(
            matches!(
                sent.first(),
                Some(Command::AcceptCallingCard { calling_card_folder, .. })
                    if *calling_card_folder == InventoryFolderKey::from(Uuid::from_u128(1))
            ),
            "the root stands in for a missing Calling Cards folder: {sent:?}"
        );
        let (_answer, sent) = click_calling_card(
            offer,
            InventoryModel::default(),
            "offer-invite-action:Accept",
        )?;
        assert!(sent.is_empty(), "nothing to file into: {sent:?}");
        Ok(())
    }

    /// An offer is declined at once under Do Not Disturb or from a sender
    /// whose text chat is muted — by id even before their name is known, or by
    /// their grid name — waits while the sender has no name, and is otherwise
    /// asked about under the name surfaces draw.
    #[test]
    fn a_calling_card_offer_is_judged_as_the_reference_judges_it() {
        use sl_client_bevy::{MuteEntry, MuteFlags, MuteList, MuteType};
        let troll = AgentKey::from(Uuid::from_u128(0x71));
        let stranger = AgentKey::from(Uuid::from_u128(0x72));
        let chatty = AgentKey::from(Uuid::from_u128(0x73));
        let mut mutes = MuteList::new();
        mutes.note_mute(MuteEntry {
            id: troll.uuid(),
            name: "Troll Resident".to_owned(),
            mute_type: MuteType::Agent,
            flags: MuteFlags::default(),
        });
        mutes.note_mute(MuteEntry {
            id: Uuid::nil(),
            name: "Named Spammer".to_owned(),
            mute_type: MuteType::ByName,
            flags: MuteFlags::default(),
        });
        mutes.note_mute(MuteEntry {
            id: chatty.uuid(),
            name: "Chatty Resident".to_owned(),
            mute_type: MuteType::Agent,
            flags: MuteFlags(MuteFlags::ALLOW_TEXT_CHAT),
        });
        let mutes = Some(&mutes);
        let ask = |name: &str| CallingCardVerdict::Ask {
            name: name.to_owned(),
        };
        assert_eq!(
            judge_calling_card(troll, None, None, false, mutes),
            CallingCardVerdict::Decline
        );
        assert_eq!(
            judge_calling_card(
                stranger,
                Some("Spam Display"),
                Some("named spammer"),
                false,
                mutes
            ),
            CallingCardVerdict::Decline
        );
        assert_eq!(
            judge_calling_card(stranger, None, None, true, mutes),
            CallingCardVerdict::Decline
        );
        assert_eq!(
            judge_calling_card(stranger, None, None, false, mutes),
            CallingCardVerdict::Wait
        );
        assert_eq!(
            judge_calling_card(
                stranger,
                Some("Friendly Display"),
                Some("Stranger Resident"),
                false,
                mutes
            ),
            ask("Friendly Display")
        );
        assert_eq!(
            judge_calling_card(
                chatty,
                Some("Chatty Resident"),
                Some("Chatty Resident"),
                false,
                mutes
            ),
            ask("Chatty Resident")
        );
        assert_eq!(
            judge_calling_card(stranger, Some("Anyone"), None, false, None),
            ask("Anyone")
        );
    }

    /// A decline under Do Not Disturb carries the busy reply to the sender,
    /// and only then.
    #[test]
    fn a_calling_card_declined_while_busy_sends_the_busy_reply()
    -> Result<(), crate::contact_sets::ContactSetRefusal> {
        let offer = card_offer(0x6009);
        assert!(matches!(
            calling_card_decline(offer, None).as_slice(),
            [Command::DeclineCallingCard(transaction)] if *transaction == offer.transaction
        ));
        let replies = calling_card_decline(offer, Some("Busy right now".to_owned()));
        assert!(
            matches!(
                replies.as_slice(),
                [
                    Command::DeclineCallingCard(transaction),
                    Command::AutoResponse { to_agent_id, message },
                ] if *transaction == offer.transaction
                    && *to_agent_id == offer.from
                    && message == "Busy right now"
            ),
            "{replies:?}"
        );
        let mut presence = crate::social::PresenceState::default();
        assert_eq!(
            calling_card_busy_reply(Some(&presence), None, None, offer.from),
            None
        );
        presence.set_do_not_disturb(true);
        let mut sets = crate::contact_sets::ContactSets::default();
        // No settings store and no contact set reply: nothing to send.
        assert_eq!(
            calling_card_busy_reply(Some(&presence), None, Some(&sets), offer.from),
            None
        );
        sets.create_set("Partner")?;
        sets.add_member("Partner", offer.from, "Alpha Resident")?;
        sets.set_autoresponse(
            "Partner",
            crate::contact_sets::SetAutoresponseMode::Busy,
            true,
            "back in five minutes",
        )?;
        assert_eq!(
            calling_card_busy_reply(Some(&presence), None, Some(&sets), offer.from).as_deref(),
            Some("back in five minutes")
        );
        presence.set_do_not_disturb(false);
        assert_eq!(
            calling_card_busy_reply(Some(&presence), None, Some(&sets), offer.from),
            None,
            "no busy reply once Do Not Disturb is off"
        );
        Ok(())
    }

    /// A rejected group invitation is declined for the inviting group, and an
    /// invitation that arrived while offline is answered over the offline cap
    /// (its nil transaction id cannot be echoed back over UDP).
    #[test]
    fn a_rejected_group_invite_is_declined_for_its_group() {
        let group = Uuid::from_u128(0x44);
        let im = offer(ImDialog::GroupInvitation, group, Uuid::from_u128(0x55));
        assert!(
            matches!(
                decline_command(&im, RejectKind::GroupInvite),
                Some(Command::DeclineGroupInvitation {
                    group_id,
                    transaction_id,
                    use_offline_cap,
                }) if group_id == GroupKey::from(group)
                    && transaction_id == TransactionId::from(Uuid::from_u128(0x55))
                    && !use_offline_cap
            ),
            "expected the invitation declined for its group, over UDP"
        );
        // The same invitation, stored and forwarded: nil id + offline.
        let mut offline = offer(ImDialog::GroupInvitation, group, Uuid::nil());
        offline.offline = true;
        assert!(offline.answered_over_capabilities());
        assert!(
            matches!(
                decline_command(&offline, RejectKind::AlreadyJoinedGroup),
                Some(Command::DeclineGroupInvitation {
                    group_id,
                    use_offline_cap,
                    ..
                }) if group_id == GroupKey::from(group) && use_offline_cap
            ),
            "an offline invitation is answered over the cap"
        );
    }
}
