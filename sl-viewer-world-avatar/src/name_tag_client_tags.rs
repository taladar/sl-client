//! **Client tags** on avatar name tags: the viewer another resident runs, as the
//! `(Name)` suffix after their name and an optional tag colour (Firestorm's
//! `FSData::resolveClientTag`, fed by `LLVOAvatar::applyParsedAppearanceMessage`).
//!
//! # Where a client tag comes from
//!
//! A viewer marks itself through the **head bodypaint** face of its avatar's
//! appearance texture entry (`TEX_HEAD_BODYPAINT`, face 0), which a server-baked
//! appearance never otherwise uses. Two schemes share the face:
//!
//! - the **id-based** ("new") system, marked by a non-zero glow on that face:
//!   the texture id's sixteen bytes *are* the viewer's name, as text up to the
//!   first NUL, and the face colour is the colour the viewer asks for;
//! - the **legacy** system, where the texture id names a viewer by a fixed
//!   UUID the receiving viewer looks up.
//!
//! The reference reads the face on **OpenSim only** (`!isInSecondLife()`):
//! Second Life's server-side baking leaves the face to the grid, so there is
//! nothing a viewer could have written there. This module does the same.
//!
//! # How much of the reference this carries
//!
//! Everything the reference decides on its own: both schemes, the visibility
//! modes (off, known viewers only, the id-based names too) and the colour
//! modes, with its defaults (tags **off**, colouring by the id-based system's
//! own colour). What it leaves out is the legacy **list**: Firestorm downloads
//! `client_list_v2.xml` from its own servers at login (or reads a copy shipped
//! with it), a list of legacy UUIDs this viewer has no source for. The handful
//! of viewers the reference names in its code when the list does not know an id
//! (Singularity, Kokua, Radegast, Imprudence) are carried as that code has
//! them. Its `Teapot` entry is not: the UUID literal it is written as is one
//! hex digit short, so the reference parses it as the nil id and tags every
//! avatar whose face has no texture as Teapot.

use bevy::prelude::*;
use std::collections::HashMap;

use sl_client_bevy::{AgentKey, SlEvent, SlSessionEvent, Uuid};

// Bound by the preferences general tab, so the keys live in
// `sl-viewer-settings`.
pub use sl_viewer_settings::keys::name_tag_content::{
    SETTING_CLIENT_TAG_COLOR, SETTING_CLIENT_TAG_VISIBILITY,
};

/// The face of an avatar's appearance texture entry a viewer marks itself in
/// (`TEX_HEAD_BODYPAINT`).
const CLIENT_TAG_FACE: usize = 0;

/// The viewers the reference recognises by their legacy tag UUID without its
/// downloaded list (`FSData::resolveClientTag`'s fallbacks).
const KNOWN_VIEWERS: [(Uuid, &str); 4] = [
    (
        Uuid::from_u128(0xf252_63b7_6167_4f34_a4ef_af65_213b_2e39),
        "Singularity",
    ),
    (
        Uuid::from_u128(0x4b6f_6b75_bf77_d1ff_0000_0000_0000_0000),
        "Kokua",
    ),
    (
        Uuid::from_u128(0xb748_af88_58e2_995b_cf26_9486_dea8_e830),
        "Radegast",
    ),
    (
        Uuid::from_u128(0xcc7a_030f_282f_c165_44d2_b5ee_572e_72bf),
        "Imprudence",
    ),
];

/// The colours a **known** viewer's tag may take without the id-based colour
/// mode: the reference accepts its face colour only when it is one of these.
/// Its list also names `(0.99, 0.39, 0.12)` and `(0.99, 0.56, 0.65)`, which no
/// byte colour equals, so they can never match there either.
const KNOWN_VIEWER_COLORS: [[u8; 3]; 6] = [
    [0, 0, 255],
    [255, 255, 0],
    [255, 0, 255],
    [255, 0, 0],
    [255, 255, 255],
    [0, 255, 0],
];

/// Which client tags a name tag shows (`FSClientTagsVisibility`): the order is
/// the reference's, and each mode includes the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ClientTagVisibility {
    /// No client tags at all (the reference default).
    #[default]
    Off,
    /// Only viewers known by their legacy UUID.
    KnownViewers,
    /// The reference's downloaded legacy list as well — which this viewer does
    /// not have, so this shows what [`Self::KnownViewers`] does.
    LegacyList,
    /// The id-based system's self-declared names too.
    IdBased,
}

impl ClientTagVisibility {
    /// The mode a stored setting value names (`0`–`3`; anything above is the
    /// widest mode).
    #[must_use]
    pub const fn from_setting(value: u32) -> Self {
        match value {
            0 => Self::Off,
            1 => Self::KnownViewers,
            2 => Self::LegacyList,
            _ => Self::IdBased,
        }
    }
}

/// How client tags colour a name tag (`FSColorClienttags`). Only two of the
/// reference's distinctions are drawn on by its code: whether colouring is on
/// at all, and whether the id-based system's own colour is honoured for every
/// tag ([`Self::IdBased`]) or only a known viewer's colour from a fixed palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ClientTagColoring {
    /// Client tags never colour a name.
    Off,
    /// One colour per viewer (the reference's mode 1).
    PerViewer,
    /// The user's colour per tag UUID (the reference's mode 2, its default).
    #[default]
    PerUuid,
    /// The id-based system's own colour.
    IdBased,
}

impl ClientTagColoring {
    /// The mode a stored setting value names (`0`–`3`).
    #[must_use]
    pub const fn from_setting(value: u32) -> Self {
        match value {
            0 => Self::Off,
            1 => Self::PerViewer,
            2 => Self::PerUuid,
            _ => Self::IdBased,
        }
    }
}

/// The client-tag face of one avatar's latest appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientTagFace {
    /// The face's texture id: a known viewer's UUID, or the id-based system's
    /// name bytes.
    pub texture: Uuid,
    /// The face colour, RGBA bytes.
    pub color: [u8; 4],
    /// Whether the id-based system marked it (a non-zero glow).
    pub id_based: bool,
}

/// What a name tag shows of a client tag, once resolved.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClientTag {
    /// The viewer's name, shown as `Name (Viewer)`.
    pub name: Option<String>,
    /// The tag colour, applied where nothing more important colours the tag.
    pub color: Option<Color>,
}

/// Resolve what a face says under the two settings
/// (`FSData::resolveClientTag`), or `None` when it shows nothing.
#[must_use]
pub fn resolve_client_tag(
    face: &ClientTagFace,
    visibility: ClientTagVisibility,
    coloring: ClientTagColoring,
) -> Option<ClientTag> {
    if visibility == ClientTagVisibility::Off {
        return None;
    }
    let known = KNOWN_VIEWERS
        .iter()
        .find(|(id, _name)| *id == face.texture)
        .map(|(_id, name)| *name);
    let mut tag = ClientTag {
        name: known.map(str::to_owned),
        color: None,
    };
    if face.id_based {
        if visibility >= ClientTagVisibility::IdBased {
            tag.name = id_based_name(face.texture);
        }
        let [red, green, blue, _alpha] = face.color;
        let honoured = coloring >= ClientTagColoring::IdBased
            || (known.is_some() && KNOWN_VIEWER_COLORS.contains(&[red, green, blue]));
        if honoured {
            let [r, g, b, a] = face.color;
            tag.color = Some(Color::srgba_u8(r, g, b, a));
        }
    }
    // The two narrow modes show known viewers only.
    if visibility <= ClientTagVisibility::KnownViewers && known.is_none() {
        return None;
    }
    // A colour without a colouring mode tints nothing.
    if coloring == ClientTagColoring::Off {
        tag.color = None;
    }
    (tag.name.is_some() || tag.color.is_some()).then_some(tag)
}

/// The id-based system's name: the texture id's bytes as text, up to the first
/// NUL, with control characters replaced as the reference does
/// (`LLStringFn::replace_ascii_controlchars`). `None` for an empty name.
fn id_based_name(texture: Uuid) -> Option<String> {
    let bytes = texture.as_bytes();
    let length = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    let name: String = String::from_utf8_lossy(bytes.get(..length)?)
        .chars()
        .map(|character| {
            if character.is_ascii_control() {
                '?'
            } else {
                character
            }
        })
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Each avatar's client-tag face, from its latest appearance on an OpenSim grid.
#[derive(Resource, Debug, Default)]
pub struct ClientTagFaces {
    /// The face per avatar.
    faces: HashMap<AgentKey, ClientTagFace>,
}

impl ClientTagFaces {
    /// The client-tag face of `agent`'s latest appearance, if one was read.
    #[must_use]
    pub fn face(&self, agent: AgentKey) -> Option<&ClientTagFace> {
        self.faces.get(&agent)
    }
}

/// Record each appearance's client-tag face (OpenSim only, as the reference),
/// and forget the avatars the viewer no longer tracks.
pub fn ingest_client_tag_faces(
    mut events: MessageReader<SlEvent>,
    mut faces: ResMut<ClientTagFaces>,
    currency: Option<Res<sl_viewer_kit::grid_currency::GridCurrency>>,
    avatars: Res<sl_viewer_world_api::AvatarState>,
) {
    let opensim = currency.is_some_and(|currency| currency.is_opensim());
    for event in events.read() {
        if let SlSessionEvent::AvatarAppearance(appearance) = &event.0 {
            if !opensim {
                continue;
            }
            let Some(face) = appearance.texture_entry.face(CLIENT_TAG_FACE) else {
                continue;
            };
            let recorded = ClientTagFace {
                texture: face.texture_id.uuid(),
                color: face.color,
                // Glow is never negative, so "non-zero" is "above zero".
                id_based: face.glow > 0.0,
            };
            if faces.faces.get(&appearance.avatar_id) != Some(&recorded) {
                let _previous = faces.faces.insert(appearance.avatar_id, recorded);
            }
        }
    }
    if avatars.is_changed()
        && faces
            .faces
            .keys()
            .any(|agent| !avatars.objects.contains_key(agent))
    {
        faces
            .faces
            .retain(|agent, _face| avatars.objects.contains_key(agent));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ClientTag, ClientTagColoring, ClientTagFace, ClientTagVisibility, KNOWN_VIEWERS,
        resolve_client_tag,
    };
    use bevy::prelude::Color;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    /// An id-based face naming `name` in `color`.
    fn id_based(name: &str, color: [u8; 4]) -> ClientTagFace {
        let mut bytes = [0_u8; 16];
        for (slot, byte) in bytes.iter_mut().zip(name.bytes()) {
            *slot = byte;
        }
        ClientTagFace {
            texture: Uuid::from_bytes(bytes),
            color,
            id_based: true,
        }
    }

    /// A legacy face carrying a known viewer's UUID.
    fn radegast() -> ClientTagFace {
        let texture = KNOWN_VIEWERS
            .iter()
            .find(|(_id, name)| *name == "Radegast")
            .map(|(id, _name)| *id)
            .unwrap_or_default();
        ClientTagFace {
            texture,
            color: [255, 0, 0, 255],
            id_based: false,
        }
    }

    /// Off by default, as in the reference: no face shows anything.
    #[test]
    fn client_tags_are_off_by_default() {
        assert_eq!(
            resolve_client_tag(
                &radegast(),
                ClientTagVisibility::default(),
                ClientTagColoring::default()
            ),
            None
        );
    }

    /// A known legacy UUID names its viewer in every visible mode, and a
    /// legacy face carries no colour.
    #[test]
    fn a_known_viewer_is_named() {
        for visibility in [
            ClientTagVisibility::KnownViewers,
            ClientTagVisibility::LegacyList,
            ClientTagVisibility::IdBased,
        ] {
            assert_eq!(
                resolve_client_tag(&radegast(), visibility, ClientTagColoring::IdBased),
                Some(ClientTag {
                    name: Some("Radegast".to_owned()),
                    color: None,
                }),
            );
        }
    }

    /// The id-based name shows only in the widest mode, and its colour only
    /// once the id-based colour mode honours it; the narrow modes hide an
    /// unknown viewer altogether.
    #[test]
    fn an_id_based_tag_needs_the_wide_modes() {
        let face = id_based("Cool VL", [10, 20, 30, 255]);
        assert_eq!(
            resolve_client_tag(
                &face,
                ClientTagVisibility::IdBased,
                ClientTagColoring::IdBased
            ),
            Some(ClientTag {
                name: Some("Cool VL".to_owned()),
                color: Some(Color::srgba_u8(10, 20, 30, 255)),
            }),
        );
        assert_eq!(
            resolve_client_tag(
                &face,
                ClientTagVisibility::IdBased,
                ClientTagColoring::PerUuid
            ),
            Some(ClientTag {
                name: Some("Cool VL".to_owned()),
                color: None,
            }),
            "the per-UUID mode does not take the id-based colour"
        );
        assert_eq!(
            resolve_client_tag(
                &face,
                ClientTagVisibility::LegacyList,
                ClientTagColoring::IdBased
            ),
            Some(ClientTag {
                name: None,
                color: Some(Color::srgba_u8(10, 20, 30, 255)),
            }),
            "below the id-based mode the name stays hidden and the colour shows"
        );
        assert_eq!(
            resolve_client_tag(
                &face,
                ClientTagVisibility::KnownViewers,
                ClientTagColoring::IdBased
            ),
            None,
            "the known-viewers mode drops a viewer it does not know"
        );
    }

    /// Colouring off strips a colour, and control characters in a name are
    /// replaced rather than drawn.
    #[test]
    fn colouring_off_and_control_characters() {
        let face = id_based("Bad\u{7}Tag", [255, 0, 0, 255]);
        assert_eq!(
            resolve_client_tag(&face, ClientTagVisibility::IdBased, ClientTagColoring::Off),
            Some(ClientTag {
                name: Some("Bad?Tag".to_owned()),
                color: None,
            }),
        );
    }
}
