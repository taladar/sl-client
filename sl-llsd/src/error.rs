//! The error type returned by the [`Llsd`](crate::Llsd) typed field accessors
//! and the binary-LLSD decoder.

use std::borrow::Cow;

/// An error reading an [`Llsd`](crate::Llsd) value — a typed map field of the
/// wrong kind or absent, or a malformed binary-LLSD byte stream.
///
/// The field variants mirror the way a CAPS/LLSD body can be malformed: a member
/// that should always be present is absent ([`MissingField`](Self::MissingField)),
/// or a present member carries a value of the wrong LLSD kind
/// ([`MalformedField`](Self::MalformedField)). Both are rejected rather than
/// silently coerced to a default, so a malformed body fails loudly. `sl-wire`
/// provides an `impl From<LlsdError> for WireError` that maps these straight onto
/// its own equivalents, so a `?` at a wire-side call site converts transparently.
///
/// The binary variants ([`TruncatedBinary`](Self::TruncatedBinary),
/// [`UnknownBinaryMarker`](Self::UnknownBinaryMarker),
/// [`MissingBinaryTerminator`](Self::MissingBinaryTerminator),
/// [`InvalidBinaryDate`](Self::InvalidBinaryDate)) are raised by
/// [`parse_llsd_binary`](crate::parse_llsd_binary) so a malformed cache file
/// fails cleanly instead of panicking on an out-of-bounds read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LlsdError {
    /// A field that should carry a value of a particular LLSD kind held a value
    /// of a different kind. The message is rejected rather than silently coerced
    /// to a default.
    #[error("field {field} carried malformed value {value:?}")]
    MalformedField {
        /// A short label identifying the offending field.
        field: Cow<'static, str>,
        /// The offending value's LLSD kind, rendered for diagnostics.
        value: String,
    },
    /// A field that a conforming peer is required to send was absent from a
    /// decoded map. The message is rejected rather than silently substituting a
    /// default, since its absence means the body is malformed or from an
    /// incompatible peer.
    #[error("required field {field} was absent")]
    MissingField {
        /// A short label identifying the absent field.
        field: Cow<'static, str>,
    },
    /// A binary-LLSD stream ended before a complete value could be decoded — a
    /// truncated length/count prefix, a short scalar, or a string/binary body
    /// shorter than its declared length. Raised by
    /// [`parse_llsd_binary`](crate::parse_llsd_binary) rather than panicking on
    /// an out-of-bounds read.
    #[error("binary LLSD input ended unexpectedly")]
    TruncatedBinary,
    /// A binary-LLSD stream carried a type-marker byte that does not name any
    /// LLSD kind (nor a tolerated notation-string delimiter). Raised by
    /// [`parse_llsd_binary`](crate::parse_llsd_binary).
    #[error("unrecognized binary LLSD marker byte {marker:#04x}")]
    UnknownBinaryMarker {
        /// The offending marker byte.
        marker: u8,
    },
    /// A binary-LLSD array or map declared `count` entries (all of which were
    /// decoded) but was not closed by its mandatory `]` / `}` terminator byte.
    /// Firestorm's parser treats the terminator as mandatory, so
    /// [`parse_llsd_binary`](crate::parse_llsd_binary) does too.
    #[error("binary LLSD container missing its {expected:?} terminator")]
    MissingBinaryTerminator {
        /// The terminator byte that was required but absent (`]` or `}`).
        expected: char,
    },
    /// A binary-LLSD date carried an `f64` epoch-seconds value that does not map
    /// to a representable calendar timestamp. Raised by
    /// [`parse_llsd_binary`](crate::parse_llsd_binary).
    #[error("binary LLSD date is not a representable timestamp")]
    InvalidBinaryDate,
    /// A notation-LLSD stream ended unexpectedly or carried a byte that does not
    /// start (nor continue) a valid notation value. Raised by
    /// [`parse_llsd_notation`](crate::parse_llsd_notation) so a malformed textual
    /// payload fails cleanly instead of yielding a bogus tree.
    #[error("notation LLSD input was malformed")]
    MalformedNotation,
    /// An LLSD payload that announced itself as XML — by a `<? LLSD/XML ?>`
    /// header or by opening `<llsd` / `<?xml` — was not valid UTF-8, was not
    /// well-formed XML, or held no LLSD document. Raised by
    /// [`parse_llsd_serialized`](crate::parse_llsd_serialized), which is the
    /// only reader here that decides an encoding for itself and so is the only
    /// one that can be handed XML it did not ask for.
    #[error("XML LLSD input was malformed")]
    MalformedXml,
    /// An LLSD stream nested arrays / maps deeper than
    /// [`MAX_NESTING_DEPTH`](crate::MAX_NESTING_DEPTH). The parsers are
    /// recursive descent, so nesting depth is stack depth: the limit is
    /// enforced *before* recursing, because a stack overflow aborts the process
    /// rather than raising an error this type could carry.
    #[error("LLSD nested deeper than the {limit}-level limit")]
    NestingTooDeep {
        /// The limit that was exceeded.
        limit: usize,
    },
}
