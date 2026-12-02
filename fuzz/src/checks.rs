//! The invariants every decoder fuzz target checks.
//!
//! One file, two harnesses: the libFuzzer targets in `fuzz/fuzz_targets/`
//! (nightly, coverage-guided, run by hand with `cargo fuzz run <target>`) and
//! the stable replay in `sl-wire/tests/decoder_robustness.rs` (part of the
//! ordinary test suite), which `#[path]`-includes this file so both judge an
//! input by exactly the same rules.
//!
//! Every decoder here consumes unauthenticated network bytes, so the base
//! invariant is the same for all of them: arbitrary bytes terminate and never
//! panic. A panic *is* the failure — libFuzzer reports it as a crash and the
//! stable replay as a failed test. Allocation is bounded by the harness, not
//! here: libFuzzer's `-malloc_limit_mb` / `-rss_limit_mb`, and the replay's
//! counting allocator.
//!
//! On top of that, every decoder with an encoder is held to **re-encoding
//! idempotence**: whatever it accepts, it must write in a form it accepts
//! again, and writing that a second time must give the same bytes. That is
//! byte equality on the encoded form, not value equality on the decoded one,
//! so a NaN real or a non-canonical spelling (a `bool` byte of 2, a quoted
//! LLSD key) does not count as a difference — only a value the codec cannot
//! carry across its own round trip does.
//!
//! One target crosses codecs: [`Target::LlsdCross`] reads binary LLSD, the
//! only form that carries any `f64` and any string, and requires the two
//! textual writers to write it in a form their own readers accept and that
//! reads back as the same value — except for the two substitutions a textual
//! form makes for what it cannot carry, which `carried` spells out.

use std::collections::HashMap;

use sl_llsd::{
    Llsd, parse_llsd_binary, parse_llsd_notation, parse_llsd_serialized, parse_llsd_xml,
};
use sl_notecard::Notecard;
use sl_wire::{
    AnyMessage, MessageId, PacketFlags, Reader, Writer, ends_in_zero_run, parse_datagram,
    zero_decode,
};

/// One decoder entry point under test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// [`parse_llsd_binary`], the binary-LLSD body of a CAPS response.
    LlsdBinary,
    /// [`parse_llsd_notation`], the notation-LLSD form settings assets use.
    LlsdNotation,
    /// [`parse_llsd_xml`], the LLSD-XML body of most CAPS traffic.
    LlsdXml,
    /// [`parse_llsd_serialized`], which picks one of the three by its header.
    LlsdSerialized,
    /// [`parse_llsd_binary`], written back as notation and as XML: a value
    /// one form reads must be one the others can write.
    LlsdCross,
    /// [`Notecard::decode`], a notecard asset.
    Notecard,
    /// A raw LLUDP datagram, decoded the way a session decodes one.
    Datagram,
}

impl Target {
    /// Every target, in the order the harnesses run them.
    pub const ALL: [Self; 7] = [
        Self::LlsdBinary,
        Self::LlsdNotation,
        Self::LlsdXml,
        Self::LlsdSerialized,
        Self::LlsdCross,
        Self::Notecard,
        Self::Datagram,
    ];

    /// The target's name: its `cargo fuzz run` name and the directory its
    /// seeds and regressions live in.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::LlsdBinary => "llsd_binary",
            Self::LlsdNotation => "llsd_notation",
            Self::LlsdXml => "llsd_xml",
            Self::LlsdSerialized => "llsd_serialized",
            Self::LlsdCross => "llsd_cross",
            Self::Notecard => "notecard",
            Self::Datagram => "datagram",
        }
    }

    /// Runs `data` through the target's decoder and checks the invariants.
    ///
    /// # Errors
    ///
    /// A description of the violated invariant. A panic inside a decoder is
    /// not caught here: it propagates, which is how both harnesses want it.
    pub fn check(self, data: &[u8]) -> Result<(), String> {
        match self {
            Self::LlsdBinary => check_llsd(data, parse_llsd_binary, Llsd::to_llsd_binary),
            Self::LlsdNotation => check_llsd(data, parse_llsd_notation, Llsd::to_llsd_notation),
            Self::LlsdXml => check_llsd_xml(data),
            Self::LlsdSerialized => {
                // Dispatch only: each form's own target holds the round trip.
                drop(parse_llsd_serialized(data));
                Ok(())
            }
            Self::LlsdCross => check_llsd_cross(data),
            Self::Notecard => check_notecard(data),
            Self::Datagram => check_datagram(data),
        }
    }
}

/// Checks an LLSD codec whose parser takes bytes: anything `parse` accepts,
/// `write` must write in a form `parse` accepts again, and writing that must
/// give the same bytes.
fn check_llsd<E: core::fmt::Display>(
    data: &[u8],
    parse: fn(&[u8]) -> Result<Llsd, E>,
    write: fn(&Llsd) -> Vec<u8>,
) -> Result<(), String> {
    let Ok(value) = parse(data) else {
        return Ok(());
    };
    let once = write(&value);
    let reparsed = parse(&once)
        .map_err(|error| format!("its own encoding of an accepted value is refused: {error}"))?;
    let twice = write(&reparsed);
    if twice != once {
        return Err(format!(
            "re-encoding is not idempotent: {once:?} became {twice:?}"
        ));
    }
    Ok(())
}

/// [`check_llsd`] for LLSD-XML, whose parser takes text: bytes that are not
/// UTF-8 never reach it, since every caller decodes the body first.
fn check_llsd_xml(data: &[u8]) -> Result<(), String> {
    let Ok(text) = core::str::from_utf8(data) else {
        return Ok(());
    };
    let Ok(value) = parse_llsd_xml(text) else {
        return Ok(());
    };
    let once = value.to_llsd_xml();
    let reparsed = parse_llsd_xml(&once)
        .map_err(|error| format!("its own encoding of an accepted value is refused: {error}"))?;
    let twice = reparsed.to_llsd_xml();
    if twice != once {
        return Err(format!(
            "re-encoding is not idempotent: {once:?} became {twice:?}"
        ));
    }
    Ok(())
}

/// Checks that whatever binary LLSD accepts, notation and XML each write in a
/// form they read back as the same value, give or take what [`carried`]
/// allows.
///
/// Binary is the reading side because it is the most permissive form: any
/// `f64`, any (lossily decoded) UTF-8 string. Notation and XML admit nothing
/// binary does not, so reading either of them and writing the others is
/// covered by this one direction plus each form's own round trip.
fn check_llsd_cross(data: &[u8]) -> Result<(), String> {
    let Ok(value) = parse_llsd_binary(data) else {
        return Ok(());
    };
    let notation = value.to_llsd_notation();
    let from_notation = parse_llsd_notation(&notation).map_err(|error| {
        format!(
            "the notation writing of an accepted binary value is refused: {error}: {:?}",
            String::from_utf8_lossy(&notation)
        )
    })?;
    carried(&value, &from_notation, &|text: &str| text.to_owned())
        .map_err(|difference| format!("notation: {difference}"))?;
    let xml = value.to_llsd_xml();
    let from_xml = parse_llsd_xml(&xml).map_err(|error| {
        format!("the XML writing of an accepted binary value is refused: {error}: {xml:?}")
    })?;
    carried(&value, &from_xml, &xml_text).map_err(|difference| format!("XML: {difference}"))
}

/// What an XML 1.0 document can carry of `text`: every character the format
/// does not allow — the C0 controls but tab, newline and carriage return, and
/// U+FFFE and U+FFFF — becomes `?`, the reference viewer's substitute.
///
/// Written out here rather than called from `sl-llsd`, so the check is an
/// independent statement of the rule and not the code under test.
fn xml_text(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\t' | '\n' | '\r' => ch,
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => '?',
            other => other,
        })
        .collect()
}

/// Whether `read` is what a textual form must give back for `original`: the
/// same value, except that
///
/// - a non-finite real reads back as `0` — neither text form has a spelling
///   for NaN or an infinity its reader accepts, and `0` is what the
///   reference's XML reader makes of the `nan` its writer emits;
/// - each string, URI, date and map key reads back as `text` maps it, and two
///   keys `text` maps to one leave the value of the later in sorted order,
///   which is the one the writer emits last.
fn carried(original: &Llsd, read: &Llsd, text: &dyn Fn(&str) -> String) -> Result<(), String> {
    let same = match (original, read) {
        (Llsd::Real(before), Llsd::Real(after)) => {
            let expected = if before.is_finite() { *before } else { 0.0 };
            expected.to_bits() == after.to_bits()
        }
        (Llsd::String(before), Llsd::String(after))
        | (Llsd::Uri(before), Llsd::Uri(after))
        | (Llsd::Date(before), Llsd::Date(after)) => text(before) == *after,
        (Llsd::Array(before), Llsd::Array(after)) => {
            if before.len() != after.len() {
                return Err(format!(
                    "an array of {} read back with {}",
                    before.len(),
                    after.len()
                ));
            }
            for (index, (element, back)) in before.iter().zip(after).enumerate() {
                carried(element, back, text)
                    .map_err(|difference| format!("[{index}] {difference}"))?;
            }
            true
        }
        (Llsd::Map(before), Llsd::Map(after)) => {
            let mut entries: Vec<(&String, &Llsd)> = before.iter().collect();
            entries.sort_by(|left, right| left.0.cmp(right.0));
            let mut expected: HashMap<String, &Llsd> = HashMap::new();
            for (key, member) in entries {
                expected.insert(text(key), member);
            }
            if expected.len() != after.len() {
                return Err(format!(
                    "a map of {} distinct keys read back with {}",
                    expected.len(),
                    after.len()
                ));
            }
            for (key, member) in expected {
                let back = after
                    .get(&key)
                    .ok_or_else(|| format!("map key {key:?} is missing"))?;
                carried(member, back, text)
                    .map_err(|difference| format!("{{{key:?}}} {difference}"))?;
            }
            true
        }
        _ => original == read,
    };
    if same {
        Ok(())
    } else {
        Err(format!("{original:?} read back as {read:?}"))
    }
}

/// Checks the notecard codec: anything it decodes, it must encode in a form
/// it decodes again, and encoding that must give the same bytes.
fn check_notecard(data: &[u8]) -> Result<(), String> {
    let Ok(notecard) = Notecard::decode(data) else {
        return Ok(());
    };
    let once = notecard.encode();
    let redecoded = Notecard::decode(&once)
        .map_err(|error| format!("its own encoding of an accepted notecard is refused: {error}"))?;
    let twice = redecoded.encode();
    if twice != once {
        return Err(format!(
            "re-encoding is not idempotent: {:?} became {:?}",
            String::from_utf8_lossy(&once),
            String::from_utf8_lossy(&twice)
        ));
    }
    Ok(())
}

/// Checks a raw datagram through the steps a session takes: strip the header
/// and appended acks, zero-decode the body if flagged, read the message id,
/// and decode the message — reading a zero-coded body that ends in a zero run
/// leniently, as Second Life's short messages require.
///
/// A message that decodes must encode, and the encoding must decode strictly
/// (no lenient tail) and encode to the same bytes again.
fn check_datagram(data: &[u8]) -> Result<(), String> {
    let Ok(parsed) = parse_datagram(data) else {
        return Ok(());
    };
    let zerocoded = parsed.flags.contains(PacketFlags::ZEROCODED);
    let expanded;
    let body = if zerocoded {
        let Ok(decoded) = zero_decode(parsed.body) else {
            return Ok(());
        };
        expanded = decoded;
        expanded.as_slice()
    } else {
        parsed.body
    };
    let mut reader = if zerocoded && ends_in_zero_run(parsed.body) {
        Reader::with_zero_tail(body)
    } else {
        Reader::new(body)
    };
    let Ok(id) = MessageId::decode(&mut reader) else {
        return Ok(());
    };
    let Ok(message) = AnyMessage::decode(id, &mut reader) else {
        return Ok(());
    };
    let once = encode_message(&message)?;
    let mut strict = Reader::new(&once);
    let redecoded = AnyMessage::decode(id, &mut strict)
        .map_err(|error| format!("{}: its own encoding is refused: {error}", message.name()))?;
    if !strict.is_empty() {
        return Err(format!(
            "{}: its own encoding leaves {} byte(s) unread",
            message.name(),
            strict.remaining()
        ));
    }
    let twice = encode_message(&redecoded)?;
    if twice != once {
        return Err(format!(
            "{}: re-encoding is not idempotent: {once:?} became {twice:?}",
            message.name()
        ));
    }
    Ok(())
}

/// Encodes a decoded message's body. A message the decoder produced must
/// always be encodable — every count and length it holds came off the wire in
/// a field of the width the encoder writes.
fn encode_message(message: &AnyMessage) -> Result<Vec<u8>, String> {
    let mut writer = Writer::new();
    message.encode_body(&mut writer).map_err(|error| {
        format!(
            "{}: a decoded message does not encode: {error}",
            message.name()
        )
    })?;
    Ok(writer.into_bytes())
}
