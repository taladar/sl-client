//! The parse half of the reference's `cmd_line_chat`: which command a chat
//! line is, and its arguments.
//!
//! A line is a command when its first word is one of the configured command
//! words ([`CommandWords`], the `FSCmdLine*` settings) or one of the fixed
//! ones (`/touch`, `/siton`, `/standup` and the `/zoffset` family). Words
//! compare exactly, case included, as the reference's `==` on `std::string`
//! does.
//!
//! Not commands here, so said as chat: the packager's `zdrop` …
//! `kpackagerstop` ([[viewer-chat-bar-packager]]) and
//! `invrepair`, which the reference both runs (to no visible effect) and
//! says.
//!
//! Where the reference lets a command with unusable arguments fall through to
//! chat (`gtp` without two numbers, `calc` alone, `dd` with no number), so
//! does [`parse`]: it answers `None` and the line is said.

use sl_client_bevy::Uuid;

/// The configured command words, one per `FSCmdLine*` setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandWords {
    /// `FSCmdLinePos`: teleport to a position in the region.
    pub pos: String,
    /// `FSCmdLineDrawDistance`: set the draw distance.
    pub draw_distance: String,
    /// `FSCmdTeleportToCam`: teleport to the camera.
    pub teleport_to_cam: String,
    /// `FSCmdLineMedia`: play a media URL on the parcel.
    pub media: String,
    /// `FSCmdLineMusic`: play a music stream.
    pub music: String,
    /// `FSCmdLineBandWidth`: set the bandwidth limit.
    pub bandwidth: String,
    /// `FSCmdLineKeyToName`: name a key.
    pub key_to_name: String,
    /// `FSCmdLineOfferTp`: offer a teleport.
    pub offer_tp: String,
    /// `FSCmdLineGround`: teleport to the ground.
    pub ground: String,
    /// `FSCmdLineHeight`: teleport to a height.
    pub height: String,
    /// `FSCmdLineTeleportHome`: teleport home.
    pub teleport_home: String,
    /// `FSCmdLineRezPlatform`: rez a platform.
    pub rez_platform: String,
    /// `FSCmdLineMapTo`: teleport to a region by name.
    pub map_to: String,
    /// `FSCmdLineCalc`: calculate.
    pub calc: String,
    /// `FSCmdLineTP2`: teleport to an avatar.
    pub tp2: String,
    /// `FSCmdLineTrackPos`: track a position or avatar on the map.
    pub track_pos: String,
    /// `FSCmdLineClearChat`: clear nearby chat.
    pub clear_chat: String,
    /// `FSCmdLineCopyCam`: copy the camera position.
    pub copy_cam: String,
    /// `FSCmdLinePasteCam`: restore a copied camera position.
    pub paste_cam: String,
    /// `FSCmdLineRollDice`: roll dice.
    pub roll_dice: String,
    /// `FSCmdLineAO`: switch the Animation Overrider.
    pub ao: String,
}

impl Default for CommandWords {
    /// The reference's defaults.
    fn default() -> Self {
        Self {
            pos: "gtp".to_owned(),
            draw_distance: "dd".to_owned(),
            teleport_to_cam: "tp2cam".to_owned(),
            media: "/media".to_owned(),
            music: "/music".to_owned(),
            bandwidth: "bw".to_owned(),
            key_to_name: "key2name".to_owned(),
            offer_tp: "offertp".to_owned(),
            ground: "flr".to_owned(),
            height: "gth".to_owned(),
            teleport_home: "tph".to_owned(),
            rez_platform: "rezplat".to_owned(),
            map_to: "mapto".to_owned(),
            calc: "calc".to_owned(),
            tp2: "tp2".to_owned(),
            track_pos: "trkpos".to_owned(),
            clear_chat: "clrchat".to_owned(),
            copy_cam: "cpcampos".to_owned(),
            paste_cam: "pstcampos".to_owned(),
            roll_dice: "rolld".to_owned(),
            ao: "cao".to_owned(),
        }
    }
}

/// A number typed as absolute (`128`) or relative to the current value
/// (`+10`, `-5`), the reference's `parseAbsoluteOrRelativeF32`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Amount {
    /// The value itself.
    Absolute(f32),
    /// An offset from the current value.
    Relative(f32),
}

impl Amount {
    /// Parse `token`: a leading `+` or `-` makes it relative.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        let value = leading_float(token)?;
        Some(if token.starts_with(['+', '-']) {
            Self::Relative(value)
        } else {
            Self::Absolute(value)
        })
    }

    /// The value this amount names, given the `current` one.
    #[must_use]
    pub fn resolve(self, current: f32) -> f32 {
        match self {
            Self::Absolute(value) => value,
            Self::Relative(offset) => current + offset,
        }
    }
}

/// Where `mapto` lands in the region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapToPosition {
    /// The coordinates after a `|` (128, 128, 0 when they do not parse).
    Given(i32, i32, i32),
    /// No `|`: the agent's own position when `FSCmdLineMapToKeepPos` is on,
    /// else the region's centre.
    Default,
}

/// A camera pose typed as `<x, y, z>`, optionally `|<fx, fy, fz>` and
/// `|roll`, in region coordinates — the reference's `CmdlineCameraSpec`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSpec {
    /// The camera position.
    pub position: [f32; 3],
    /// Where it looks, when given.
    pub focus: Option<[f32; 3]>,
    /// Its roll, in radians, when given.
    pub roll: Option<f32>,
}

impl CameraSpec {
    /// Parse `text`, the reference's `parseCameraPositionString`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().splitn(3, '|');
        let position = bracket_vector(parts.next()?)?;
        let focus = match parts.next() {
            Some(segment) => Some(bracket_vector(segment)?),
            None => None,
        };
        let roll = match parts.next() {
            Some(segment) => Some(leading_float(segment.trim())?),
            None => None,
        };
        Some(Self {
            position,
            focus,
            roll,
        })
    }

    /// The pose as the reference writes it:
    /// `<x, y, z>|<fx, fy, fz>|roll`, three decimals each.
    #[must_use]
    pub fn format(position: [f32; 3], focus: [f32; 3], roll: f32) -> String {
        let [x, y, z] = position;
        let [fx, fy, fz] = focus;
        format!("<{x:.3}, {y:.3}, {z:.3}>|<{fx:.3}, {fy:.3}, {fz:.3}>|{roll:.3}")
    }
}

/// `<x, y, z>` (commas or spaces between), the reference's
/// `parseBracketVector3`.
fn bracket_vector(segment: &str) -> Option<[f32; 3]> {
    let inner = segment
        .trim()
        .strip_prefix('<')?
        .strip_suffix('>')?
        .replace(',', " ");
    let mut values = inner.split_whitespace().map(leading_float);
    let x = values.next()??;
    let y = values.next()??;
    let z = values.next()??;
    Some([x, y, z])
}

/// The number at the start of `token`, as `sscanf("%f")` and
/// `istream >> float` read it: `12abc` is 12, `abc` is nothing.
#[must_use]
pub fn leading_float(token: &str) -> Option<f32> {
    let bytes = token.as_bytes();
    let mut end = 0_usize;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end = 1;
    }
    let digits_start = end;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end = end.saturating_add(1);
    }
    let mut digits = end.saturating_sub(digits_start);
    if bytes.get(end) == Some(&b'.') {
        let fraction_start = end.saturating_add(1);
        let mut fraction_end = fraction_start;
        while bytes.get(fraction_end).is_some_and(u8::is_ascii_digit) {
            fraction_end = fraction_end.saturating_add(1);
        }
        digits = digits.saturating_add(fraction_end.saturating_sub(fraction_start));
        end = fraction_end;
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent_end = end.saturating_add(1);
        if matches!(bytes.get(exponent_end), Some(b'+' | b'-')) {
            exponent_end = exponent_end.saturating_add(1);
        }
        let exponent_digits_start = exponent_end;
        while bytes.get(exponent_end).is_some_and(u8::is_ascii_digit) {
            exponent_end = exponent_end.saturating_add(1);
        }
        if exponent_end > exponent_digits_start {
            end = exponent_end;
        }
    }
    token.get(..end)?.parse().ok()
}

/// The integer at the start of `token`, as `istream >> int` reads it.
#[must_use]
pub fn leading_int(token: &str) -> Option<i32> {
    let bytes = token.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits_start = end;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end = end.saturating_add(1);
    }
    if end == digits_start {
        return None;
    }
    token.get(..end)?.parse().ok()
}

/// A key typed in full, as `istream >> LLUUID` reads it.
fn key(token: Option<&&str>) -> Option<Uuid> {
    token.and_then(|token| Uuid::parse_str(token).ok())
}

/// What `cao` asks of the Animation Overrider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AoCommand {
    /// `cao on`: switch it on.
    On,
    /// `cao off`: switch it off.
    Off,
    /// `cao sit [on|off]`: the playing set's Override Sits on, off, or
    /// (`None`) the other way.
    Sits(Option<bool>),
}

/// `cao`'s arguments; `None` for anything it does not know, which does
/// nothing.
fn parse_ao(args: &[&str]) -> Option<AoCommand> {
    match args {
        ["on", ..] => Some(AoCommand::On),
        ["off", ..] => Some(AoCommand::Off),
        ["sit"] => Some(AoCommand::Sits(None)),
        ["sit", "on", ..] => Some(AoCommand::Sits(Some(true))),
        ["sit", "off", ..] => Some(AoCommand::Sits(Some(false))),
        _ => None,
    }
}

/// One parsed chat-bar command.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatCommand {
    /// `gtp x y [z]`: teleport within the region; `z` defaults to the
    /// agent's height.
    TeleportToPosition {
        /// Region east.
        x: f32,
        /// Region north.
        y: f32,
        /// Height, when typed.
        z: Option<f32>,
    },
    /// `dd <distance>` (absolute or relative).
    DrawDistance(Amount),
    /// `dd` from a gesture: the reference's notice that stepping replaced it.
    DrawDistanceGesture,
    /// `tp2cam`.
    TeleportToCamera,
    /// `/media <url> <type>`.
    Media {
        /// The URL.
        url: String,
        /// Its MIME type.
        media_type: String,
    },
    /// `/music <url>`.
    Music(String),
    /// `bw <kbps>`, clamped to 50 … 3000.
    Bandwidth(i32),
    /// `key2name <key>`; `None` when no key was given.
    KeyToName(Option<Uuid>),
    /// `/touch <key>`.
    Touch(Option<Uuid>),
    /// `/siton <key>`.
    SitOn(Option<Uuid>),
    /// `/standup`.
    StandUp,
    /// `/zoffset_up`.
    HoverUp,
    /// `/zoffset_down`.
    HoverDown,
    /// `/zoffset_reset`.
    HoverReset,
    /// `/zoffset <value>`; `None` for the usage, an unparsable value does
    /// nothing.
    Hover(Option<Option<Amount>>),
    /// `offertp <key>`.
    OfferTeleport(Option<Uuid>),
    /// `flr [offset]`: teleport to the ground, raised by a non-negative
    /// offset.
    Ground(Option<f32>),
    /// `gth <z>`; `None` when the height does not parse (nothing happens).
    Height(Option<Amount>),
    /// `tph`.
    TeleportHome,
    /// `rezplat [width]`.
    RezPlatform(Option<f32>),
    /// `mapto <region>[|x y z]`; `None` without a region (nothing happens).
    MapTo(Option<(String, MapToPosition)>),
    /// `calc <expression>`.
    Calc(String),
    /// `tp2 <name>`; `None` without a name.
    TeleportToAvatar(Option<String>),
    /// `trkpos <pos or name>`; `None` for the usage.
    TrackPosition(Option<String>),
    /// `clrchat`.
    ClearChat,
    /// `cpcampos`.
    CopyCamera,
    /// `pstcampos <pose>`; `None` when it does not parse.
    PasteCamera(Option<CameraSpec>),
    /// `rolld …`, the words after the command.
    RollDice(Vec<String>),
    /// `cao …`; `None` for arguments it does not know (nothing happens).
    AnimationOverrider(Option<AoCommand>),
}

/// The command `line` is, when it is one; `from_gesture` for a gesture's chat
/// step, which turns `dd` into its obsolete notice.
#[must_use]
pub fn parse(line: &str, words: &CommandWords, from_gesture: bool) -> Option<ChatCommand> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let (&command, args) = tokens.split_first()?;
    // The text after the command word and one separator, as the reference's
    // `revised_text.substr(command.length() + 1)` takes it.
    let tail = line
        .trim_start()
        .get(command.len()..)
        .and_then(|rest| rest.get(1..))
        .unwrap_or("");
    let arg = |index: usize| args.get(index).copied();
    let parsed = if command == words.pos {
        let x = arg(0).and_then(leading_float)?;
        let y = arg(1).and_then(leading_float)?;
        ChatCommand::TeleportToPosition {
            x,
            y,
            z: arg(2).and_then(leading_float),
        }
    } else if command == words.draw_distance {
        if from_gesture {
            ChatCommand::DrawDistanceGesture
        } else {
            ChatCommand::DrawDistance(arg(0).and_then(Amount::parse)?)
        }
    } else if command == words.teleport_to_cam {
        ChatCommand::TeleportToCamera
    } else if command == words.media {
        ChatCommand::Media {
            url: arg(0)?.to_owned(),
            media_type: arg(1)?.to_owned(),
        }
    } else if command == words.music {
        ChatCommand::Music(arg(0)?.to_owned())
    } else if command == words.bandwidth {
        ChatCommand::Bandwidth(arg(0).and_then(leading_int)?.clamp(50, 3000))
    } else if command == words.key_to_name {
        ChatCommand::KeyToName(key(args.first()))
    } else if command == "/touch" {
        ChatCommand::Touch(key(args.first()))
    } else if command == "/siton" {
        ChatCommand::SitOn(key(args.first()))
    } else if command == "/standup" {
        ChatCommand::StandUp
    } else if command == "/zoffset_up" {
        ChatCommand::HoverUp
    } else if command == "/zoffset_down" {
        ChatCommand::HoverDown
    } else if command == "/zoffset_reset" {
        ChatCommand::HoverReset
    } else if command == "/zoffset" {
        ChatCommand::Hover(arg(0).map(Amount::parse))
    } else if command == words.offer_tp {
        ChatCommand::OfferTeleport(key(args.first()))
    } else if command == words.ground {
        ChatCommand::Ground(arg(0).and_then(leading_float))
    } else if command == words.height {
        ChatCommand::Height(Amount::parse(arg(0)?))
    } else if command == words.teleport_home {
        ChatCommand::TeleportHome
    } else if command == words.rez_platform {
        ChatCommand::RezPlatform(arg(0).and_then(leading_float))
    } else if command == words.map_to {
        ChatCommand::MapTo(parse_map_to(tail))
    } else if command == words.calc {
        if tail.is_empty() {
            return None;
        }
        ChatCommand::Calc(tail.to_owned())
    } else if command == words.tp2 {
        let name = tail.trim();
        ChatCommand::TeleportToAvatar((!name.is_empty()).then(|| name.to_owned()))
    } else if command == words.track_pos {
        let target = tail.trim();
        ChatCommand::TrackPosition((!target.is_empty()).then(|| target.to_owned()))
    } else if command == words.clear_chat {
        ChatCommand::ClearChat
    } else if command == words.copy_cam {
        ChatCommand::CopyCamera
    } else if command == words.paste_cam {
        ChatCommand::PasteCamera(CameraSpec::parse(tail))
    } else if command == words.roll_dice {
        ChatCommand::RollDice(args.iter().map(|&word| word.to_owned()).collect())
    } else if command == words.ao {
        ChatCommand::AnimationOverrider(parse_ao(args))
    } else {
        return None;
    };
    Some(parsed)
}

/// `mapto`'s argument: the region and where in it.
fn parse_map_to(tail: &str) -> Option<(String, MapToPosition)> {
    if tail.is_empty() {
        return None;
    }
    Some(match tail.split_once('|') {
        Some((region, coordinates)) => {
            let mut numbers = coordinates.split_whitespace().map(leading_int);
            let position = match (numbers.next(), numbers.next(), numbers.next()) {
                (Some(Some(x)), Some(Some(y)), Some(Some(z))) => MapToPosition::Given(x, y, z),
                _incomplete => MapToPosition::Given(128, 128, 0),
            };
            (region.trim().to_owned(), position)
        }
        None => (tail.to_owned(), MapToPosition::Default),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Amount, AoCommand, CameraSpec, ChatCommand, CommandWords, MapToPosition, leading_float,
        parse,
    };
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    /// `line` parsed against the default words, not from a gesture.
    fn command(line: &str) -> Option<ChatCommand> {
        parse(line, &CommandWords::default(), false)
    }

    /// A line whose first word is no command is chat.
    #[test]
    fn plain_chat_is_no_command() {
        assert_eq!(command("hello there"), None);
        assert_eq!(command(""), None);
        assert_eq!(command("/me waves"), None);
        // Words compare exactly, case included.
        assert_eq!(command("GTP 1 2"), None);
    }

    /// `gtp` needs two numbers and takes a third; short of two it is chat.
    #[test]
    fn teleport_to_position() {
        assert_eq!(
            command("gtp 10 20 30"),
            Some(ChatCommand::TeleportToPosition {
                x: 10.0,
                y: 20.0,
                z: Some(30.0),
            })
        );
        assert_eq!(
            command("gtp 10 20"),
            Some(ChatCommand::TeleportToPosition {
                x: 10.0,
                y: 20.0,
                z: None,
            })
        );
        assert_eq!(command("gtp 10"), None);
        assert_eq!(command("gtp there"), None);
    }

    /// A configured word replaces the default one.
    #[test]
    fn configured_words_are_honoured() {
        let words = CommandWords {
            teleport_home: "home!".to_owned(),
            ..CommandWords::default()
        };
        assert_eq!(
            parse("home!", &words, false),
            Some(ChatCommand::TeleportHome)
        );
        assert_eq!(parse("tph", &words, false), None);
    }

    /// `dd` takes an absolute or relative distance, and from a gesture is the
    /// stepping notice.
    #[test]
    fn draw_distance() {
        assert_eq!(
            command("dd 256"),
            Some(ChatCommand::DrawDistance(Amount::Absolute(256.0)))
        );
        assert_eq!(
            command("dd +32"),
            Some(ChatCommand::DrawDistance(Amount::Relative(32.0)))
        );
        assert_eq!(command("dd"), None);
        assert_eq!(
            parse("dd 64", &CommandWords::default(), true),
            Some(ChatCommand::DrawDistanceGesture)
        );
    }

    /// The commands that are always consumed, arguments or not.
    #[test]
    fn consumed_without_arguments() {
        assert_eq!(command("key2name"), Some(ChatCommand::KeyToName(None)));
        assert_eq!(
            command("offertp nope"),
            Some(ChatCommand::OfferTeleport(None))
        );
        assert_eq!(command("mapto"), Some(ChatCommand::MapTo(None)));
        assert_eq!(command("tp2"), Some(ChatCommand::TeleportToAvatar(None)));
        assert_eq!(command("trkpos"), Some(ChatCommand::TrackPosition(None)));
        assert_eq!(command("/zoffset"), Some(ChatCommand::Hover(None)));
        assert_eq!(command("flr"), Some(ChatCommand::Ground(None)));
        assert_eq!(command("rolld"), Some(ChatCommand::RollDice(Vec::new())));
        // And those that fall through to chat without them.
        assert_eq!(command("calc"), None);
        assert_eq!(command("/music"), None);
        assert_eq!(command("/media http://x"), None);
        assert_eq!(command("bw"), None);
        assert_eq!(command("gth"), None);
    }

    /// Keys parse in full.
    #[test]
    fn keys() {
        let id = Uuid::from_u128(0x1234);
        assert_eq!(
            command(&format!("/touch {id}")),
            Some(ChatCommand::Touch(Some(id)))
        );
        assert_eq!(
            command(&format!("key2name {id}")),
            Some(ChatCommand::KeyToName(Some(id)))
        );
    }

    /// `cao` switches the overrider or its sit override; anything else it
    /// takes and does nothing with, as the reference does.
    #[test]
    fn cao_switches_the_overrider() {
        let ao = |line: &str| match command(line) {
            Some(ChatCommand::AnimationOverrider(ao)) => Ok(ao),
            other => Err(other),
        };
        assert_eq!(ao("cao on"), Ok(Some(AoCommand::On)));
        assert_eq!(ao("cao off"), Ok(Some(AoCommand::Off)));
        assert_eq!(ao("cao sit"), Ok(Some(AoCommand::Sits(None))));
        assert_eq!(ao("cao sit on"), Ok(Some(AoCommand::Sits(Some(true)))));
        assert_eq!(ao("cao sit off"), Ok(Some(AoCommand::Sits(Some(false)))));
        assert_eq!(ao("cao"), Ok(None));
        assert_eq!(ao("cao On"), Ok(None));
        assert_eq!(ao("cao sit maybe"), Ok(None));
    }

    /// The commands left out are chat.
    #[test]
    fn left_out_commands_are_chat() {
        assert_eq!(command("zdrop on x y"), None);
        assert_eq!(command("ktake Box a"), None);
        assert_eq!(command("invrepair"), None);
    }

    /// `mapto` takes a region name of several words, with or without
    /// coordinates.
    #[test]
    fn map_to() {
        assert_eq!(
            command("mapto Da Boom"),
            Some(ChatCommand::MapTo(Some((
                "Da Boom".to_owned(),
                MapToPosition::Default
            ))))
        );
        assert_eq!(
            command("mapto Da Boom | 10 20 30"),
            Some(ChatCommand::MapTo(Some((
                "Da Boom".to_owned(),
                MapToPosition::Given(10, 20, 30)
            ))))
        );
        assert_eq!(
            command("mapto Ahern|x"),
            Some(ChatCommand::MapTo(Some((
                "Ahern".to_owned(),
                MapToPosition::Given(128, 128, 0)
            ))))
        );
    }

    /// `calc` and `tp2` take the rest of the line as typed.
    #[test]
    fn rest_of_line() {
        assert_eq!(
            command("calc 2 + 2"),
            Some(ChatCommand::Calc("2 + 2".to_owned()))
        );
        assert_eq!(
            command("tp2 some one"),
            Some(ChatCommand::TeleportToAvatar(Some("some one".to_owned())))
        );
    }

    /// The bandwidth is clamped.
    #[test]
    fn bandwidth_is_clamped() {
        assert_eq!(command("bw 10"), Some(ChatCommand::Bandwidth(50)));
        assert_eq!(command("bw 9000"), Some(ChatCommand::Bandwidth(3000)));
        assert_eq!(command("bw 500"), Some(ChatCommand::Bandwidth(500)));
    }

    /// The camera pose reads a position, then optionally focus and roll.
    #[test]
    fn camera_pose() {
        assert_eq!(
            CameraSpec::parse("<1, 2, 3>"),
            Some(CameraSpec {
                position: [1.0, 2.0, 3.0],
                focus: None,
                roll: None,
            })
        );
        assert_eq!(
            CameraSpec::parse("<1 2 3>|<4,5,6>|0.5"),
            Some(CameraSpec {
                position: [1.0, 2.0, 3.0],
                focus: Some([4.0, 5.0, 6.0]),
                roll: Some(0.5),
            })
        );
        assert_eq!(CameraSpec::parse("1, 2, 3"), None);
        assert_eq!(CameraSpec::parse("<1, 2>"), None);
        assert_eq!(
            CameraSpec::format([1.0, 2.5, 3.0], [4.0, 5.0, 6.125], 0.0),
            "<1.000, 2.500, 3.000>|<4.000, 5.000, 6.125>|0.000"
        );
        assert_eq!(
            command("pstcampos nonsense"),
            Some(ChatCommand::PasteCamera(None))
        );
    }

    /// Numbers read as `sscanf` reads them: a numeric prefix.
    #[test]
    fn numeric_prefixes() {
        assert_eq!(leading_float("12abc"), Some(12.0));
        assert_eq!(leading_float("-1.5e2"), Some(-150.0));
        assert_eq!(leading_float(".5"), Some(0.5));
        assert_eq!(leading_float("abc"), None);
        assert_eq!(leading_float("+"), None);
    }
}
