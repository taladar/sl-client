//! The agent's last-known L$ balance: what the status bar shows, and what the
//! buy floaters ask before a priced purchase, as the reference asks
//! `gStatusBar->getBalance()` in `handle_buy`.
//!
//! The viewer's status bar folds each `MoneyBalance` reply into it (and chimes
//! the money sounds as it does); here is only the read-model, so a crate below
//! the composition root can read it.

use bevy::prelude::*;

use sl_client_bevy::{LandArea, LindenBalance};

/// The agent's last-known L$ balance, folded from the money read-model
/// (`SlSessionEvent::MoneyBalance`). `None` until the first reply arrives; the
/// balance is requested on region entry and pushed by the simulator after a
/// transaction. On OpenSim the grid reports a hardcoded `0`; aditi / Second Life
/// is where it reads real.
#[derive(Resource, Debug, Clone, Default)]
pub struct AgentBalance {
    /// The current balance, or `None` before the first reply.
    balance: Option<LindenBalance>,
    /// The land the agent's tier is committed to, in square metres, from the
    /// same reply (`SquareMetersCommitted`, the reference's
    /// `gStatusBar->getSquareMetersCommitted()`).
    square_meters_committed: Option<LandArea>,
}

impl AgentBalance {
    /// The balance as the grid last stated it, or `None` before the first
    /// reply.
    #[must_use]
    pub const fn get(&self) -> Option<&LindenBalance> {
        self.balance.as_ref()
    }

    /// Take the balance a reply stated.
    pub const fn set(&mut self, balance: LindenBalance) {
        self.balance = Some(balance);
    }

    /// The balance in L$, once the grid said it (and when it fits an `i64`).
    #[must_use]
    pub fn linden_dollars(&self) -> Option<i64> {
        self.balance.as_ref().and_then(LindenBalance::to_i64)
    }

    /// The land the agent's tier is committed to, once the grid said it.
    #[must_use]
    pub const fn square_meters_committed(&self) -> Option<LandArea> {
        self.square_meters_committed
    }

    /// Take the committed land a reply stated.
    pub const fn set_square_meters_committed(&mut self, area: LandArea) {
        self.square_meters_committed = Some(area);
    }
}
