//! Error type for the sans-I/O session.

use std::borrow::Cow;

use thiserror::Error;

/// An error returned by a [`Session`](crate::Session) input method.
#[derive(Debug, Error, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum Error {
    /// A wire-level (de)serialization error.
    #[error("wire error: {0}")]
    Wire(#[from] sl_wire::WireError),
    /// An operation requiring an established circuit was attempted before login
    /// completed.
    #[error("the session has no active circuit yet")]
    NoCircuit,
    /// A teleport was requested while the session was not in the active state
    /// (for example before the region handshake, or during another teleport).
    #[error("the session is not active")]
    NotActive,
    /// A scoped object/parcel id named a circuit that is no longer established
    /// (its circuit was torn down by a teleport, region crossing, relogin, or
    /// `DisableSimulator`). The id is stale and cannot be acted upon.
    #[error("the scoped id refers to a circuit that is no longer established")]
    UnknownCircuit,
    /// An object operation that has to act within one region — taking objects
    /// into inventory (a derez) or linking them — was given objects in more than
    /// one region. Other batch operations are split per region instead.
    #[error("the objects are in more than one region; move them onto one region first")]
    MixedCircuits,
    /// A login response was fed to a session that has already reached its
    /// terminal closed/disconnected state. A relogin must use a fresh
    /// [`Session`](crate::Session); a closed one is never revived, so it would
    /// otherwise half-reuse stale per-session state.
    #[error("the session is closed and cannot accept a fresh login")]
    SessionClosed,
    /// A login response was fed to a session that is already logged in (its
    /// circuit is up or in teleport/logout). Login is valid only once, from the
    /// freshly-constructed state; feeding a second response would tear down the
    /// live circuit and half-rebuild the session. A new login must use a fresh
    /// [`Session`](crate::Session).
    #[error("the session is already logged in and cannot accept a fresh login")]
    AlreadyLoggedIn,
    /// An inventory mutation was rejected locally — before anything was sent to
    /// the simulator — because it would corrupt the held model: a nil or
    /// already-present id on a folder create, a move targeting a parent not in
    /// the model, or a move that would make a folder its own ancestor (a cycle).
    /// The held model is left unchanged.
    #[error("invalid inventory operation: {0}")]
    InvalidInventoryOperation(Cow<'static, str>),
    /// A [`SimSession`](crate::SimSession) transfer answer named a transfer id
    /// that is not awaiting one — never requested, already answered, or
    /// cancelled by the client. Nothing was sent.
    #[error("no transfer with that id is awaiting an answer")]
    UnknownTransfer,
    /// A [`SimSession`](crate::SimSession) `Xfer` operation named an xfer id
    /// with no send or receive in flight — never started, already finished,
    /// or aborted by the client. Nothing was sent.
    #[error("no xfer with that id is in flight")]
    UnknownXfer,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::Error;

    /// The static reason a local inventory refusal carries comes back as the
    /// same text.
    #[test]
    fn an_inventory_refusal_survives_json() -> Result<(), String> {
        let error = Error::InvalidInventoryOperation("folder would become its own ancestor".into());
        let json = serde_json::to_string(&error).map_err(|error| error.to_string())?;
        let decoded: Error = serde_json::from_str(&json).map_err(|error| error.to_string())?;
        match decoded {
            Error::InvalidInventoryOperation(reason) => {
                assert_eq!(reason, "folder would become its own ancestor");
                Ok(())
            }
            other => Err(format!("decoded as {other:?}")),
        }
    }
}
