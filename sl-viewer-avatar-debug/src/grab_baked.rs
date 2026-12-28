//! **Grab Baked Texture**: Develop ▸ Avatar ▸ *Grab Baked Texture* ▸ Iris /
//! Head / Upper Body / Lower Body / Skirt — one of our own avatar's bakes,
//! saved (the reference's `handle_grab_baked_texture`).
//!
//! An entry is offered exactly when the reference's `canGrabBakedTexture`
//! allows it: the region is baked, and — unless we are a god — every texture
//! a worn wearable feeds into it is in our inventory with full permissions,
//! so a bake cannot launder somebody else's work out of the textures it was
//! made from.
//!
//! The bake is the grid's where the grid bakes centrally (Second Life) and
//! this viewer's own composite where it does not (OpenSim).
//!
//! A deliberate difference: the reference files the bake's asset id in the
//! inventory as a texture item, which needs an asset the grid stores. A
//! central bake is no such asset any more (the bake service serves it, the
//! asset store does not), and a client composite on a grid that bakes centrally
//! never leaves the viewer, so the bake is written to a PNG file of the user's
//! choosing instead — the same image either way.

use std::collections::HashSet;
use std::path::Path;

use bevy::prelude::*;
use image::ImageEncoder as _;
use sl_client_bevy::{
    AgentKey, BakeRegion, DecodedTexture, Permissions, SlIdentity, TextureKey, Uuid, avatar_texture,
};
use sl_viewer_inventory::inventory::InventoryModel;
use sl_viewer_notifications::ShowNotification;
use sl_viewer_platform::file_dialog::{
    FileDialogClosed, FileDialogFilter, FileDialogOutcome, FileDialogSelection, OpenFileDialog,
};
use sl_viewer_ui_core::i18n::{TransArgs, Translator};
use sl_viewer_world_api::{AvatarState, DecodedTextures};
use sl_viewer_world_avatar::bake_inputs::OwnBakeInputs;

use crate::textures::IMG_DEFAULT_AVATAR;

/// The file chooser's purpose for a grabbed bake.
pub const GRAB_BAKED_PURPOSE: &str = "avatar-debug-grab-baked";

/// One bake the menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrabbedBake {
    /// The eyes bake (*Iris*).
    Iris,
    /// The head bake.
    Head,
    /// The upper-body bake.
    UpperBody,
    /// The lower-body bake.
    LowerBody,
    /// The skirt bake.
    Skirt,
}

impl GrabbedBake {
    /// Every bake the menu offers, in its order.
    pub const ALL: [Self; 5] = [
        Self::Iris,
        Self::Head,
        Self::UpperBody,
        Self::LowerBody,
        Self::Skirt,
    ];

    /// The bake region.
    #[must_use]
    pub const fn region(self) -> BakeRegion {
        match self {
            Self::Iris => BakeRegion::Eyes,
            Self::Head => BakeRegion::Head,
            Self::UpperBody => BakeRegion::UpperBody,
            Self::LowerBody => BakeRegion::LowerBody,
            Self::Skirt => BakeRegion::Skirt,
        }
    }

    /// The reference's menu parameter (`iris`, `head`, `upper`, `lower`,
    /// `skirt`), which also names the suggested file.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Iris => "iris",
            Self::Head => "head",
            Self::UpperBody => "upper",
            Self::LowerBody => "lower",
            Self::Skirt => "skirt",
        }
    }

    /// The layer slots that feed the bake (the reference's `mLocalTextures`
    /// of its `BakedEntry`).
    #[must_use]
    pub const fn layer_slots(self) -> &'static [usize] {
        use avatar_texture as tex;
        match self {
            Self::Iris => &[tex::EYES_IRIS, tex::EYES_TATTOO, tex::EYES_ALPHA],
            Self::Head => &[
                tex::HEAD_BODYPAINT,
                tex::HEAD_TATTOO,
                tex::HEAD_ALPHA,
                tex::HEAD_UNIVERSAL_TATTOO,
            ],
            Self::UpperBody => &[
                tex::UPPER_SHIRT,
                tex::UPPER_BODYPAINT,
                tex::UPPER_JACKET,
                tex::UPPER_GLOVES,
                tex::UPPER_UNDERSHIRT,
                tex::UPPER_TATTOO,
                tex::UPPER_ALPHA,
                tex::UPPER_UNIVERSAL_TATTOO,
            ],
            Self::LowerBody => &[
                tex::LOWER_PANTS,
                tex::LOWER_BODYPAINT,
                tex::LOWER_SHOES,
                tex::LOWER_SOCKS,
                tex::LOWER_JACKET,
                tex::LOWER_UNDERPANTS,
                tex::LOWER_TATTOO,
                tex::LOWER_ALPHA,
                tex::LOWER_UNIVERSAL_TATTOO,
            ],
            Self::Skirt => &[tex::SKIRT, tex::SKIRT_TATTOO],
        }
    }
}

/// Save one of our own avatar's bakes.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrabBakedTexture(pub GrabbedBake);

/// The bakes that may be grabbed right now — what enables the menu's
/// entries.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct GrabbableBakes {
    /// The bakes on offer.
    bakes: HashSet<GrabbedBake>,
}

impl GrabbableBakes {
    /// Whether `bake` may be grabbed.
    #[must_use]
    pub fn can_grab(&self, bake: GrabbedBake) -> bool {
        self.bakes.contains(&bake)
    }
}

/// The bake waiting for its chooser.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingGrab {
    /// The bake the open chooser is for.
    bake: Option<GrabbedBake>,
}

/// Whether an item's permissions let its owner do anything with it — modify,
/// copy and transfer (`getIsFullPerm`).
const fn is_full_perm(owner: Permissions) -> bool {
    owner.contains(
        Permissions::MODIFY
            .union(Permissions::COPY)
            .union(Permissions::TRANSFER),
    )
}

/// Whether every texture `textures` names (the bake's layer textures, the
/// default avatar texture standing for none) is one of `full_perm` — the
/// assets of the inventory's full-permission items.
#[must_use]
pub fn textures_allow_grab(textures: &[Uuid], full_perm: &HashSet<Uuid>) -> bool {
    textures
        .iter()
        .filter(|&&texture| texture != IMG_DEFAULT_AVATAR && !texture.is_nil())
        .all(|texture| full_perm.contains(texture))
}

/// What deciding and doing a grab reads, bundled as one system parameter.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct GrabFacts<'w> {
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// The avatars and their bakes.
    avatars: Res<'w, AvatarState>,
    /// Our own worn wearables and composites.
    inputs: Option<Res<'w, OwnBakeInputs>>,
    /// The decoded textures, holding a central bake once fetched.
    decoded: Option<Res<'w, DecodedTextures>>,
    /// The inventory, for the full-permission check.
    model: Option<Res<'w, InventoryModel>>,
    /// Whether we are a god, who may grab anything baked.
    god_level: Option<Res<'w, sl_viewer_social::AgentGodLevel>>,
}

impl GrabFacts<'_> {
    /// Our own avatar's bake of `bake` on the grid, if it named one.
    fn central_bake(&self, agent: AgentKey, bake: GrabbedBake) -> Option<TextureKey> {
        self.avatars
            .baked_textures
            .get(&agent)?
            .get(&bake.region().slot())
            .copied()
            .filter(|texture| {
                let id = texture.uuid();
                !id.is_nil() && id != IMG_DEFAULT_AVATAR
            })
    }

    /// Whether `bake` is baked at all (`isTextureDefined` on its slot).
    fn is_baked(&self, agent: AgentKey, bake: GrabbedBake) -> bool {
        self.inputs
            .as_deref()
            .is_some_and(|inputs| inputs.has_composite(bake.region()))
            || self.central_bake(agent, bake).is_some()
    }

    /// The textures our worn wearables feed into `bake`.
    fn layer_textures(&self, bake: GrabbedBake) -> Vec<Uuid> {
        let Some(inputs) = self.inputs.as_deref() else {
            return Vec::new();
        };
        inputs
            .worn_wearable_assets()
            .flat_map(|(_item, asset)| {
                bake.layer_slots()
                    .iter()
                    .filter_map(|&slot| asset.textures.get(&u32::try_from(slot).ok()?).copied())
            })
            .collect()
    }

    /// The bakes that may be grabbed now.
    fn grabbable(&self) -> GrabbableBakes {
        let Some(agent) = self.identity.agent_id else {
            return GrabbableBakes::default();
        };
        let god = self.god_level.as_ref().is_some_and(|level| level.is_god());
        let full_perm: HashSet<Uuid> = if god {
            HashSet::new()
        } else {
            self.model.as_deref().map_or_else(HashSet::new, |model| {
                model
                    .all_loaded_items()
                    .filter(|item| is_full_perm(item.permissions.owner))
                    .map(|item| item.asset_id)
                    .collect()
            })
        };
        GrabbableBakes {
            bakes: GrabbedBake::ALL
                .into_iter()
                .filter(|&bake| {
                    self.is_baked(agent, bake)
                        && (god || textures_allow_grab(&self.layer_textures(bake), &full_perm))
                })
                .collect(),
        }
    }

    /// The image of `bake`: this viewer's composite where it composites our
    /// avatar, otherwise the grid's bake once it has decoded.
    fn image(&self, bake: GrabbedBake) -> Option<DecodedTexture> {
        if let Some(composite) = self
            .inputs
            .as_deref()
            .and_then(|inputs| inputs.composite(bake.region()))
        {
            return Some(composite);
        }
        let agent = self.identity.agent_id?;
        let texture = self.central_bake(agent, bake)?;
        self.decoded
            .as_deref()?
            .get(texture)
            .map(|image| DecodedTexture::clone(image))
    }
}

/// Keep [`GrabbableBakes`] current, when anything it is decided from changed.
pub(crate) fn update_grabbable_bakes(facts: GrabFacts, mut grabbable: ResMut<GrabbableBakes>) {
    let changed = facts.avatars.is_changed()
        || facts.inputs.as_ref().is_some_and(Res::is_changed)
        || facts.model.as_ref().is_some_and(Res::is_changed)
        || facts.god_level.as_ref().is_some_and(Res::is_changed);
    if !changed {
        return;
    }
    let now = facts.grabbable();
    if *grabbable != now {
        *grabbable = now;
    }
}

/// Open the save chooser for a grab the menu asked for.
pub(crate) fn ask_where_to_save_bake(
    mut requests: MessageReader<GrabBakedTexture>,
    grabbable: Res<GrabbableBakes>,
    translator: Translator,
    mut pending: ResMut<PendingGrab>,
    mut dialogs: MessageWriter<OpenFileDialog>,
) {
    let Some(&GrabBakedTexture(bake)) = requests.read().last() else {
        return;
    };
    if !grabbable.can_grab(bake) {
        warn!(
            "Grab Baked Texture: the {} bake may not be grabbed",
            bake.token()
        );
        return;
    }
    pending.bake = Some(bake);
    let text = |key: &str| translator.get(key);
    dialogs.write(OpenFileDialog {
        purpose: GRAB_BAKED_PURPOSE.into(),
        title: text("avatar-debug-grab-baked-title"),
        filters: vec![FileDialogFilter {
            label: text("avatar-debug-png-filter"),
            extensions: vec!["png".to_owned()],
        }],
        start_dir: None,
        selection: FileDialogSelection::Save {
            file_name: format!("{}_baked.png", bake.token()).into(),
        },
    });
}

/// Save the bake to the file chosen for it, and say how it went.
pub(crate) fn save_chosen_bake(
    mut closed: MessageReader<FileDialogClosed>,
    mut pending: ResMut<PendingGrab>,
    facts: GrabFacts,
    translator: Translator,
    mut notifications: MessageWriter<ShowNotification>,
) {
    for answer in closed.read() {
        if &*answer.purpose != GRAB_BAKED_PURPOSE {
            continue;
        }
        let Some(bake) = pending.bake.take() else {
            continue;
        };
        let FileDialogOutcome::Picked(path) = &answer.outcome else {
            continue;
        };
        let Some(image) = facts.image(bake) else {
            warn!(
                "Grab Baked Texture: the {} bake is not here any more",
                bake.token()
            );
            continue;
        };
        notifications.write(save_png(&image, path, &translator));
    }
}

/// `image` encoded as a PNG.
///
/// # Errors
///
/// The encoder's error, for an image whose pixels do not match its size.
pub fn encode_png(image: &DecodedTexture) -> Result<Vec<u8>, image::ImageError> {
    let mut encoded = Vec::new();
    image::codecs::png::PngEncoder::new(&mut encoded).write_image(
        &image.pixels,
        image.width,
        image.height,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(encoded)
}

/// Write `image` to `path` as a PNG: the notice saying where it went, or why
/// it did not.
fn save_png(image: &DecodedTexture, path: &Path, translator: &Translator) -> ShowNotification {
    let written = encode_png(image)
        .map_err(|error| std::io::Error::other(error.to_string()))
        .and_then(|png| fs_err::write(path, png));
    match written {
        Ok(()) => {
            info!("saved the baked texture to {}", path.display());
            let message = translator.format(
                "avatar-debug-grab-baked-saved",
                &TransArgs::new().text("path", &path.display().to_string()),
            );
            ShowNotification::new("GenericAlert").arg("MESSAGE", message)
        }
        Err(error) => write_error(path, &error),
    }
}

/// The catalogue's notice for a file that could not be written.
fn write_error(path: &Path, error: &std::io::Error) -> ShowNotification {
    warn!(
        "could not save the baked texture to {}: {error}",
        path.display()
    );
    ShowNotification::new("GenericFileWriteError")
        .arg("FILE_NAME", path.display().to_string())
        .arg("ERROR_MESSAGE", error.to_string())
        .arg("ERROR_CODE", error.raw_os_error().unwrap_or(0).to_string())
}

#[cfg(test)]
mod tests {
    use super::{GrabbedBake, encode_png, textures_allow_grab};
    use crate::textures::IMG_DEFAULT_AVATAR;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::{DecodedTexture, DiscardLevel, Uuid};
    use std::collections::HashSet;

    /// A bake may be grabbed when every layer texture feeding it is a
    /// full-permission inventory item's; the default texture is no texture.
    #[test]
    fn a_grab_needs_every_layer_texture_full_perm() {
        let mine = Uuid::from_u128(1);
        let theirs = Uuid::from_u128(2);
        let full_perm = HashSet::from([mine]);
        assert!(textures_allow_grab(&[mine, IMG_DEFAULT_AVATAR], &full_perm));
        assert!(textures_allow_grab(&[], &full_perm));
        assert!(!textures_allow_grab(&[mine, theirs], &full_perm));
    }

    /// Each entry names the reference's menu parameter.
    #[test]
    fn the_tokens_are_the_reference_parameters() {
        let tokens: Vec<&str> = GrabbedBake::ALL.iter().map(|bake| bake.token()).collect();
        assert_eq!(tokens, ["iris", "head", "upper", "lower", "skirt"]);
    }

    /// A bake encodes as a PNG that decodes back to the same size.
    #[test]
    fn a_bake_encodes_as_png() -> Result<(), String> {
        let image = DecodedTexture::new(
            2,
            1,
            4,
            DiscardLevel::FULL,
            bytes::Bytes::from_static(&[1, 2, 3, 255, 4, 5, 6, 255]),
            None,
        );
        let png = encode_png(&image).map_err(|error| error.to_string())?;
        let decoded = image::load_from_memory(&png).map_err(|error| error.to_string())?;
        assert_eq!((decoded.width(), decoded.height()), (2, 1));
        Ok(())
    }
}
