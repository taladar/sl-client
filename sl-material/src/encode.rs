//! Encode a [`MaterialOverride`] as the GLTF-JSON override document the
//! `ModifyMaterialParams` capability carries (`gltf_json`), mirroring the
//! reference viewer's `LLGLTFMaterial::asJSON` / `writeToModel`.
//!
//! The simulator stores the sent override and re-broadcasts it to viewers (as the
//! notation-LLSD [`parse_material_override`](crate::parse_material_override)
//! decodes); the JSON produced here is what the reference sends when a build-tool
//! user edits a PBR material's per-channel transform (or assigns / clears a map).
//! An override field is applied by the simulator only when it differs from the
//! GLTF default, so writing the full set of a material's overridden fields (and
//! omitting the untouched ones) reproduces the reference's delta semantics.

use serde_json::{Map, Value as JsonValue, json};
use uuid::Uuid;

use crate::overrides::{MaterialOverride, TextureOverride, TextureTransformOverride};
use crate::types::{GltfMaterial, GltfTexture};
use crate::{GltfAlphaMode, GltfTextureTransform};

/// The base-colour texture slot index.
const SLOT_BASE_COLOR: usize = 0;
/// The normal texture slot index.
const SLOT_NORMAL: usize = 1;
/// The metallic-roughness texture slot index.
const SLOT_METALLIC_ROUGHNESS: usize = 2;
/// The emissive texture slot index.
const SLOT_EMISSIVE: usize = 3;

/// The sentinel texture id a cleared-slot override carries (`0xffff…ffff`, the
/// reference's `GLTF_OVERRIDE_NULL_UUID`).
const NULL_TEXTURE_UUID: Uuid = Uuid::from_u128(u128::MAX);

/// The default UV offset a texture transform omits.
const DEFAULT_OFFSET: [f32; 2] = [0.0, 0.0];
/// The default UV scale a texture transform omits.
const DEFAULT_SCALE: [f32; 2] = [1.0, 1.0];

/// Encode `over` as a GLTF-2.0 material-override JSON document (the
/// `ModifyMaterialParams` `gltf_json` field). An empty override encodes to a bare
/// material — the reference's "clear all overrides" is instead an empty
/// `gltf_json` string, sent separately.
#[must_use]
#[expect(
    clippy::module_name_repetitions,
    reason = "the public API reads best as encode_override_gltf_json; the `encode` module groups \
              the crate's one serialiser"
)]
pub fn encode_override_gltf_json(over: &MaterialOverride) -> String {
    let mut images: Vec<JsonValue> = Vec::new();
    let mut textures: Vec<JsonValue> = Vec::new();
    let mut pbr = Map::new();
    let mut material = Map::new();

    if let Some(base_color) = over.base_color {
        let _prev = pbr.insert("baseColorFactor".to_owned(), json!(base_color));
    }
    if let Some(metallic) = over.metallic_factor {
        let _prev = pbr.insert("metallicFactor".to_owned(), json!(metallic));
    }
    if let Some(roughness) = over.roughness_factor {
        let _prev = pbr.insert("roughnessFactor".to_owned(), json!(roughness));
    }
    if let Some(info) = slot_texture_info(over, SLOT_BASE_COLOR, &mut images, &mut textures) {
        let _prev = pbr.insert("baseColorTexture".to_owned(), info);
    }
    if let Some(info) = slot_texture_info(over, SLOT_METALLIC_ROUGHNESS, &mut images, &mut textures)
    {
        let _prev = pbr.insert("metallicRoughnessTexture".to_owned(), info);
    }
    if let Some(info) = slot_texture_info(over, SLOT_NORMAL, &mut images, &mut textures) {
        let _prev = material.insert("normalTexture".to_owned(), info);
    }
    if let Some(info) = slot_texture_info(over, SLOT_EMISSIVE, &mut images, &mut textures) {
        let _prev = material.insert("emissiveTexture".to_owned(), info);
    }

    if !pbr.is_empty() {
        let _prev = material.insert("pbrMetallicRoughness".to_owned(), JsonValue::Object(pbr));
    }
    if let Some(emissive) = over.emissive_factor {
        let _prev = material.insert("emissiveFactor".to_owned(), json!(emissive));
    }
    if let Some(mode) = over.alpha_mode
        && let Some(name) = alpha_mode_name(mode)
    {
        let _prev = material.insert("alphaMode".to_owned(), json!(name));
    }
    if let Some(cutoff) = over.alpha_cutoff {
        let _prev = material.insert("alphaCutoff".to_owned(), json!(cutoff));
    }
    if let Some(double_sided) = over.double_sided {
        let _prev = material.insert("doubleSided".to_owned(), json!(double_sided));
    }

    let mut document = Map::new();
    let _prev = document.insert("asset".to_owned(), json!({ "version": "2.0" }));
    // GLTF forbids empty `images` / `textures` arrays, so only emit them when a
    // slot referenced one.
    if !images.is_empty() {
        let _prev = document.insert("images".to_owned(), JsonValue::Array(images));
    }
    if !textures.is_empty() {
        let _prev = document.insert("textures".to_owned(), JsonValue::Array(textures));
    }
    let _prev = document.insert("materials".to_owned(), json!([JsonValue::Object(material)]));

    serde_json::to_string(&JsonValue::Object(document)).unwrap_or_default()
}

/// Encode `over` as the notation-LLSD override document a region sends for one
/// face in a GLTF material-override `GenericStreamingMessage` (`od[i]`) — the
/// inverse of [`parse_material_override`](crate::parse_material_override), and
/// what the reference's `LLGLTFMaterial::getOverrideLLSD` writes.
///
/// Only the fields the override carries are written, under the shaved keys
/// in the order Second Life's map keeps them (`ac`, `am`, `bc`, `ds`, `ec`,
/// `mf`, `rf`, `tex`, `ti`): `{'bc':[r1,r0,r0,r1],'rf':r0.5}` for a base colour
/// and a roughness. A texture slot or a transform the override leaves is an
/// undefined entry (`!`) where a later slot is written. Reals are written as
/// the reference's stream writes them, to six significant digits; the
/// double-sided flag as `1` or `0`.
#[expect(
    clippy::module_name_repetitions,
    reason = "the public API reads best as encode_material_override, beside its sibling \
              encoders; the `encode` module groups the crate's serialisers"
)]
#[must_use]
pub fn encode_material_override(over: &MaterialOverride) -> Vec<u8> {
    let mut fields: Vec<(&str, String)> = Vec::new();
    if let Some(cutoff) = over.alpha_cutoff {
        fields.push(("ac", notation_real(cutoff)));
    }
    if let Some(mode) = over.alpha_mode {
        fields.push(("am", format!("i{}", alpha_mode_number(mode))));
    }
    if let Some(color) = over.base_color {
        fields.push(("bc", notation_reals(&color)));
    }
    if let Some(double_sided) = over.double_sided {
        fields.push(("ds", if double_sided { "1" } else { "0" }.to_owned()));
    }
    if let Some(color) = over.emissive_factor {
        fields.push(("ec", notation_reals(&color)));
    }
    if let Some(factor) = over.metallic_factor {
        fields.push(("mf", notation_real(factor)));
    }
    if let Some(factor) = over.roughness_factor {
        fields.push(("rf", notation_real(factor)));
    }
    let textures: Vec<Option<String>> = over
        .textures
        .iter()
        .map(|slot| {
            slot.map(|texture| match texture {
                TextureOverride::Set(key) => format!("u{}", key.uuid()),
                TextureOverride::Clear => format!("u{NULL_TEXTURE_UUID}"),
            })
        })
        .collect();
    if let Some(array) = notation_sparse_array(&textures) {
        fields.push(("tex", array));
    }
    let transforms: Vec<Option<String>> = over.transforms.iter().map(notation_transform).collect();
    if let Some(array) = notation_sparse_array(&transforms) {
        fields.push(("ti", array));
    }
    let body: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("'{key}':{value}"))
        .collect();
    format!("{{{}}}", body.join(",")).into_bytes()
}

/// One texture transform override as a notation map of the components it
/// carries (`o`, `r`, `s`, in the reference's key order), or `None` when it
/// carries none.
fn notation_transform(over: &TextureTransformOverride) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(offset) = over.offset {
        parts.push(format!("'o':{}", notation_reals(&offset)));
    }
    if let Some(rotation) = over.rotation {
        parts.push(format!("'r':{}", notation_real(rotation)));
    }
    if let Some(scale) = over.scale {
        parts.push(format!("'s':{}", notation_reals(&scale)));
    }
    (!parts.is_empty()).then(|| format!("{{{}}}", parts.join(",")))
}

/// A notation array of `entries` up to the last one written, a slot not
/// written before it an undefined `!` — the array the reference's
/// `data[key][i] = …` grows — or `None` when no entry is written.
fn notation_sparse_array(entries: &[Option<String>]) -> Option<String> {
    let last = entries.iter().rposition(Option::is_some)?;
    let written: Vec<&str> = entries
        .iter()
        .take(last.saturating_add(1))
        .map(|entry| entry.as_deref().unwrap_or("!"))
        .collect();
    Some(format!("[{}]", written.join(",")))
}

/// A notation array of reals.
fn notation_reals(values: &[f32]) -> String {
    let written: Vec<String> = values.iter().copied().map(notation_real).collect();
    format!("[{}]", written.join(","))
}

/// A notation real, written as the reference's stream writes a double: six
/// significant digits, trailing zeros dropped, in exponent form outside
/// `1e-5..1e6` (C's `%g`).
fn notation_real(value: f32) -> String {
    format!("r{}", general_six(f64::from(value)))
}

/// `value` as C's `%g` writes it at its default precision of six.
fn general_six(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    if !value.is_finite() {
        return if value.is_nan() {
            "nan".to_owned()
        } else if value.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    // The exponent `%e` would write at five decimals decides the form.
    let scientific = format!("{value:.5e}");
    let exponent: i32 = scientific
        .rsplit_once('e')
        .and_then(|(_mantissa, exponent)| exponent.parse().ok())
        .unwrap_or(0);
    if (-4..6).contains(&exponent) {
        let decimals = usize::try_from(5_i32.saturating_sub(exponent)).unwrap_or(0);
        trim_fraction(&format!("{value:.decimals$}"))
    } else {
        let (mantissa, _exponent) = scientific
            .rsplit_once('e')
            .unwrap_or((scientific.as_str(), "0"));
        let sign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{}e{sign}{:02}",
            trim_fraction(mantissa),
            exponent.unsigned_abs()
        )
    }
}

/// `text` with the trailing zeros of its fraction dropped, and the point too
/// where nothing is left after it.
fn trim_fraction(text: &str) -> String {
    if !text.contains('.') {
        return text.to_owned();
    }
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The reference's number for an alpha mode (`LLGLTFMaterial::AlphaMode`).
const fn alpha_mode_number(mode: GltfAlphaMode) -> i32 {
    match mode {
        GltfAlphaMode::Opaque => 0,
        GltfAlphaMode::Blend => 1,
        GltfAlphaMode::Mask => 2,
    }
}

/// Encode a full [`GltfMaterial`] as an `AT_MATERIAL` asset's bytes: the LLSD-XML
/// envelope `{ version, type: "GLTF 2.0", data: <full glTF-JSON> }` the reference
/// stores (and both grids' `LLSDSerialize` auto-detects). Used to save a
/// build-tool-edited material to inventory.
#[must_use]
#[expect(
    clippy::module_name_repetitions,
    reason = "the public API reads best as encode_material_asset; the `encode` module groups the \
              crate's serialisers"
)]
pub fn encode_material_asset(material: &GltfMaterial) -> Vec<u8> {
    let json = encode_override_gltf_json(&full_override_of(material));
    let escaped = xml_escape(&json);
    format!(
        "<llsd><map><key>version</key><string>1.1</string><key>type</key><string>GLTF 2.0</string>\
         <key>data</key><string>{escaped}</string></map></llsd>"
    )
    .into_bytes()
}

/// A [`MaterialOverride`] carrying every field of `material` (so
/// [`encode_override_gltf_json`] writes a complete material, not a delta).
fn full_override_of(material: &GltfMaterial) -> MaterialOverride {
    MaterialOverride {
        textures: [
            texture_set(material.base_color_texture),
            texture_set(material.normal_texture),
            texture_set(material.metallic_roughness_texture),
            texture_set(material.emissive_texture),
        ],
        transforms: [
            full_transform(material.base_color_texture),
            full_transform(material.normal_texture),
            full_transform(material.metallic_roughness_texture),
            full_transform(material.emissive_texture),
        ],
        base_color: Some(material.base_color),
        emissive_factor: Some(material.emissive_factor),
        metallic_factor: Some(material.metallic_factor),
        roughness_factor: Some(material.roughness_factor),
        alpha_mode: Some(material.alpha_mode),
        alpha_cutoff: Some(material.alpha_cutoff),
        double_sided: Some(material.double_sided),
    }
}

/// A texture-set override for a present slot (none clears nothing / leaves empty).
fn texture_set(texture: Option<GltfTexture>) -> Option<TextureOverride> {
    texture.map(|texture| TextureOverride::Set(texture.id))
}

/// A fully-specified transform override for a present textured slot.
fn full_transform(texture: Option<GltfTexture>) -> TextureTransformOverride {
    texture.map_or_else(TextureTransformOverride::default, |texture| {
        let GltfTextureTransform {
            offset,
            scale,
            rotation,
        } = texture.transform;
        TextureTransformOverride {
            offset: Some(offset),
            scale: Some(scale),
            rotation: Some(rotation),
        }
    })
}

/// Escape the five XML metacharacters in a string embedded in LLSD-XML.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Build the GLTF `textureInfo` for slot `slot`, appending its backing image +
/// texture to `images` / `textures`. Returns `None` when the slot has neither a
/// texture-id override nor a transform (nothing to write). The `KHR_texture_transform`
/// extension is written only when the slot carries a transform override, filling
/// each absent component with its GLTF default (the reference writes the whole
/// transform once any component is set).
fn slot_texture_info(
    over: &MaterialOverride,
    slot: usize,
    images: &mut Vec<JsonValue>,
    textures: &mut Vec<JsonValue>,
) -> Option<JsonValue> {
    let texture_override = over.textures.get(slot).copied().flatten();
    let transform_override = over
        .transforms
        .get(slot)
        .copied()
        .unwrap_or_else(TextureTransformOverride::default);
    let has_transform = !transform_is_empty(&transform_override);
    if texture_override.is_none() && !has_transform {
        return None;
    }

    let uuid = match texture_override {
        Some(TextureOverride::Set(key)) => key.uuid(),
        Some(TextureOverride::Clear) => NULL_TEXTURE_UUID,
        None => Uuid::nil(),
    };
    let image_index = images.len();
    images.push(json!({ "uri": uuid.to_string() }));
    let texture_index = textures.len();
    textures.push(json!({ "source": image_index }));

    let mut info = Map::new();
    let _prev = info.insert("index".to_owned(), json!(texture_index));
    if has_transform {
        let offset = transform_override.offset.unwrap_or(DEFAULT_OFFSET);
        let scale = transform_override.scale.unwrap_or(DEFAULT_SCALE);
        let rotation = transform_override.rotation.unwrap_or(0.0);
        let transform = json!({
            "offset": offset,
            "scale": scale,
            "rotation": rotation,
        });
        let _prev = info.insert(
            "extensions".to_owned(),
            json!({ "KHR_texture_transform": transform }),
        );
    }
    Some(JsonValue::Object(info))
}

/// Whether a transform override carries no component (so it need not be written).
const fn transform_is_empty(over: &TextureTransformOverride) -> bool {
    over.offset.is_none() && over.scale.is_none() && over.rotation.is_none()
}

/// The GLTF `alphaMode` name for a non-default (non-opaque) mode; `None` for
/// opaque (the GLTF default, which the reference omits).
const fn alpha_mode_name(mode: GltfAlphaMode) -> Option<&'static str> {
    match mode {
        GltfAlphaMode::Opaque => None,
        GltfAlphaMode::Mask => Some("MASK"),
        GltfAlphaMode::Blend => Some("BLEND"),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{encode_material_override, encode_override_gltf_json, general_six};
    use crate::decode::parse_override_gltf_json;
    use crate::overrides::{
        MaterialOverride, TextureOverride, TextureTransformOverride, parse_material_override,
    };
    use crate::types::GltfAlphaMode;
    use sl_types::key::TextureKey;
    use uuid::Uuid;

    /// An override of the base colour and the roughness.
    fn tint() -> MaterialOverride {
        MaterialOverride {
            base_color: Some([1.0, 0.0, 0.0, 1.0]),
            roughness_factor: Some(0.5),
            ..MaterialOverride::default()
        }
    }

    /// An override of every kind of field, the one the `materials` census
    /// sends.
    fn rich() -> MaterialOverride {
        let mut over = MaterialOverride {
            base_color: Some([0.5, 0.25, 1.0, 0.75]),
            emissive_factor: Some([0.5, 0.25, 0.0]),
            metallic_factor: Some(0.75),
            roughness_factor: Some(0.25),
            alpha_mode: Some(GltfAlphaMode::Mask),
            alpha_cutoff: Some(0.25),
            double_sided: Some(true),
            ..MaterialOverride::default()
        };
        if let Some(slot) = over.textures.first_mut() {
            *slot = Some(TextureOverride::Set(TextureKey::from(Uuid::from_u128(
                0x8955_6747_24cb_43ed_920b_47ca_ed15_465f,
            ))));
        }
        if let Some(slot) = over.transforms.first_mut() {
            *slot = TextureTransformOverride {
                offset: Some([0.25, 0.5]),
                scale: Some([2.0, 3.0]),
                rotation: Some(0.5),
            };
        }
        over
    }

    /// The documents are the ones aditi sent for the same overrides
    /// (`book/src/gridspec/materials.md`, `materials`, 2026-10-12).
    #[test]
    fn overrides_encode_as_second_life_sends_them() -> Result<(), String> {
        assert_eq!(
            String::from_utf8(encode_material_override(&tint())).map_err(|e| e.to_string())?,
            "{'bc':[r1,r0,r0,r1],'rf':r0.5}"
        );
        assert_eq!(
            String::from_utf8(encode_material_override(&rich())).map_err(|e| e.to_string())?,
            "{'ac':r0.25,'am':i2,'bc':[r0.5,r0.25,r1,r0.75],'ds':1,'ec':[r0.5,r0.25,r0],\
             'mf':r0.75,'rf':r0.25,'tex':[u89556747-24cb-43ed-920b-47caed15465f],\
             'ti':[{'o':[r0.25,r0.5],'r':r0.5,'s':[r2,r3]}]}"
        );
        assert_eq!(
            encode_material_override(&MaterialOverride::default()),
            b"{}".to_vec()
        );
        Ok(())
    }

    /// What the encoder writes, the viewer's decoder reads back as it was.
    #[test]
    fn encoded_overrides_decode_as_they_were() -> Result<(), String> {
        let mut sparse = MaterialOverride::default();
        if let Some(slot) = sparse.textures.get_mut(2) {
            *slot = Some(TextureOverride::Clear);
        }
        if let Some(slot) = sparse.transforms.get_mut(3) {
            slot.rotation = Some(1.5);
        }
        for over in [tint(), rich(), sparse] {
            let decoded = parse_material_override(&encode_material_override(&over))
                .map_err(|error| error.to_string())?;
            assert_eq!(decoded, over);
        }
        Ok(())
    }

    /// A viewer's GLTF document reads back as the override it was written
    /// from, and a bare material as an override of nothing.
    #[test]
    fn gltf_json_reads_back_as_the_override() -> Result<(), String> {
        for over in [tint(), rich(), MaterialOverride::default()] {
            let read = parse_override_gltf_json(&encode_override_gltf_json(&over))
                .map_err(|error| error.to_string())?;
            assert_eq!(read, over);
        }
        // A field stated at its default is no override of it.
        let stated = r#"{"materials":[{"pbrMetallicRoughness":{"metallicFactor":1.0,
            "roughnessFactor":0.25},"alphaMode":"OPAQUE","alphaCutoff":0.5}]}"#;
        assert_eq!(
            parse_override_gltf_json(stated).map_err(|error| error.to_string())?,
            MaterialOverride {
                roughness_factor: Some(0.25),
                ..MaterialOverride::default()
            }
        );
        assert!(matches!(
            parse_override_gltf_json("not gltf"),
            Err(crate::MaterialError::Json(_))
        ));
        assert_eq!(
            parse_override_gltf_json("{}").map_err(|error| error.to_string())?,
            MaterialOverride::default()
        );
        Ok(())
    }

    /// Reals are written as C's `%g` writes them.
    #[test]
    fn reals_are_written_six_significant_digits() {
        for (value, written) in [
            (0.0, "0"),
            (1.0, "1"),
            (0.25, "0.25"),
            (2.0, "2"),
            (0.1_f32.into(), "0.1"),
            (1.0 / 3.0, "0.333333"),
            (123_456.7, "123457"),
            (1_234_567.0, "1.23457e+06"),
            (0.000_012_5, "1.25e-05"),
            (-0.5, "-0.5"),
        ] {
            assert_eq!(general_six(value), written, "{value}");
        }
    }

    /// A base-colour transform override encodes a `KHR_texture_transform` on the
    /// base-colour texture info, and parses back as valid JSON.
    #[test]
    fn base_color_transform_encodes() -> Result<(), String> {
        let mut over = MaterialOverride::default();
        if let Some(slot) = over.transforms.get_mut(0) {
            *slot = TextureTransformOverride {
                offset: Some([0.25, 0.5]),
                scale: Some([2.0, 3.0]),
                rotation: Some(0.5),
            };
        }
        let json = encode_override_gltf_json(&over);
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        let base =
            "/materials/0/pbrMetallicRoughness/baseColorTexture/extensions/KHR_texture_transform";
        let transform = value.pointer(base).ok_or("no transform")?;
        assert_eq!(transform.pointer("/scale/0"), Some(&json!(2.0)));
        assert_eq!(transform.pointer("/scale/1"), Some(&json!(3.0)));
        assert_eq!(transform.pointer("/offset/0"), Some(&json!(0.25)));
        assert_eq!(value.pointer("/asset/version"), Some(&json!("2.0")));
        Ok(())
    }

    /// A scalar-only override omits the `images` / `textures` arrays.
    #[test]
    fn scalar_override_omits_textures() -> Result<(), String> {
        let over = MaterialOverride {
            metallic_factor: Some(0.75),
            ..MaterialOverride::default()
        };
        let json = encode_override_gltf_json(&over);
        let value: serde_json::Value =
            serde_json::from_str(&json).map_err(|error| error.to_string())?;
        assert!(value.get("images").is_none());
        assert_eq!(
            value.pointer("/materials/0/pbrMetallicRoughness/metallicFactor"),
            Some(&json!(0.75))
        );
        Ok(())
    }
}
