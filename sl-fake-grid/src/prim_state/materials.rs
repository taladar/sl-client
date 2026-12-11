//! A face's materials as a script reads and writes them, against the
//! region's: the legacy material its `PRIM_NORMAL`, `PRIM_SPECULAR` and
//! `PRIM_ALPHA_MODE` state, and the PBR override its `PRIM_GLTF_*` state
//! ([`crate::object_materials`]). A script's write and a viewer's edit are the
//! same state, so each reads back what the other wrote.

use sl_lsl_runtime::vm::prim::{Face, GltfOverrides, Map, Specular};
use sl_material::{GltfAlphaMode, MaterialOverride, TextureOverride, TextureTransformOverride};
use sl_types::key::TextureKey;
use sl_types::lsl::Vector;
use sl_wire::LegacyMaterial;

use super::{NULL, byte_of, unit_of};

/// A texture key a script wrote, the nil id for one that is no key.
fn key_of(text: &str) -> uuid::Uuid {
    uuid::Uuid::parse_str(text).unwrap_or_default()
}

/// A map's placement as a vector the script reads, `z` zero.
const fn planar(x: f32, y: f32) -> Vector {
    Vector { x, y, z: 0.0 }
}

/// The legacy material `face` states, or `None` where it states the
/// defaults of a face with none: no normal map, no specular map at its
/// defaults, alpha blending with no cutoff — so a script writing a prim
/// gives no face a material it did not ask for.
pub(super) fn material_of(face: &Face) -> Option<LegacyMaterial> {
    if face.normal == Map::none()
        && face.specular == Specular::default()
        && face.alpha_mode == 1
        && face.mask_cutoff == 0
    {
        return None;
    }
    let normal = &face.normal;
    let specular = &face.specular;
    let byte = |value: i32| u8::try_from(value.clamp(0, 255)).unwrap_or(u8::MAX);
    Some(LegacyMaterial {
        normal_map: TextureKey::from(key_of(&normal.texture)),
        normal_offset: (normal.offsets.x, normal.offsets.y),
        normal_repeat: (normal.repeats.x, normal.repeats.y),
        normal_rotation: normal.rotation,
        specular_map: TextureKey::from(key_of(&specular.map.texture)),
        specular_offset: (specular.map.offsets.x, specular.map.offsets.y),
        specular_repeat: (specular.map.repeats.x, specular.map.repeats.y),
        specular_rotation: specular.map.rotation,
        specular_color: [
            byte_of(specular.color.x),
            byte_of(specular.color.y),
            byte_of(specular.color.z),
            u8::MAX,
        ],
        specular_exponent: byte(specular.glossiness),
        environment_intensity: byte(specular.environment),
        diffuse_alpha_mode: u8::try_from(face.alpha_mode.clamp(0, 3)).unwrap_or(1),
        alpha_mask_cutoff: byte(face.mask_cutoff),
    })
}

/// A map texture as a script reads it, `NULL_KEY` for none.
fn key_text(key: TextureKey) -> String {
    if key.uuid().is_nil() {
        NULL.to_owned()
    } else {
        key.uuid().to_string()
    }
}

/// Writes `material` into `face` as a script reads it.
pub(super) fn apply_material(face: &mut Face, material: &LegacyMaterial) {
    face.normal = Map {
        texture: key_text(material.normal_map),
        repeats: planar(material.normal_repeat.0, material.normal_repeat.1),
        offsets: planar(material.normal_offset.0, material.normal_offset.1),
        rotation: material.normal_rotation,
    };
    let [red, green, blue, _alpha] = material.specular_color;
    face.specular = Specular {
        map: Map {
            texture: key_text(material.specular_map),
            repeats: planar(material.specular_repeat.0, material.specular_repeat.1),
            offsets: planar(material.specular_offset.0, material.specular_offset.1),
            rotation: material.specular_rotation,
        },
        color: Vector {
            x: unit_of(red),
            y: unit_of(green),
            z: unit_of(blue),
        },
        glossiness: i32::from(material.specular_exponent),
        environment: i32::from(material.environment_intensity),
    };
    face.alpha_mode = i32::from(material.diffuse_alpha_mode);
    face.mask_cutoff = i32::from(material.alpha_mask_cutoff);
}

/// One texture slot of an override from a map a script wrote: the texture
/// where it names one, and the placement where it differs from the identity.
#[expect(
    clippy::float_cmp,
    reason = "a placement is overridden where it differs from the identity at all, as a \
              viewer's override is"
)]
fn slot_of(map: Option<&Map>) -> (Option<TextureOverride>, TextureTransformOverride) {
    let Some(map) = map else {
        return (None, TextureTransformOverride::default());
    };
    let key = key_of(&map.texture);
    let texture = (!key.is_nil()).then(|| TextureOverride::Set(TextureKey::from(key)));
    let offset = [map.offsets.x, map.offsets.y];
    let scale = [map.repeats.x, map.repeats.y];
    (
        texture,
        TextureTransformOverride {
            offset: (offset != [0.0, 0.0]).then_some(offset),
            scale: (scale != [1.0, 1.0]).then_some(scale),
            rotation: (map.rotation != 0.0).then_some(map.rotation),
        },
    )
}

/// The map a script reads for an override's texture slot, where the slot
/// overrides anything.
fn map_of(texture: Option<TextureOverride>, transform: &TextureTransformOverride) -> Option<Map> {
    if texture.is_none() && *transform == TextureTransformOverride::default() {
        return None;
    }
    let [offset_x, offset_y] = transform.offset.unwrap_or([0.0, 0.0]);
    let [scale_x, scale_y] = transform.scale.unwrap_or([1.0, 1.0]);
    Some(Map {
        texture: match texture {
            Some(TextureOverride::Set(key)) => key_text(key),
            Some(TextureOverride::Clear) | None => NULL.to_owned(),
        },
        repeats: planar(scale_x, scale_y),
        offsets: planar(offset_x, offset_y),
        rotation: transform.rotation.unwrap_or(0.0),
    })
}

/// The override a script's `PRIM_GLTF_*` state.
pub(super) fn override_of(gltf: &GltfOverrides) -> MaterialOverride {
    let maps = [
        gltf.base_color_map.as_ref(),
        gltf.normal_map.as_ref(),
        gltf.metallic_roughness_map.as_ref(),
        gltf.emissive_map.as_ref(),
    ];
    let mut over = MaterialOverride::default();
    for ((map, texture), transform) in maps
        .into_iter()
        .zip(over.textures.iter_mut())
        .zip(over.transforms.iter_mut())
    {
        (*texture, *transform) = slot_of(map);
    }
    if gltf.base_color.is_some() || gltf.base_alpha.is_some() {
        let color = gltf.base_color.clone().unwrap_or(Vector {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        });
        over.base_color = Some([color.x, color.y, color.z, gltf.base_alpha.unwrap_or(1.0)]);
    }
    over.alpha_mode = gltf.alpha_mode.map(|mode| match mode {
        1 => GltfAlphaMode::Blend,
        2 => GltfAlphaMode::Mask,
        _other => GltfAlphaMode::Opaque,
    });
    over.alpha_cutoff = gltf.alpha_cutoff;
    over.double_sided = gltf.double_sided;
    over.metallic_factor = gltf.metallic;
    over.roughness_factor = gltf.roughness;
    over.emissive_factor = gltf
        .emissive
        .as_ref()
        .map(|color| [color.x, color.y, color.z]);
    over
}

/// A script's `PRIM_GLTF_*` for an override.
pub(super) fn gltf_of(over: &MaterialOverride) -> GltfOverrides {
    let [base, normal, metallic, emissive] = over.textures;
    let [base_at, normal_at, metallic_at, emissive_at] = &over.transforms;
    GltfOverrides {
        base_color_map: map_of(base, base_at),
        base_color: over.base_color.map(|[x, y, z, _alpha]| Vector { x, y, z }),
        base_alpha: over.base_color.map(|[_x, _y, _z, alpha]| alpha),
        alpha_mode: over.alpha_mode.map(|mode| match mode {
            GltfAlphaMode::Opaque => 0,
            GltfAlphaMode::Blend => 1,
            GltfAlphaMode::Mask => 2,
        }),
        alpha_cutoff: over.alpha_cutoff,
        double_sided: over.double_sided,
        normal_map: map_of(normal, normal_at),
        metallic_roughness_map: map_of(metallic, metallic_at),
        metallic: over.metallic_factor,
        roughness: over.roughness_factor,
        emissive_map: map_of(emissive, emissive_at),
        emissive: over.emissive_factor.map(|[x, y, z]| Vector { x, y, z }),
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_material, gltf_of, material_of, override_of};
    use pretty_assertions::assert_eq;
    use sl_lsl_runtime::vm::prim::{Face, GltfOverrides, Map};
    use sl_types::lsl::Vector;

    /// A face's defaults are no material; a normal map is one, and reads
    /// back as written.
    #[test]
    fn a_scripted_material_reads_back() {
        assert_eq!(material_of(&Face::default()), None);
        let face = Face {
            normal: Map {
                texture: "89556747-24cb-43ed-920b-47caed15465f".to_owned(),
                repeats: Vector {
                    x: 2.0,
                    y: 3.0,
                    z: 0.0,
                },
                offsets: Vector {
                    x: 0.25,
                    y: -0.5,
                    z: 0.0,
                },
                rotation: 0.5,
            },
            alpha_mode: 2,
            mask_cutoff: 64,
            ..Face::default()
        };
        let material = material_of(&face);
        let mut read = Face::default();
        if let Some(material) = &material {
            apply_material(&mut read, material);
        }
        assert_eq!(material_of(&read), material);
        assert_eq!(read.normal, face.normal);
        assert_eq!((read.alpha_mode, read.mask_cutoff), (2, 64));
    }

    /// A script's override reads back as written.
    #[test]
    fn a_scripted_override_reads_back() {
        let gltf = GltfOverrides {
            base_color: Some(Vector {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            }),
            base_alpha: Some(1.0),
            roughness: Some(0.5),
            double_sided: Some(true),
            ..GltfOverrides::default()
        };
        let over = override_of(&gltf);
        assert_eq!(over.base_color, Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(gltf_of(&over), gltf);
        assert!(override_of(&GltfOverrides::default()).is_empty());
    }
}
