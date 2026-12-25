//! Asking for the money windows: pay someone or something, buy L$, buy land.
//!
//! The pies (avatar, attachment, object, land), a left click on a prim whose
//! click action is pay, the avatar profile, the people lists and the buy flow
//! all ask for one of these; `sl-viewer-money` answers them.

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, GroupKey, ObjectKey};

/// Who or what a payment goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayTarget {
    /// A resident, paid directly (the reference's `payDirectly`).
    Resident(AgentKey),
    /// A group, paid directly.
    Group(GroupKey),
    /// A prim in the world, paid through its scripts (the reference's
    /// `payViaObject`): the prim picked, which may be a child of its linkset.
    /// Both requests are routed to the region the prim is streamed from by its
    /// grid-wide id.
    Object {
        /// The prim's grid-wide id: what the pay buttons are asked of and the
        /// payment goes to.
        full: ObjectKey,
        /// The linkset root's grid-wide id: whose name and owner the window
        /// shows, as the reference's selection's root node does.
        root: ObjectKey,
    },
}

/// Open the pay window for `target` — the reference's `handle_give_money_dialog`
/// and `LLAvatarActions::pay`, which warn first while Do Not Disturb is on.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenPay {
    /// Who or what is paid.
    pub target: PayTarget,
}

impl OpenPay {
    /// Pay the resident `agent`.
    #[must_use]
    pub const fn resident(agent: AgentKey) -> Self {
        Self {
            target: PayTarget::Resident(agent),
        }
    }
}

/// What a purchase of L$ is for, when it is for something: the reference's
/// `LLBuyCurrencyHTML::openCurrencyFloater(message, sum)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencyShortfall {
    /// What the L$ are needed for, worded for the window ("this object costs
    /// L$10", "giving L$10").
    pub message: String,
    /// The price that has to be met.
    pub price: i64,
}

/// Open the Buy L$ window, for a price that has to be met or for none.
#[derive(Message, Debug, Clone, PartialEq, Eq, Default)]
pub struct OpenBuyCurrency {
    /// What the L$ are for, or `None` for a plain purchase (the status bar's
    /// Buy L$).
    pub shortfall: Option<CurrencyShortfall>,
}

impl OpenBuyCurrency {
    /// Buy L$ to meet `price`, needed for what `message` says.
    #[must_use]
    pub fn for_price(message: impl Into<String>, price: i64) -> Self {
        Self {
            shortfall: Some(CurrencyShortfall {
                message: message.into(),
                price,
            }),
        }
    }
}

/// Open the Buy Land window for the parcel the land tool or the agent stands
/// on — the reference's `LLViewerParcelMgr::startBuyLand`.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct OpenBuyLand {
    /// Which parcel.
    pub parcel: BuyLandParcel,
    /// Buy it for the active group (About Land's Buy For Group) rather than
    /// for the agent.
    pub for_group: bool,
}

/// The parcel a Buy Land request is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BuyLandParcel {
    /// The parcel the agent stands on (World ▸ Buy This Land with no land
    /// selected, the reference's `selectParcelAt(gAgent.getPositionGlobal())`).
    AgentParcel,
    /// The parcel holding a region-local point of the agent's region (the
    /// land pie's Buy Land, on the clicked ground).
    AtPoint {
        /// Region-local east, in metres.
        x: f32,
        /// Region-local north, in metres.
        y: f32,
    },
}
