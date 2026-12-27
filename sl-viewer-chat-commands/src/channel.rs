//! Which channel a typed line is said on: the reference's
//! `FSNearbyChat::stripChannelNumber`, shared by the chat bar and a
//! gesture's chat step through one remembered channel.

use bevy::prelude::*;
use sl_client_bevy::ChatChannel;

/// The channel a `/<number>` line last named, which a `//` line repeats (the
/// reference's `sLastSpecialChatChannel`, one for the whole viewer: a
/// gesture's `/5` sets it for the chat bar's `//` and the other way round).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastChatChannel(pub ChatChannel);

impl Default for LastChatChannel {
    /// Local chat, until a line names another channel.
    fn default() -> Self {
        Self(ChatChannel(0))
    }
}

/// Split `text` into its channel and message: `//text` says `text` on the
/// [`LastChatChannel`], `/<number> text` (or `/<number>text`, or a negative
/// number) on that channel, which it remembers; anything else is local chat.
/// The number is read as `strtol` reads it, from at most 63 digits, and the
/// whitespace after it is skipped.
pub fn strip_channel<'text>(
    text: &'text str,
    last: &mut LastChatChannel,
) -> (ChatChannel, &'text str) {
    if let Some(rest) = text.strip_prefix("//") {
        return (last.0, rest);
    }
    let Some(rest) = text.strip_prefix('/') else {
        return (ChatChannel(0), text);
    };
    let (negative, digits_from) = match rest.strip_prefix('-') {
        Some(after) => (true, after),
        None => (false, rest),
    };
    let digits_len = digits_from
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits_from.len())
        .min(63);
    let Some(digits) = digits_from
        .get(..digits_len)
        .filter(|digits| !digits.is_empty())
    else {
        return (ChatChannel(0), text);
    };
    // `strtol` saturates a number too long for its type.
    let number = digits.parse::<i32>().unwrap_or(i32::MAX);
    let channel = ChatChannel(if negative {
        number.saturating_neg()
    } else {
        number
    });
    last.0 = channel;
    let message = digits_from.get(digits_len..).unwrap_or("").trim_start();
    (channel, message)
}

#[cfg(test)]
mod tests {
    use super::{LastChatChannel, strip_channel};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::ChatChannel;

    /// A leading `/<number>` names the channel and is remembered; `//`
    /// repeats it.
    #[test]
    fn channel_prefixes() {
        let mut last = LastChatChannel::default();
        assert_eq!(
            strip_channel("//nothing yet", &mut last),
            (ChatChannel(0), "nothing yet")
        );
        assert_eq!(
            strip_channel("/5 ping", &mut last),
            (ChatChannel(5), "ping")
        );
        assert_eq!(
            strip_channel("//again", &mut last),
            (ChatChannel(5), "again")
        );
        assert_eq!(strip_channel("/33foo", &mut last), (ChatChannel(33), "foo"));
        assert_eq!(
            strip_channel("/-7 neg", &mut last),
            (ChatChannel(-7), "neg")
        );
        assert_eq!(last, LastChatChannel(ChatChannel(-7)));
        assert_eq!(
            strip_channel("/me waves", &mut last),
            (ChatChannel(0), "/me waves")
        );
        assert_eq!(strip_channel("hello", &mut last), (ChatChannel(0), "hello"));
        assert_eq!(strip_channel("/", &mut last), (ChatChannel(0), "/"));
        assert_eq!(strip_channel("/-", &mut last), (ChatChannel(0), "/-"));
        assert_eq!(last, LastChatChannel(ChatChannel(-7)));
    }
}
