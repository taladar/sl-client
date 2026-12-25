//! The viewer's money windows.
//!
//! [`pay`] is paying: the Pay Resident window for a resident or a group, the
//! object's Pay window for a prim with a money script, and the flow in front
//! of both (RLV, Do Not Disturb, the large-payment confirmation, Buy L$ for a
//! payment the balance does not cover).
//!
//! [`money_tracker`] is Firestorm's Money Tracker: the session's payments in
//! and out, with their totals.
//!
//! [`buy_currency`] is Buy L$: the grid's own purchase page where it offers
//! one, the reference's legacy window priced by the economy helper otherwise.
//!
//! [`buy_land`] is Buy Land: a parcel's purchase, with the estate covenant,
//! the helper's preflight and the `ParcelBuy`.
//!
//! The windows are opened through the intents in `sl-viewer-intents`
//! (`OpenPay`, `OpenBuyCurrency`, `OpenBuyLand`), so the pie menus, the
//! profile and the buy flow ask for them without depending on this crate.

#![expect(
    clippy::module_name_repetitions,
    reason = "each module owns one window and is named for it, so its items read \
              as `pay::PayPlugin` and `pay::pay_object_floater_spec`, the way \
              the viewer's other window crates name theirs"
)]

pub mod buy_currency;
pub mod buy_land;
pub mod money_tracker;
pub mod pay;
