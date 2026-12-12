//! Materials on a prim's faces: the legacy materials `RenderMaterials` reads
//! and writes, and the PBR materials and overrides `ModifyMaterialParams`
//! writes, kept by the region.
//!
//! A **legacy material** is the region's by id ([`SceneFixtures::materials`]):
//! a `PUT` gives the material an id made from the material itself, so the same
//! material is the same id, and writes the id into the face's texture entry.
//! Everybody in the region is sent the prim again — in full, or, on Second
//! Life, in a terse update carrying the texture entry where every face it
//! changed already had a material. A set that changes nothing, another
//! avatar's set, and an `ObjectImage` stating a material id tell nobody and
//! change nothing.
//!
//! A **PBR material** is an asset the object's extra parameters name for a
//! face (`0x80`), and its **override** a set of fields kept per face
//! ([`FaceOverrides`], in the scene store), independent of the material under
//! it. After every change of the overrides one `GenericStreamingMessage`
//! (method `0x4175`) names every face of the prim that has one, to everybody
//! in the region the editor included, and the same message follows the prim
//! when a viewer is sent it on arrival or asks for it again
//! ([`send_overrides`]).
//!
//! Where the two live grids disagree — how a `PUT` and a body that does not
//! read are answered, whether a `GET` lists the region's materials, whether
//! the viewer's default material is kept, how an id is made, and PBR at all —
//! is the grid's ([`MaterialPolicy`](crate::imitates::MaterialPolicy)). Everything here was measured by the
//! `materials` conformance case on aditi and the local OpenSim (2026-10-12,
//! `book/src/gridspec/materials.md`). Not measured, and so answered by the
//! nearest measured rule: how Second Life makes an id (the fake grid's own
//! hash: the same material, the same id), whether an update refused part way
//! keeps the updates before it (kept, as each is taken on its own), and what
//! a script's material write tells (what a viewer's does).

use std::collections::BTreeMap;

use sl_material::{
    MaterialError, MaterialOverride, encode_material_override, parse_override_gltf_json,
};
use sl_proto::{
    GenericStreamingMessage, MaterialParamsAnswer, MaterialParamsFault, Object,
    RegionLocalObjectId, RenderMaterialRef, RenderMaterialsAnswer, RenderMaterialsCall, SimSession,
};
use sl_wire::{
    FaceMaterialPut, FaceMaterialTaken, GLTF_MATERIAL_OVERRIDE_METHOD, GltfMaterialOverride,
    LegacyMaterial, MaterialOverrideUpdate, Permissions, RenderMaterialEntry,
};

use crate::imitates::MaterialIds;
use crate::object_edits::GroupRights;
use crate::world::SceneFixtures;

/// The PBR overrides of one prim, by face. A face with no override has no
/// entry.
pub(crate) type FaceOverrides = BTreeMap<u8, MaterialOverride>;

/// What everybody in the region is to be told of a call taken.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Told {
    /// The prim, sent in full.
    Full(Object),
    /// The prim, in a terse update carrying its texture entry.
    Terse(Object),
    /// The overrides of a prim, in the `GenericStreamingMessage` naming
    /// them.
    Overrides {
        /// The prim.
        local_id: RegionLocalObjectId,
        /// The message's body.
        data: Vec<u8>,
    },
}

/// What the region does about one call on materials.
#[derive(Debug)]
pub(crate) struct Outcome<A> {
    /// What the capability answers.
    pub(crate) answer: A,
    /// What everybody in the region, the caller included, is told.
    pub(crate) told: Vec<Told>,
}

impl<A> Outcome<A> {
    /// An answer that changes nothing and tells nobody.
    const fn quiet(answer: A) -> Self {
        Self {
            answer,
            told: Vec::new(),
        }
    }
}

/// The fixed-point scale a material's placements travel at.
const FIXED_SCALE: f32 = 10_000.0;

/// A placement as the integer the wire carries it as.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a material placement is a small value whose fixed-point form fits an i32"
)]
fn fixed(value: f32) -> i32 {
    (value * FIXED_SCALE).round() as i32
}

/// A placement as OpenSim keeps it and writes it out again: read as
/// `0.0001f * raw` (`FaceMaterial(OSDMap)`) and written as
/// `(int)(10000f * value + 0.5f)` (`toLLSDxml`), in single precision, which
/// moves a negative placement one up.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "OpenSim's own casts, in its own order: an int to float and a float truncated to int"
)]
fn opensim_fixed(value: f32) -> i32 {
    let kept = 0.0001_f32 * (fixed(value) as f32);
    (10_000.0_f32 * kept + 0.5_f32) as i32
}

/// An integer as OpenSim's LLSD-XML writer writes it: `<integer />` for
/// zero.
fn xml_integer(value: i32) -> String {
    if value == 0 {
        "<integer />".to_owned()
    } else {
        format!("<integer>{value}</integer>")
    }
}

/// An id as OpenSim's LLSD-XML writer writes it: `<uuid />` for the nil id.
fn xml_uuid(value: uuid::Uuid) -> String {
    if value.is_nil() {
        "<uuid />".to_owned()
    } else {
        format!("<uuid>{value}</uuid>")
    }
}

/// The id OpenSim gives `material`: `FaceMaterial.genID`, the MD5 digest of
/// the material's `toLLSDxml` taken as the id's bytes. The specular alpha is
/// written as 255 whatever was sent.
fn opensim_id(material: &LegacyMaterial) -> uuid::Uuid {
    let (normal_x, normal_y) = material.normal_offset;
    let (normal_s, normal_t) = material.normal_repeat;
    let (specular_x, specular_y) = material.specular_offset;
    let (specular_s, specular_t) = material.specular_repeat;
    let [red, green, blue, _alpha] = material.specular_color;
    let mut xml = String::from("<llsd><map>");
    let mut field = |key: &str, value: String| {
        xml.push_str("<key>");
        xml.push_str(key);
        xml.push_str("</key>");
        xml.push_str(&value);
    };
    let placement = |value: f32| xml_integer(opensim_fixed(value));
    field("NormMap", xml_uuid(material.normal_map.uuid()));
    field("NormOffsetX", placement(normal_x));
    field("NormOffsetY", placement(normal_y));
    field("NormRepeatX", placement(normal_s));
    field("NormRepeatY", placement(normal_t));
    field("NormRotation", placement(material.normal_rotation));
    field("SpecMap", xml_uuid(material.specular_map.uuid()));
    field("SpecOffsetX", placement(specular_x));
    field("SpecOffsetY", placement(specular_y));
    field("SpecRepeatX", placement(specular_s));
    field("SpecRepeatY", placement(specular_t));
    field("SpecRotation", placement(material.specular_rotation));
    field(
        "SpecColor",
        format!(
            "<array>{}{}{}{}</array>",
            xml_integer(i32::from(red)),
            xml_integer(i32::from(green)),
            xml_integer(i32::from(blue)),
            xml_integer(255)
        ),
    );
    field(
        "SpecExp",
        xml_integer(i32::from(material.specular_exponent)),
    );
    field(
        "EnvIntensity",
        xml_integer(i32::from(material.environment_intensity)),
    );
    field(
        "DiffuseAlphaMode",
        xml_integer(i32::from(material.diffuse_alpha_mode)),
    );
    field(
        "AlphaMaskCutoff",
        xml_integer(i32::from(material.alpha_mask_cutoff)),
    );
    xml.push_str("</map></llsd>");
    uuid::Uuid::from_bytes(md5::compute(xml.as_bytes()).0)
}

/// The fake grid's own id for `material`, standing in for Second Life's,
/// which is not known: an MD5 digest over every field as the wire carries
/// it, so the same material is the same id and no two materials the wire can
/// tell apart share one.
fn own_id(material: &LegacyMaterial) -> uuid::Uuid {
    let placements = [
        material.normal_offset.0,
        material.normal_offset.1,
        material.normal_repeat.0,
        material.normal_repeat.1,
        material.normal_rotation,
        material.specular_offset.0,
        material.specular_offset.1,
        material.specular_repeat.0,
        material.specular_repeat.1,
        material.specular_rotation,
    ]
    .map(fixed);
    let text = format!(
        "sl-fake-grid legacy material {} {} {placements:?} {:?} {} {} {} {}",
        material.normal_map.uuid(),
        material.specular_map.uuid(),
        material.specular_color,
        material.specular_exponent,
        material.environment_intensity,
        material.diffuse_alpha_mode,
        material.alpha_mask_cutoff
    );
    uuid::Uuid::from_bytes(md5::compute(text.as_bytes()).0)
}

/// Whether `material` says nothing: alpha blending with neither map, the
/// viewer's default — what OpenSim keeps as no material.
const fn blank(material: &LegacyMaterial) -> bool {
    material.diffuse_alpha_mode == 1
        && material.normal_map.uuid().is_nil()
        && material.specular_map.uuid().is_nil()
}

/// The id a face given `material` is to state, the material kept under it in
/// `world` — or `None` for no material: a clear, or a material the grid does
/// not keep.
pub(crate) fn keep(
    world: &mut SceneFixtures,
    material: Option<&LegacyMaterial>,
) -> Option<uuid::Uuid> {
    let material = material?;
    let policy = world.material;
    if !policy.keeps_blank && blank(material) {
        return None;
    }
    let id = match policy.ids {
        MaterialIds::Own => own_id(material),
        MaterialIds::OpenSimGenId => opensim_id(material),
    };
    let _kept = world.materials.insert(id, material.clone());
    Some(id)
}

/// The material id face `face` of `object` states, where it has one.
fn face_material(object: &Object, face: usize) -> Option<uuid::Uuid> {
    sl_proto::decode_texture_entry(&object.texture_entry, face.saturating_add(1))
        .faces
        .get(face)
        .and_then(|face| face.material_id)
        .filter(|id| !id.is_nil())
}

/// The prim's material ids a face at a time, `sides` faces.
pub(crate) fn face_materials(object: &Object, sides: usize) -> Vec<Option<uuid::Uuid>> {
    sl_proto::decode_texture_entry(&object.texture_entry, sides)
        .faces
        .iter()
        .map(|face| face.material_id.filter(|id| !id.is_nil()))
        .collect()
}

/// `texture_entry` with each face's material id `materials` states — what a
/// region keeps of a texture entry a viewer sends, the material ids being the
/// region's to give.
pub(crate) fn with_materials(
    entry: &sl_proto::TextureEntry,
    materials: &[Option<uuid::Uuid>],
) -> sl_proto::TextureEntry {
    let mut entry = entry.clone();
    for (index, face) in entry.faces.iter_mut().enumerate() {
        face.material_id = materials.get(index).copied().flatten();
    }
    entry
}

/// Answers one call on `RenderMaterials` from the session whose agent
/// `rights` names, changing the region's materials as the grid would.
pub(crate) fn answer_render_materials(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    call: &RenderMaterialsCall,
) -> Outcome<RenderMaterialsAnswer> {
    let policy = world.material;
    let unreadable = || {
        Outcome::quiet(if policy.unreadable_refused {
            RenderMaterialsAnswer::Status(400)
        } else {
            RenderMaterialsAnswer::Status(200)
        })
    };
    match call {
        RenderMaterialsCall::ListAll => {
            Outcome::quiet(RenderMaterialsAnswer::Materials(if policy.get_lists_all {
                world
                    .materials
                    .iter()
                    .map(|(id, material)| RenderMaterialEntry {
                        material_id: *id,
                        material: material.clone(),
                    })
                    .collect()
            } else {
                Vec::new()
            }))
        }
        RenderMaterialsCall::Read(Ok(ids)) => Outcome::quiet(RenderMaterialsAnswer::Materials(
            ids.iter()
                .filter_map(|id| {
                    world.materials.get(id).map(|material| RenderMaterialEntry {
                        material_id: *id,
                        material: material.clone(),
                    })
                })
                .collect(),
        )),
        RenderMaterialsCall::Read(Err(_unreadable))
        | RenderMaterialsCall::Set(Err(_unreadable)) => unreadable(),
        RenderMaterialsCall::Set(Ok(puts)) => set(world, rights, puts),
    }
}

/// What a `PUT` did to one prim.
#[derive(Debug, Default)]
struct Touched {
    /// Whether a face's material changed.
    changed: bool,
    /// Whether every face that changed had a material before and has one
    /// now.
    replaced_only: bool,
    /// Whether the grid sends the prim all the same.
    told_anyway: bool,
}

/// Answers a `PUT` of materials on faces.
fn set(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    puts: &[FaceMaterialPut],
) -> Outcome<RenderMaterialsAnswer> {
    let policy = world.material;
    if puts.is_empty() && policy.empty_put_refused {
        return Outcome::quiet(RenderMaterialsAnswer::Status(400));
    }
    let mut taken = Vec::new();
    let mut touched: BTreeMap<RegionLocalObjectId, Touched> = BTreeMap::new();
    for put in puts {
        let local_id = RegionLocalObjectId(put.local_id);
        let Some(object) = world.object_by_local_id(local_id) else {
            continue;
        };
        if !crate::object_rights::may(world, local_id, rights, Permissions::MODIFY) {
            continue;
        }
        let face = usize::from(put.face);
        let sides = crate::prim_state::sides(&object);
        if face >= sides {
            if policy.missing_face_told {
                touched.entry(local_id).or_default().told_anyway = true;
            }
            continue;
        }
        let id = keep(world, put.material.as_ref());
        taken.push(FaceMaterialTaken {
            local_id: put.local_id,
            face: put.face,
            material_id: id.unwrap_or_default(),
        });
        let before = face_material(&object, face);
        if before == id {
            continue;
        }
        let Some(mut stored) = world.object_mut(local_id) else {
            continue;
        };
        let mut entry = sl_proto::decode_texture_entry(&stored.texture_entry, sides);
        if let Some(slot) = entry.faces.get_mut(face) {
            slot.material_id = id;
        }
        stored.texture_entry = sl_proto::encode_texture_entry(&entry);
        let record = touched.entry(local_id).or_insert_with(|| Touched {
            replaced_only: true,
            ..Touched::default()
        });
        if !record.changed {
            record.replaced_only = true;
        }
        record.changed = true;
        record.replaced_only &= before.is_some() && id.is_some();
    }
    let told = touched
        .into_iter()
        .filter(|(_local_id, record)| record.changed || record.told_anyway)
        .filter_map(|(local_id, record)| {
            let object = world.object_by_local_id(local_id)?;
            Some(
                if record.changed && record.replaced_only && policy.replacement_terse {
                    Told::Terse(object)
                } else {
                    Told::Full(object)
                },
            )
        })
        .collect();
    Outcome {
        answer: if policy.put_lists_taken {
            RenderMaterialsAnswer::Taken(taken)
        } else {
            RenderMaterialsAnswer::Materials(Vec::new())
        },
        told,
    }
}

/// A refusal of a `ModifyMaterialParams` update, in Second Life's words.
fn refused(status: u16, message: impl Into<String>) -> MaterialParamsAnswer {
    MaterialParamsAnswer::Result {
        status,
        success: false,
        message: message.into(),
    }
}

/// What a JSON parse error reads as on Second Life, whose GLTF loader parses
/// with nlohmann's JSON: `[json.exception.parse_error.101] parse error at
/// line L, column C: syntax error while parsing value - invalid literal; last
/// read: 'no'` for `not gltf`. The position is serde's, which agrees with
/// nlohmann's for a literal it cannot read; the text "last read" is the token
/// up to that position.
fn gltf_parse_error(json: &str, error: &MaterialError) -> String {
    let MaterialError::Json(inner) = error else {
        return error.to_string();
    };
    let (line, column) = (inner.line(), inner.column());
    let text: Vec<char> = json
        .lines()
        .nth(line.saturating_sub(1))
        .unwrap_or_default()
        .chars()
        .take(column)
        .collect();
    let start = text
        .iter()
        .rposition(|character| character.is_whitespace() || "{}[],:".contains(*character))
        .map_or(0, |index| index.saturating_add(1));
    let last_read: String = text.get(start..).unwrap_or_default().iter().collect();
    let said = inner.to_string();
    let reason = said
        .rsplit_once(" at line ")
        .map_or(said.as_str(), |(reason, _position)| reason);
    let kind = if reason.starts_with("expected ident") || reason.starts_with("expected value") {
        "syntax error while parsing value - invalid literal".to_owned()
    } else if reason.starts_with("EOF while parsing") {
        "syntax error while parsing value - unexpected end of input".to_owned()
    } else {
        format!("syntax error - {reason}")
    };
    format!(
        "Warnings/errors parsing GLTF JSON:  / [json.exception.parse_error.101] parse error at \
         line {line}, column {column}: {kind}; last read: '{last_read}'"
    )
}

/// What a `ModifyMaterialParams` call changed of one prim.
#[derive(Debug, Default)]
struct Changed {
    /// The asset a face names changed.
    material: bool,
    /// A face's override changed.
    overrides: bool,
}

/// Answers one `ModifyMaterialParams` call from the session whose agent
/// `rights` names: each update in turn, until the first the grid refuses.
pub(crate) fn answer_material_params(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    call: &Result<Vec<MaterialOverrideUpdate>, MaterialParamsFault>,
) -> Outcome<MaterialParamsAnswer> {
    let updates = match call {
        Ok(updates) => updates,
        Err(MaterialParamsFault::NotPost) => {
            return Outcome::quiet(MaterialParamsAnswer::Status(405));
        }
        Err(MaterialParamsFault::NoObjectId) => {
            return Outcome::quiet(refused(
                400,
                "missing or invalid required parameter object_id",
            ));
        }
    };
    let mut changed: BTreeMap<RegionLocalObjectId, Changed> = BTreeMap::new();
    let mut answer = MaterialParamsAnswer::Result {
        status: 200,
        success: true,
        message: String::new(),
    };
    for update in updates {
        match apply(world, rights, update) {
            Ok(Some((local_id, done))) => {
                let record = changed.entry(local_id).or_default();
                record.material |= done.material;
                record.overrides |= done.overrides;
            }
            Ok(None) => {}
            Err(refusal) => {
                answer = refusal;
                break;
            }
        }
    }
    let mut told = Vec::new();
    for (local_id, record) in changed {
        if record.material
            && let Some(object) = world.object_by_local_id(local_id)
        {
            told.push(Told::Full(object));
        }
        if record.overrides {
            told.push(Told::Overrides {
                local_id,
                data: overrides_message(world, local_id),
            });
        }
    }
    Outcome { answer, told }
}

/// Applies one update, answering what it changed of which prim, or why the
/// grid refuses it.
fn apply(
    world: &mut SceneFixtures,
    rights: &GroupRights<'_>,
    update: &MaterialOverrideUpdate,
) -> Result<Option<(RegionLocalObjectId, Changed)>, MaterialParamsAnswer> {
    let Some(local_id) = world.local_id_of(update.object_id) else {
        return Err(refused(404, "failed to find task"));
    };
    let Some(object) = world.object_by_local_id(local_id) else {
        return Err(refused(404, "failed to find task"));
    };
    if !crate::object_rights::may(world, local_id, rights, Permissions::MODIFY) {
        return Err(refused(403, "permission denied"));
    }
    let sides = crate::prim_state::sides(&object);
    let faces: Vec<u8> = if update.side == -1 {
        (0..sides)
            .filter_map(|face| u8::try_from(face).ok())
            .collect()
    } else {
        match u8::try_from(update.side) {
            Ok(face) if usize::from(face) < sides => vec![face],
            _other => return Err(refused(404, format!("Invalid side: {}", update.side))),
        }
    };
    let over = match update.gltf_json.as_deref() {
        None => None,
        Some("") => Some(MaterialOverride::default()),
        Some(json) => Some(
            parse_override_gltf_json(json)
                .map_err(|error| refused(400, gltf_parse_error(json, &error)))?,
        ),
    };
    let mut done = Changed::default();
    if let Some(asset) = update.asset_id {
        done.material = set_assets(world, local_id, &faces, asset);
    }
    if let Some(over) = over {
        let mut overrides = world
            .objects
            .overrides(local_id)
            .cloned()
            .unwrap_or_default();
        let before = overrides.clone();
        for face in &faces {
            if over.is_empty() {
                let _gone = overrides.remove(face);
            } else {
                let _was = overrides.insert(*face, over);
            }
        }
        if overrides != before {
            world.objects.set_overrides(local_id, overrides);
            done.overrides = true;
        }
    }
    Ok(Some((local_id, done)))
}

/// Names `asset` as the PBR material of each of `faces` of `local_id`, the
/// nil id taking it away, and answers whether that changed anything.
fn set_assets(
    world: &mut SceneFixtures,
    local_id: RegionLocalObjectId,
    faces: &[u8],
    asset: uuid::Uuid,
) -> bool {
    let Some(object) = world.object_by_local_id(local_id) else {
        return false;
    };
    let mut named: BTreeMap<u8, uuid::Uuid> = object
        .extra
        .render_material
        .iter()
        .map(|entry| (entry.face, entry.material_id))
        .collect();
    let before = named.clone();
    for face in faces {
        if asset.is_nil() {
            let _gone = named.remove(face);
        } else {
            let _was = named.insert(*face, asset);
        }
    }
    if named == before {
        return false;
    }
    let Some(mut stored) = world.object_mut(local_id) else {
        return false;
    };
    stored.extra.render_material = named
        .into_iter()
        .map(|(face, material_id)| RenderMaterialRef { face, material_id })
        .collect();
    stored.extra_params = sl_proto::encode_extra_params(&stored.extra);
    true
}

/// The body of the `GenericStreamingMessage` naming every override of
/// `local_id`, an empty `te` where none is left.
pub(crate) fn overrides_message(world: &SceneFixtures, local_id: RegionLocalObjectId) -> Vec<u8> {
    let overrides = world.objects.overrides(local_id);
    let (faces, documents) = overrides
        .into_iter()
        .flatten()
        .map(|(face, over)| (*face, encode_material_override(over)))
        .unzip();
    sl_wire::build_gltf_material_override(&GltfMaterialOverride {
        local_id,
        faces,
        overrides: documents,
    })
}

/// Sends `sim` the override message of each of `objects` that has an
/// override, as Second Life follows a prim it sends in full on arrival and on
/// `RequestMultipleObjects`.
pub(crate) fn send_overrides<'a>(
    world: &SceneFixtures,
    sim: &mut SimSession,
    objects: impl IntoIterator<Item = &'a Object>,
    now: std::time::Instant,
) {
    if !world.material.overrides {
        return;
    }
    for object in objects {
        if world.objects.overrides(object.local_id).is_none() {
            continue;
        }
        send_overrides_message(sim, overrides_message(world, object.local_id), now);
    }
}

/// Sends `sim` one override message with the body `data`.
pub(crate) fn send_overrides_message(sim: &mut SimSession, data: Vec<u8>, now: std::time::Instant) {
    if let Err(error) = sim.send_generic_streaming_message(
        &GenericStreamingMessage {
            method: GLTF_MATERIAL_OVERRIDE_METHOD,
            data,
        },
        now,
    ) {
        tracing::warn!("sending material overrides failed: {error}");
    }
}

/// The overrides a script's write leaves on the prim `local_id`, a face at a
/// time, and whether they differ from what the region keeps: the caller
/// tells everybody where they do.
pub(crate) fn write_scripted_overrides(
    world: &mut SceneFixtures,
    local_id: RegionLocalObjectId,
    overrides: FaceOverrides,
) -> bool {
    if !world.material.overrides {
        return false;
    }
    let before = world
        .objects
        .overrides(local_id)
        .cloned()
        .unwrap_or_default();
    if before == overrides {
        return false;
    }
    world.objects.set_overrides(local_id, overrides);
    true
}

#[cfg(test)]
mod tests {
    use super::{
        Told, answer_material_params, answer_render_materials, gltf_parse_error, opensim_id,
        overrides_message, own_id,
    };
    use crate::imitates::ImitatedGrid;
    use crate::object_edits::GroupRights;
    use crate::world::SceneFixtures;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_proto::{
        MaterialParamsAnswer, MaterialParamsFault, Object, RegionLocalObjectId,
        RenderMaterialsAnswer, RenderMaterialsCall, RenderMaterialsUnreadable,
    };
    use sl_types::key::{AgentKey, ObjectKey, TextureKey};
    use sl_types::lsl::Vector;
    use sl_wire::{FaceMaterialPut, FaceMaterialTaken, LegacyMaterial, MaterialOverrideUpdate};

    /// The census's material with something in every field (`shiny`).
    fn shiny() -> LegacyMaterial {
        LegacyMaterial {
            normal_map: TextureKey::from(uuid::Uuid::from_u128(
                0x8955_6747_24cb_43ed_920b_47ca_ed15_465f,
            )),
            normal_offset: (0.25, -0.25),
            normal_repeat: (2.0, 3.0),
            normal_rotation: 0.5,
            specular_map: TextureKey::from(uuid::Uuid::from_u128(
                0x5748_decc_f629_461c_9a36_a35a_221f_e21f,
            )),
            specular_offset: (0.125, 0.5),
            specular_repeat: (4.0, 0.5),
            specular_rotation: -0.25,
            specular_color: [10, 20, 30, 255],
            specular_exponent: 77,
            environment_intensity: 33,
            diffuse_alpha_mode: 2,
            alpha_mask_cutoff: 128,
        }
    }

    /// The reference viewer's default material (`plain`).
    fn plain() -> LegacyMaterial {
        LegacyMaterial {
            normal_map: TextureKey::from(uuid::Uuid::nil()),
            normal_offset: (0.0, 0.0),
            normal_repeat: (1.0, 1.0),
            normal_rotation: 0.0,
            specular_map: TextureKey::from(uuid::Uuid::nil()),
            specular_offset: (0.0, 0.0),
            specular_repeat: (1.0, 1.0),
            specular_rotation: 0.0,
            specular_color: [255, 255, 255, 255],
            specular_exponent: 51,
            environment_intensity: 0,
            diffuse_alpha_mode: 1,
            alpha_mask_cutoff: 0,
        }
    }

    /// The ids are OpenSim's own for the same materials, as Mono running
    /// OpenSim's `FaceMaterial.genID` made them: the measured id of the
    /// census's material, the default and a mask, and a material of odd
    /// fractions that pins the single-precision rounding, a negative
    /// placement moving one up.
    #[test]
    fn opensim_ids_are_opensims() {
        assert_eq!(
            opensim_id(&shiny()).to_string(),
            "2516b40d-5fa0-e456-5321-ac92185cf727"
        );
        assert_eq!(
            opensim_id(&plain()).to_string(),
            "13eae7f0-6c69-03a4-d04d-e764adcac0a7"
        );
        let matte = LegacyMaterial {
            specular_exponent: 10,
            diffuse_alpha_mode: 2,
            alpha_mask_cutoff: 64,
            ..plain()
        };
        assert_eq!(
            opensim_id(&matte).to_string(),
            "8c7d8d60-ad15-f16b-e859-e75996e5fb97"
        );
        let odd = LegacyMaterial {
            normal_map: shiny().normal_map,
            normal_offset: (0.0001, -0.0001),
            normal_repeat: (0.3333, -0.6667),
            // Raw 31415, which the lint takes for an approximation of pi.
            normal_rotation: f32::from(31_415_u16) / 10_000.0,
            specular_map: TextureKey::from(uuid::Uuid::nil()),
            specular_offset: (-0.9999, 0.9999),
            specular_repeat: (0.0001, -0.0001),
            specular_rotation: -f32::from(31_415_u16) / 10_000.0,
            specular_color: [0, 1, 254, 7],
            specular_exponent: 0,
            environment_intensity: 255,
            diffuse_alpha_mode: 0,
            alpha_mask_cutoff: 255,
        };
        assert_eq!(
            opensim_id(&odd).to_string(),
            "65f5fe49-9074-a8b2-892c-da1d62991a5c"
        );
    }

    /// The fake grid's own ids: the same material, the same id; another,
    /// another; and none of OpenSim's.
    #[test]
    fn own_ids_follow_the_material() {
        assert_eq!(own_id(&shiny()), own_id(&shiny()));
        assert_ne!(own_id(&shiny()), own_id(&plain()));
        assert_ne!(own_id(&shiny()), opensim_id(&shiny()));
    }

    /// The cube's owner.
    const OWNER: u128 = 0x1;

    /// An avatar who owns nothing in the region.
    const STRANGER: u128 = 0x2;

    /// The cube's id.
    fn cube_id() -> ObjectKey {
        ObjectKey::from(uuid::Uuid::from_u128(0x10))
    }

    /// A cube nobody gave a material.
    fn cube() -> Object {
        let origin = Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        crate::world::box_prim(
            RegionLocalObjectId(1),
            cube_id(),
            AgentKey::from(uuid::Uuid::from_u128(OWNER)),
            origin.clone(),
            origin,
        )
    }

    /// A region holding the cube alone, run as `grid` runs materials.
    fn world(grid: ImitatedGrid) -> SceneFixtures {
        let mut world = SceneFixtures::new();
        world.material = grid.material_policy();
        world.objects.push(cube());
        world
    }

    /// Runs `body` with the rights of the avatar `agent`, a member of no
    /// group.
    fn as_agent<R>(agent: u128, body: impl FnOnce(&GroupRights<'_>) -> R) -> R {
        let groups = crate::groups::AgentGroups::default();
        let policy = ImitatedGrid::SecondLife.groups_policy();
        let rights = GroupRights {
            agent: AgentKey::from(uuid::Uuid::from_u128(agent)),
            groups: &groups,
            policy: &policy,
            estate_manager: false,
            god: false,
        };
        body(&rights)
    }

    /// A `PUT` of `material` on the cube's face `face`.
    fn put(face: u8, material: Option<LegacyMaterial>) -> RenderMaterialsCall {
        RenderMaterialsCall::Set(Ok(vec![FaceMaterialPut {
            local_id: 1,
            face,
            material,
        }]))
    }

    /// The material ids of the cube's six faces.
    fn ids(world: &SceneFixtures) -> Vec<Option<uuid::Uuid>> {
        world
            .object_by_local_id(RegionLocalObjectId(1))
            .map(|object| super::face_materials(&object, 6))
            .unwrap_or_default()
    }

    /// What one call is told as, a word for each message: `full`, `terse`
    /// or `overrides`.
    fn forms(told: &[Told]) -> String {
        told.iter()
            .map(|told| match told {
                Told::Full(_object) => "full",
                Told::Terse(_object) => "terse",
                Told::Overrides { .. } => "overrides",
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Second Life: a `PUT` answers each face taken, writes the id and sends
    /// the prim in full; the same again tells nobody but is still answered;
    /// another material on the face goes terse; a clear goes in full; the
    /// default material is kept; a stranger's set changes nothing.
    #[test]
    fn a_put_on_second_life() {
        let mut world = world(ImitatedGrid::SecondLife);
        let first = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(0, Some(shiny())))
        });
        let id = super::own_id(&shiny());
        assert_eq!(
            first.answer,
            RenderMaterialsAnswer::Taken(vec![FaceMaterialTaken {
                local_id: 1,
                face: 0,
                material_id: id,
            }])
        );
        assert_eq!(forms(&first.told), "full");
        assert_eq!(ids(&world).first().copied().flatten(), Some(id));
        let again = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(0, Some(shiny())))
        });
        assert!(
            matches!(again.answer, RenderMaterialsAnswer::Taken(ref taken) if taken.len() == 1)
        );
        assert_eq!(forms(&again.told), "");
        let other = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(0, Some(plain())))
        });
        assert_eq!(forms(&other.told), "terse");
        assert_eq!(
            ids(&world).first().copied().flatten(),
            Some(super::own_id(&plain()))
        );
        let cleared = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(0, None))
        });
        assert_eq!(forms(&cleared.told), "full");
        assert_eq!(ids(&world).first().copied().flatten(), None);
        let stranger = as_agent(STRANGER, |rights| {
            answer_render_materials(&mut world, rights, &put(0, Some(shiny())))
        });
        assert_eq!(stranger.answer, RenderMaterialsAnswer::Taken(Vec::new()));
        assert_eq!(forms(&stranger.told), "");
        let missing = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(9, Some(shiny())))
        });
        assert_eq!(forms(&missing.told), "");
        let none = as_agent(OWNER, |rights| {
            answer_render_materials(
                &mut world,
                rights,
                &RenderMaterialsCall::Set(Ok(Vec::new())),
            )
        });
        assert_eq!(none.answer, RenderMaterialsAnswer::Status(400));
    }

    /// OpenSim: a `PUT` is answered with an empty array, a replacement goes
    /// in full, the default material is no material, a missing face sends
    /// the prim all the same, and a `GET` lists nothing.
    #[test]
    fn a_put_on_opensim() {
        let mut world = world(ImitatedGrid::OpenSim);
        let first = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(0, Some(shiny())))
        });
        assert_eq!(first.answer, RenderMaterialsAnswer::Materials(Vec::new()));
        assert_eq!(forms(&first.told), "full");
        assert_eq!(
            ids(&world)
                .first()
                .copied()
                .flatten()
                .map(|id| id.to_string()),
            Some("2516b40d-5fa0-e456-5321-ac92185cf727".to_owned())
        );
        let blank = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(1, Some(plain())))
        });
        assert_eq!(forms(&blank.told), "");
        assert_eq!(ids(&world).get(1).copied().flatten(), None);
        let replaced = as_agent(OWNER, |rights| {
            let matte = LegacyMaterial {
                diffuse_alpha_mode: 2,
                ..plain()
            };
            answer_render_materials(&mut world, rights, &put(0, Some(matte)))
        });
        assert_eq!(forms(&replaced.told), "full");
        let missing = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &put(9, Some(shiny())))
        });
        assert_eq!(forms(&missing.told), "full");
        let listed = as_agent(OWNER, |rights| {
            answer_render_materials(&mut world, rights, &RenderMaterialsCall::ListAll)
        });
        assert_eq!(listed.answer, RenderMaterialsAnswer::Materials(Vec::new()));
        let unreadable = as_agent(OWNER, |rights| {
            answer_render_materials(
                &mut world,
                rights,
                &RenderMaterialsCall::Read(Err(RenderMaterialsUnreadable)),
            )
        });
        assert_eq!(unreadable.answer, RenderMaterialsAnswer::Status(200));
    }

    /// A read answers each id the region made, twice where asked twice, and
    /// none for an id it did not.
    #[test]
    fn a_read_answers_the_regions_materials() {
        let mut world = world(ImitatedGrid::SecondLife);
        let id = super::keep(&mut world, Some(&shiny())).unwrap_or_default();
        let read = as_agent(STRANGER, |rights| {
            answer_render_materials(
                &mut world,
                rights,
                &RenderMaterialsCall::Read(Ok(vec![id, id, uuid::Uuid::from_u128(0xdead)])),
            )
        });
        let entries = match read.answer {
            RenderMaterialsAnswer::Materials(entries) => entries,
            _other => Vec::new(),
        };
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry.material == shiny()));
    }

    /// One `ModifyMaterialParams` update of the cube.
    fn update(
        side: i32,
        gltf_json: Option<&str>,
        asset_id: Option<u128>,
    ) -> MaterialOverrideUpdate {
        MaterialOverrideUpdate {
            object_id: cube_id(),
            side,
            gltf_json: gltf_json.map(str::to_owned),
            asset_id: asset_id.map(uuid::Uuid::from_u128),
        }
    }

    /// The overrides message of the cube, as text.
    fn message(world: &SceneFixtures) -> String {
        String::from_utf8(overrides_message(world, RegionLocalObjectId(1))).unwrap_or_default()
    }

    /// An override is kept per face and told in one message naming every face
    /// that has one; another replaces it whole; an empty document clears it;
    /// an asset goes in full and leaves the override; the refusals are
    /// Second Life's.
    #[test]
    fn overrides_on_second_life() {
        let mut world = world(ImitatedGrid::SecondLife);
        let tint = r#"{"asset":{"version":"2.0"},"materials":[{"pbrMetallicRoughness":{"baseColorFactor":[1.0,0.0,0.0,1.0],"roughnessFactor":0.5}}]}"#;
        let first = as_agent(OWNER, |rights| {
            answer_material_params(&mut world, rights, &Ok(vec![update(0, Some(tint), None)]))
        });
        assert_eq!(forms(&first.told), "overrides");
        assert_eq!(
            message(&world),
            "{'id':i1,'te':[i0],'od':[{'bc':[r1,r0,r0,r1],'rf':r0.5}]}"
        );
        let again = as_agent(OWNER, |rights| {
            answer_material_params(&mut world, rights, &Ok(vec![update(0, Some(tint), None)]))
        });
        assert_eq!(forms(&again.told), "");
        let metal = r#"{"materials":[{"pbrMetallicRoughness":{"metallicFactor":0.25}}]}"#;
        let replaced = as_agent(OWNER, |rights| {
            answer_material_params(
                &mut world,
                rights,
                &Ok(vec![
                    update(0, Some(metal), Some(0xa55e7)),
                    update(2, Some(tint), None),
                ]),
            )
        });
        assert_eq!(forms(&replaced.told), "full overrides");
        assert_eq!(
            message(&world),
            "{'id':i1,'te':[i0,i2],'od':[{'mf':r0.25},{'bc':[r1,r0,r0,r1],'rf':r0.5}]}"
        );
        let cleared = as_agent(OWNER, |rights| {
            answer_material_params(&mut world, rights, &Ok(vec![update(-1, Some(""), Some(0))]))
        });
        assert_eq!(forms(&cleared.told), "full overrides");
        assert_eq!(message(&world), "{'id':i1,'te':[],'od':[]}");
        assert!(world.objects.overrides(RegionLocalObjectId(1)).is_none());

        let refusal = |world: &mut SceneFixtures, agent, update| {
            as_agent(agent, |rights| {
                answer_material_params(world, rights, &Ok(vec![update])).answer
            })
        };
        let result = |status, message: &str| MaterialParamsAnswer::Result {
            status,
            success: false,
            message: message.to_owned(),
        };
        assert_eq!(
            refusal(&mut world, STRANGER, update(0, Some(tint), None)),
            result(403, "permission denied")
        );
        assert_eq!(
            refusal(&mut world, OWNER, update(9, Some(tint), None)),
            result(404, "Invalid side: 9")
        );
        assert_eq!(
            refusal(
                &mut world,
                OWNER,
                MaterialOverrideUpdate {
                    object_id: ObjectKey::from(uuid::Uuid::from_u128(0xdead)),
                    ..update(0, Some(tint), None)
                }
            ),
            result(404, "failed to find task")
        );
        assert_eq!(
            refusal(&mut world, OWNER, update(0, Some("not gltf"), None)),
            result(
                400,
                "Warnings/errors parsing GLTF JSON:  / [json.exception.parse_error.101] parse \
                 error at line 1, column 2: syntax error while parsing value - invalid literal; \
                 last read: 'no'"
            )
        );
        let not_post = as_agent(OWNER, |rights| {
            answer_material_params(&mut world, rights, &Err(MaterialParamsFault::NotPost))
        });
        assert_eq!(not_post.answer, MaterialParamsAnswer::Status(405));
        let alone = as_agent(OWNER, |rights| {
            answer_material_params(&mut world, rights, &Ok(vec![update(0, None, None)]))
        });
        assert_eq!(forms(&alone.told), "");
    }

    /// The parse error names the token read up to where it failed.
    #[test]
    fn a_parse_error_reads_as_nlohmanns() {
        let json = "not gltf";
        let error = super::parse_override_gltf_json(json)
            .err()
            .unwrap_or(sl_material::MaterialError::NoMaterial);
        assert!(gltf_parse_error(json, &error).ends_with("last read: 'no'"));
    }
}
