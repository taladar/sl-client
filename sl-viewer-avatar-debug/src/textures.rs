//! The avatar texture slots as the debugging tools show them: which texture
//! each of an avatar's 45 slots holds, grouped by body region the way the
//! reference's `floater_avatar_textures.xml` lays them out, and **Dump Local
//! Textures** (Develop ▸ Avatar, Alt+Shift+M), which logs the state of our
//! own avatar's local textures (`LLVOAvatarSelf::dumpLocalTextures`).

use bevy::prelude::*;
use sl_client_bevy::{AgentKey, SlIdentity, TextureKey, Uuid, avatar_texture};
use sl_viewer_world_api::{AvatarState, DecodedTextures};
use sl_viewer_world_avatar::bake_inputs::OwnBakeInputs;

/// The texture the reference stands in for a slot nothing fills
/// (`IMG_DEFAULT_AVATAR`).
pub const IMG_DEFAULT_AVATAR: Uuid = Uuid::from_u128(0xc228_d1cf_4b5d_4ba8_84f4_899a_0796_aa97);

/// One slot as the Avatar Textures window shows it: the slot, the
/// reference's control name (the name a tooltip names it by) and its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureSlot {
    /// The avatar `TextureEntry` slot.
    pub slot: usize,
    /// The reference's name for it (`hair-baked`, `head_bodypaint`).
    pub name: &'static str,
    /// The localization key of its label.
    pub label_key: &'static str,
}

/// One body region's slots, its baked slot first.
#[derive(Debug, Clone, Copy)]
pub struct TextureGroup {
    /// The region's slots.
    pub slots: &'static [TextureSlot],
}

/// Shorthand for one [`TextureSlot`].
const fn slot(slot: usize, name: &'static str, label_key: &'static str) -> TextureSlot {
    TextureSlot {
        slot,
        name,
        label_key,
    }
}

/// The slots by region, in the reference window's order.
pub const TEXTURE_GROUPS: &[TextureGroup] = &[
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::HAIR_BAKED,
                "hair-baked",
                "avatar-textures-hair",
            ),
            slot(avatar_texture::HAIR, "hair_grain", "avatar-textures-hair"),
            slot(
                avatar_texture::HAIR_ALPHA,
                "hair_alpha",
                "avatar-textures-hair-alpha",
            ),
            slot(
                avatar_texture::HAIR_TATTOO,
                "hair_tattoo",
                "avatar-textures-hair-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::HEAD_BAKED,
                "head-baked",
                "avatar-textures-head",
            ),
            slot(
                avatar_texture::HEAD_BODYPAINT,
                "head_bodypaint",
                "avatar-textures-makeup",
            ),
            slot(
                avatar_texture::HEAD_ALPHA,
                "head_alpha",
                "avatar-textures-head-alpha",
            ),
            slot(
                avatar_texture::HEAD_TATTOO,
                "head_tattoo",
                "avatar-textures-head-tattoo",
            ),
            slot(
                avatar_texture::HEAD_UNIVERSAL_TATTOO,
                "head_universal_tattoo",
                "avatar-textures-head-universal-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::EYES_BAKED,
                "eyes-baked",
                "avatar-textures-eyes",
            ),
            slot(
                avatar_texture::EYES_IRIS,
                "eyes_iris",
                "avatar-textures-eye",
            ),
            slot(
                avatar_texture::EYES_ALPHA,
                "eyes_alpha",
                "avatar-textures-eyes-alpha",
            ),
            slot(
                avatar_texture::EYES_TATTOO,
                "eyes_tattoo",
                "avatar-textures-eyes-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::UPPER_BAKED,
                "upper-baked",
                "avatar-textures-upper-body",
            ),
            slot(
                avatar_texture::UPPER_BODYPAINT,
                "upper_bodypaint",
                "avatar-textures-upper-bodypaint",
            ),
            slot(
                avatar_texture::UPPER_UNDERSHIRT,
                "upper_undershirt",
                "avatar-textures-undershirt",
            ),
            slot(
                avatar_texture::UPPER_GLOVES,
                "upper_gloves",
                "avatar-textures-gloves",
            ),
            slot(
                avatar_texture::UPPER_SHIRT,
                "upper_shirt",
                "avatar-textures-shirt",
            ),
            slot(
                avatar_texture::UPPER_JACKET,
                "upper_jacket",
                "avatar-textures-upper-jacket",
            ),
            slot(
                avatar_texture::UPPER_ALPHA,
                "upper_alpha",
                "avatar-textures-upper-alpha",
            ),
            slot(
                avatar_texture::UPPER_TATTOO,
                "upper_tattoo",
                "avatar-textures-upper-tattoo",
            ),
            slot(
                avatar_texture::UPPER_UNIVERSAL_TATTOO,
                "upper_universal_tattoo",
                "avatar-textures-upper-universal-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::LOWER_BAKED,
                "lower-baked",
                "avatar-textures-lower-body",
            ),
            slot(
                avatar_texture::LOWER_BODYPAINT,
                "lower_bodypaint",
                "avatar-textures-lower-bodypaint",
            ),
            slot(
                avatar_texture::LOWER_UNDERPANTS,
                "lower_underpants",
                "avatar-textures-underpants",
            ),
            slot(
                avatar_texture::LOWER_SOCKS,
                "lower_socks",
                "avatar-textures-socks",
            ),
            slot(
                avatar_texture::LOWER_SHOES,
                "lower_shoes",
                "avatar-textures-shoes",
            ),
            slot(
                avatar_texture::LOWER_PANTS,
                "lower_pants",
                "avatar-textures-pants",
            ),
            slot(
                avatar_texture::LOWER_JACKET,
                "lower_jacket",
                "avatar-textures-jacket",
            ),
            slot(
                avatar_texture::LOWER_ALPHA,
                "lower_alpha",
                "avatar-textures-lower-alpha",
            ),
            slot(
                avatar_texture::LOWER_TATTOO,
                "lower_tattoo",
                "avatar-textures-lower-tattoo",
            ),
            slot(
                avatar_texture::LOWER_UNIVERSAL_TATTOO,
                "lower_universal_tattoo",
                "avatar-textures-lower-universal-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::SKIRT_BAKED,
                "skirt-baked",
                "avatar-textures-skirt",
            ),
            slot(avatar_texture::SKIRT, "skirt", "avatar-textures-skirt"),
            slot(
                avatar_texture::SKIRT_TATTOO,
                "skirt_tattoo",
                "avatar-textures-skirt-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::LEFT_ARM_BAKED,
                "leftarm-baked",
                "avatar-textures-left-arm",
            ),
            slot(
                avatar_texture::LEFT_ARM_TATTOO,
                "leftarm_tattoo",
                "avatar-textures-left-arm-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::LEFT_LEG_BAKED,
                "leftleg-baked",
                "avatar-textures-left-leg",
            ),
            slot(
                avatar_texture::LEFT_LEG_TATTOO,
                "leftleg_tattoo",
                "avatar-textures-left-leg-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::AUX1_BAKED,
                "aux1-baked",
                "avatar-textures-aux1",
            ),
            slot(
                avatar_texture::AUX1_TATTOO,
                "aux1_tattoo",
                "avatar-textures-aux1-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::AUX2_BAKED,
                "aux2-baked",
                "avatar-textures-aux2",
            ),
            slot(
                avatar_texture::AUX2_TATTOO,
                "aux2_tattoo",
                "avatar-textures-aux2-tattoo",
            ),
        ],
    },
    TextureGroup {
        slots: &[
            slot(
                avatar_texture::AUX3_BAKED,
                "aux3-baked",
                "avatar-textures-aux3",
            ),
            slot(
                avatar_texture::AUX3_TATTOO,
                "aux3_tattoo",
                "avatar-textures-aux3-tattoo",
            ),
        ],
    },
];

/// The `local_texture` name of a layer slot, or `None` for a baked slot.
#[must_use]
pub fn layer_name(slot: usize) -> Option<&'static str> {
    avatar_texture::LAYER_TEXTURES
        .iter()
        .find(|&&(layer, _name, _wearable)| layer == slot)
        .map(|&(_layer, name, _wearable)| name)
}

/// The texture in each of `agent`'s slots, in slot order, as the reference's
/// `update_texture_ctrl` reads them: a baked slot holds the bake the
/// appearance names; a layer slot is known only for our own avatar
/// (`own_inputs`), from the first worn wearable that fills it; anything else
/// is [`IMG_DEFAULT_AVATAR`].
#[must_use]
pub fn avatar_texture_ids(
    avatars: &AvatarState,
    own_inputs: Option<&OwnBakeInputs>,
    agent: AgentKey,
) -> Vec<Uuid> {
    let bakes = avatars.baked_textures.get(&agent);
    (0..avatar_texture::COUNT)
        .map(|slot| {
            if let Some(&(_layer, _name, wearable_type)) = avatar_texture::LAYER_TEXTURES
                .iter()
                .find(|&&(layer, _name, _wearable)| layer == slot)
            {
                let key = u32::try_from(slot).ok();
                return own_inputs
                    .and_then(|inputs| {
                        inputs
                            .worn_wearable_assets()
                            .filter(|(_item, asset)| asset.wearable_type == wearable_type)
                            .find_map(|(_item, asset)| {
                                asset.textures.get(&key?).copied().filter(|id| !id.is_nil())
                            })
                    })
                    .unwrap_or(IMG_DEFAULT_AVATAR);
            }
            bakes
                .and_then(|bakes| bakes.get(&slot))
                .map(|texture| texture.uuid())
                .filter(|id| !id.is_nil())
                .unwrap_or(IMG_DEFAULT_AVATAR)
        })
        .collect()
}

/// Log our own avatar's local textures (the menu item and its accelerator).
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DumpLocalTextures;

/// The `LocTex` log lines for our own avatar: per layer slot, `Baked` where
/// its region's bake is in place, `None` where nothing worn fills it, and
/// otherwise the decode's discard level and size — without the texture ids,
/// which the reference's release builds leave out too.
#[must_use]
pub fn local_texture_lines(
    ids: &[Uuid],
    baked: impl Fn(usize) -> bool,
    decoded: impl Fn(Uuid) -> Option<(u8, u32, u32)>,
) -> Vec<String> {
    avatar_texture::LAYER_TEXTURES
        .iter()
        .map(|&(slot, name, _wearable)| {
            let id = ids.get(slot).copied().unwrap_or(IMG_DEFAULT_AVATAR);
            if baked(slot) {
                format!("LocTex {name}: Baked")
            } else if id == IMG_DEFAULT_AVATAR {
                format!("LocTex {name}: None")
            } else if let Some((discard, width, height)) = decoded(id) {
                format!("LocTex {name}: Discard {discard}, ({width}, {height})")
            } else {
                format!("LocTex {name}: not decoded yet")
            }
        })
        .collect()
}

/// The baked slot a layer slot composites into.
const fn baked_slot_of(layer: usize) -> Option<usize> {
    use avatar_texture as tex;
    let slot = match layer {
        tex::HEAD_BODYPAINT | tex::HEAD_ALPHA | tex::HEAD_TATTOO | tex::HEAD_UNIVERSAL_TATTOO => {
            tex::HEAD_BAKED
        }
        tex::UPPER_SHIRT
        | tex::UPPER_BODYPAINT
        | tex::UPPER_JACKET
        | tex::UPPER_GLOVES
        | tex::UPPER_UNDERSHIRT
        | tex::UPPER_TATTOO
        | tex::UPPER_ALPHA
        | tex::UPPER_UNIVERSAL_TATTOO => tex::UPPER_BAKED,
        tex::LOWER_PANTS
        | tex::LOWER_BODYPAINT
        | tex::LOWER_SHOES
        | tex::LOWER_SOCKS
        | tex::LOWER_JACKET
        | tex::LOWER_UNDERPANTS
        | tex::LOWER_TATTOO
        | tex::LOWER_ALPHA
        | tex::LOWER_UNIVERSAL_TATTOO => tex::LOWER_BAKED,
        tex::EYES_IRIS | tex::EYES_TATTOO | tex::EYES_ALPHA => tex::EYES_BAKED,
        tex::SKIRT | tex::SKIRT_TATTOO => tex::SKIRT_BAKED,
        tex::HAIR | tex::HAIR_TATTOO | tex::HAIR_ALPHA => tex::HAIR_BAKED,
        tex::LEFT_ARM_TATTOO => tex::LEFT_ARM_BAKED,
        tex::LEFT_LEG_TATTOO => tex::LEFT_LEG_BAKED,
        tex::AUX1_TATTOO => tex::AUX1_BAKED,
        tex::AUX2_TATTOO => tex::AUX2_BAKED,
        tex::AUX3_TATTOO => tex::AUX3_BAKED,
        _other => return None,
    };
    Some(slot)
}

/// Carry out this frame's Dump Local Textures.
pub(crate) fn dump_local_textures(
    mut requests: MessageReader<DumpLocalTextures>,
    identity: Res<SlIdentity>,
    avatars: Res<AvatarState>,
    inputs: Option<Res<OwnBakeInputs>>,
    decoded: Option<Res<DecodedTextures>>,
) {
    if requests.read().count() == 0 {
        return;
    }
    let Some(agent) = identity.agent_id else {
        return;
    };
    let ids = avatar_texture_ids(&avatars, inputs.as_deref(), agent);
    let bakes = avatars.baked_textures.get(&agent);
    let baked = |slot: usize| {
        baked_slot_of(slot)
            .and_then(|baked| bakes?.get(&baked))
            .is_some_and(|texture| !texture.uuid().is_nil())
    };
    let decode = |id: Uuid| {
        let image = decoded.as_deref()?.get(TextureKey::from(id))?;
        Some((image.discard_level.get(), image.width, image.height))
    };
    info!("Local Textures:");
    for line in local_texture_lines(&ids, baked, decode) {
        info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::{IMG_DEFAULT_AVATAR, TEXTURE_GROUPS, local_texture_lines};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{Uuid, avatar_texture};
    use std::collections::HashSet;

    /// The window shows every one of the 45 slots exactly once.
    #[test]
    fn the_groups_hold_every_slot_once() {
        let slots: Vec<usize> = TEXTURE_GROUPS
            .iter()
            .flat_map(|group| group.slots.iter().map(|slot| slot.slot))
            .collect();
        let distinct: HashSet<usize> = slots.iter().copied().collect();
        assert_eq!(slots.len(), avatar_texture::COUNT);
        assert_eq!(distinct.len(), avatar_texture::COUNT);
    }

    /// A slot under a bake reads as baked, an empty one as none, and a
    /// decoded one by its discard level and size.
    #[test]
    fn the_local_texture_lines_say_baked_none_or_decoded() {
        let mut ids = vec![IMG_DEFAULT_AVATAR; avatar_texture::COUNT];
        let shirt = Uuid::from_u128(0x5);
        if let Some(entry) = ids.get_mut(avatar_texture::UPPER_SHIRT) {
            *entry = shirt;
        }
        let lines = local_texture_lines(
            &ids,
            |slot| slot == avatar_texture::HEAD_BODYPAINT,
            |id| (id == shirt).then_some((1, 256, 256)),
        );
        assert!(lines.contains(&"LocTex head_bodypaint: Baked".to_owned()));
        assert!(lines.contains(&"LocTex upper_shirt: Discard 1, (256, 256)".to_owned()));
        assert!(lines.contains(&"LocTex lower_pants: None".to_owned()));
    }
}
