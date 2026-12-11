//! What a grid makes of a model's fee request: the first request of a
//! `NewFileAgentInventory` upload of class `mesh`, which brings the whole
//! model (its meshes, its textures, its instances) as `asset_resources` and is
//! answered with the price and the costs a viewer shows before it uploads.
//!
//! Both grids were measured by the conformance case `upload-http` (a unit
//! cube, and models made to tell the terms of the sums apart: levels of
//! detail that differ, drawn small and large, two instances, two meshes, a
//! texture, a bigger hull, a physics mesh) and are written up in
//! `book/src/gridspec/assets.md` § A mesh.
//!
//! - **OpenSim** is ported line for line from its `ModelCost`
//!   (`OpenSim/Region/ClientStack/Linden/Caps/BunchOfCaps/MeshCost.cs`),
//!   `float` arithmetic and its words included. Without a money module it
//!   charges nothing, so only the costs are reproduced, not the fee.
//! - **Second Life**'s costing is the server's own and not published; what is
//!   here is fitted to what aditi answered, and says so where it is.

use sl_wire::{Llsd, parse_llsd_binary, parse_llsd_binary_prefix};

/// Why a grid would not quote a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unquoted {
    /// Refused, in these words.
    Refused(String),
    /// The grid's handler fails outright on the request (a cast OpenSim
    /// does not guard), which is a `500` with no body.
    Crashed,
}

/// The bytes of one mesh asset as a grid reads them: the binary-LLSD header,
/// and the blocks it names, each `offset` bytes past the header's end.
struct MeshAsset<'data> {
    /// The asset.
    data: &'data [u8],
    /// The header.
    header: Llsd,
    /// Where the header ends.
    start: usize,
}

impl<'data> MeshAsset<'data> {
    /// Reads the header of `data`, or `None` where it is no binary-LLSD map.
    fn read(data: &'data [u8]) -> Option<Self> {
        let (header, start) = parse_llsd_binary_prefix(data).ok()?;
        matches!(header, Llsd::Map(_)).then_some(Self {
            data,
            header,
            start,
        })
    }

    /// The header's entry for `block`, where it is a map.
    fn entry(&self, block: &str) -> Option<&Llsd> {
        self.header
            .get(block)
            .filter(|entry| matches!(entry, Llsd::Map(_)))
    }

    /// The `field` (`offset`, `size`) of `block`'s entry.
    fn field(&self, block: &str, field: &str) -> Option<i32> {
        self.entry(block)?.get(field).and_then(Llsd::as_i32)
    }

    /// The block at `offset` (from the start of the asset) of `size` bytes,
    /// inflated as `DeflateStream` does past a zlib stream's two-byte header
    /// (the checksum unread), and parsed as one binary-LLSD value.
    fn inflated(&self, offset: usize, size: usize) -> Option<Llsd> {
        let block = self.data.get(offset..offset.checked_add(size)?)?;
        let deflated = block.get(2..)?;
        let inflated =
            miniz_oxide::inflate::decompress_to_vec_with_limit(deflated, MAX_INFLATED).ok()?;
        parse_llsd_binary(&inflated).ok()
    }
}

/// The most a block may inflate to before a grid gives it up: far above any
/// mesh the upload limits admit, far below what a bomb asks for.
const MAX_INFLATED: usize = 64 << 20;

/// OpenSim's `ModelCost` with the defaults of a region its configuration
/// leaves alone (`NonPhysicalPrimMin` 0.001, `NonPhysicalPrimMax` 256,
/// `LinksetPrims` 0, no money module).
mod open_sim {
    use super::{Llsd, MeshAsset, Unquoted};

    /// The smallest side a part may have, or it is left out of the model.
    const PRIM_SCALE_MIN: f32 = 0.001;
    /// The largest side a part may have.
    const PRIM_SCALE_MAX: f32 = 256.0;
    /// Bytes per vertex of a quantized position (`bytesPerCoord`).
    const BYTES_PER_COORD: usize = 6;
    /// The streaming cost's area factors (`highLodFactor` and its siblings).
    const HIGH_LOD_FACTOR: f32 = 17.36;
    /// See [`HIGH_LOD_FACTOR`].
    const MID_LOD_FACTOR: f32 = 277.78;
    /// See [`HIGH_LOD_FACTOR`].
    const LOW_LOD_FACTOR: f32 = 1111.11;

    /// What `MeshCost` keeps of one mesh (`ameshCostParam`).
    struct MeshCost {
        /// The compressed size of each level of detail, high first.
        high: i32,
        /// See [`high`](Self::high).
        medium: i32,
        /// See [`high`](Self::high).
        low: i32,
        /// See [`high`](Self::high).
        lowest: i32,
        /// What its convex hull costs.
        physics: f32,
        /// Whether it brings an avatar skeleton.
        skeleton: bool,
    }

    /// The costs a viewer is shown (`LLSDAssetUploadResponseData`).
    #[derive(Debug, Default)]
    struct CostData {
        /// `model_streaming_cost`.
        streaming: f64,
        /// `simulation_cost`.
        simulation: f64,
        /// `physics_cost`.
        physics: f64,
        /// `resource_cost`.
        resource: f64,
    }

    /// A refusal in `words`.
    fn refused(words: &str) -> Unquoted {
        Unquoted::Refused(words.to_owned())
    }

    /// `MeshModelCost`: the `data` a model's first answer carries, or why
    /// there is none.
    pub(super) fn quote(resources: Option<&Llsd>) -> Result<Llsd, Unquoted> {
        let instances = resources
            .and_then(|resources| resources.get("instance_list"))
            .and_then(Llsd::as_array)
            .filter(|instances| !instances.is_empty())
            .ok_or_else(|| refused("missing model information."))?;
        let meshes = match resources
            .and_then(|resources| resources.get("mesh_list"))
            .and_then(Llsd::as_array)
        {
            Some(list) if !list.is_empty() => {
                let mut costs: Vec<MeshCost> = Vec::with_capacity(list.len());
                let mut skeleton = false;
                for mesh in list {
                    let cost = mesh_cost(mesh.as_binary().unwrap_or_default())?;
                    if cost.skeleton {
                        if skeleton {
                            return Err(refused("model can only contain a avatar skeleton"));
                        }
                        skeleton = true;
                    }
                    costs.push(cost);
                }
                Some(costs)
            }
            _ => None,
        };
        let mut data = CostData::default();
        let mut skipped_small = 0_usize;
        for instance in instances {
            let scale = scale_of(instance).ok_or(Unquoted::Crashed)?;
            if scale.iter().any(|side| *side < PRIM_SCALE_MIN) {
                skipped_small = skipped_small.saturating_add(1);
                continue;
            }
            if scale.iter().any(|side| *side > PRIM_SCALE_MAX) {
                return Err(refused(
                    "Model contains parts with sides larger than 256m. Please ajust scale",
                ));
            }
            match (&meshes, instance.get("mesh")) {
                (Some(costs), Some(mesh)) => {
                    let index = mesh.as_i32().ok_or(Unquoted::Crashed)?;
                    let index = usize::try_from(index).map_err(|_negative| Unquoted::Crashed)?;
                    let cost = costs
                        .get(index)
                        .ok_or_else(|| refused("Incoerent model information."))?;
                    let squared: f32 = scale.iter().map(|side| side * side).sum();
                    data.streaming += f64::from(streaming_cost(cost, squared));
                    data.physics += f64::from(cost.physics);
                }
                // An instance of no mesh: "to do later if needed".
                _ => {
                    data.streaming += 0.5;
                    data.physics += 1.0;
                }
            }
            // An unscripted, static prim.
            data.simulation += 0.5;
        }
        if skipped_small > instances.len() / 2 {
            return Err(refused(
                "Model contains too many prims smaller than 0.001m minimum allowed size. \
                 Please check scalling",
            ));
        }
        data.resource = data.streaming.max(data.physics).max(data.simulation);
        let breakdown = [
            "mesh_instance",
            "mesh_physics",
            "mesh_streaming",
            "model",
            "texture",
        ]
        .map(|key| (key.to_owned(), Llsd::Integer(0)));
        Ok(Llsd::Map(
            [
                ("model_streaming_cost", Llsd::Real(data.streaming)),
                ("simulation_cost", Llsd::Real(data.simulation)),
                ("physics_cost", Llsd::Real(data.physics)),
                ("resource_cost", Llsd::Real(data.resource)),
                (
                    "upload_price_breakdown",
                    Llsd::Map(breakdown.into_iter().collect()),
                ),
            ]
            .map(|(key, value)| (key.to_owned(), value))
            .into_iter()
            .collect(),
        ))
    }

    /// An instance's `scale`, where it is three numbers.
    fn scale_of(instance: &Llsd) -> Option<[f32; 3]> {
        let scale = instance.get("scale")?.as_array()?;
        let side = |index: usize| scale.get(index).and_then(Llsd::as_f32);
        Some([side(0)?, side(1)?, side(2)?])
    }

    /// `MeshCost`: what one mesh asset costs, or why it is refused.
    fn mesh_cost(data: &[u8]) -> Result<MeshCost, Unquoted> {
        if data.is_empty() {
            return Err(refused("Missing model information."));
        }
        let asset = MeshAsset::read(data).ok_or_else(|| refused("Invalid model data"))?;
        let at = |block: &str| {
            asset
                .field(block, "offset")
                .and_then(|offset| usize::try_from(offset).ok())
                .and_then(|offset| offset.checked_add(asset.start))
        };
        let size = |block: &str| asset.field(block, "size").unwrap_or(0);
        let skeleton = asset.field("skeleton", "offset").is_some()
            && asset.field("skeleton", "size").is_some_and(|size| size > 0);

        let hulls_size = size("physics_convex");
        let Some(hulls_at) = at("physics_convex").filter(|_at| hulls_size != 0) else {
            return Err(refused("Missing physics_convex block"));
        };
        let hull_vertices = usize::try_from(hulls_size)
            .ok()
            .and_then(|hulls_size| asset.inflated(hulls_at, hulls_size))
            .and_then(|hulls| hulls.get("BoundingVerts")?.as_binary().map(<[u8]>::len))
            .ok_or_else(|| refused("Bad physics_convex block"))?
            / BYTES_PER_COORD;

        let high = size("high_lod");
        let Some(high_at) = at("high_lod").filter(|_at| high > 0) else {
            return Err(refused("Missing high_lod block"));
        };
        submesh(&asset, high_at, high)?;

        // A level whose entry has no size ends the chain.
        let mut chained = true;
        let mut level = |block: &str| {
            if !chained {
                return 0;
            }
            match asset.entry(block) {
                None => 0,
                Some(entry) => entry.get("size").and_then(Llsd::as_i32).unwrap_or_else(|| {
                    chained = false;
                    0
                }),
            }
        };
        let medium = level("medium_lod");
        let low = level("low_lod");
        let lowest = level("lowest_lod");

        let physics_block = if asset.entry("physics_mesh").is_some() {
            "physics_mesh"
        } else {
            "physics_shape"
        };
        let physics_size = size(physics_block);
        if let Some(physics_at) = at(physics_block)
            && physics_size > 0
        {
            submesh(&asset, physics_at, physics_size)?;
        }

        // One hull: the upload is of the convex shape type.
        let points = u16::try_from(hull_vertices.saturating_add(1)).unwrap_or(u16::MAX);
        Ok(MeshCost {
            high,
            medium,
            low,
            lowest,
            physics: 0.04 * f32::from(points),
            skeleton,
        })
    }

    /// `submesh`: whether the geometry block at `at` of `size` bytes reads as
    /// one, every face of it either `NoGeometry` or carrying a `Position`
    /// and a `TriangleList`.
    fn submesh(asset: &MeshAsset<'_>, at: usize, size: i32) -> Result<(), Unquoted> {
        let error = || refused("Model data parsing error");
        let faces = usize::try_from(size)
            .ok()
            .and_then(|size| asset.inflated(at, size))
            .ok_or_else(error)?;
        // A block that is no array is a cast OpenSim does not guard.
        let faces = faces.as_array().ok_or(Unquoted::Crashed)?;
        for face in faces {
            if !matches!(face, Llsd::Map(_)) {
                continue;
            }
            if matches!(face.get("NoGeometry"), Some(Llsd::Boolean(true))) {
                continue;
            }
            if face.get("Position").is_none() || face.get("TriangleList").is_none() {
                return Err(error());
            }
        }
        Ok(())
    }

    /// `streamingCost`: what an instance of `cost` drawn at the squared
    /// diagonal `squared` costs to stream.
    fn streaming_cost(cost: &MeshCost, squared: f32) -> f32 {
        let max_area = 262_144.0_f32;
        let mut high_area = (squared * HIGH_LOD_FACTOR).min(max_area);
        let mut mid_area = (squared * MID_LOD_FACTOR).min(max_area);
        let mut low_area = (squared * LOW_LOD_FACTOR).min(max_area);
        let mut lowest_area = max_area;
        lowest_area -= low_area;
        low_area -= mid_area;
        mid_area -= high_area;
        lowest_area = lowest_area.max(1.0);
        low_area = low_area.max(1.0);
        mid_area = mid_area.max(1.0);
        high_area = high_area.max(1.0);
        let total = lowest_area + low_area + mid_area + high_area;

        // A missing level is charged as the one above it; 384 bytes are
        // free, and 16 the least any level costs.
        let medium = if cost.medium <= 0 {
            cost.high
        } else {
            cost.medium
        };
        let low = if cost.low <= 0 { medium } else { cost.low };
        let lowest = if cost.lowest <= 0 { low } else { cost.lowest };
        let charged = |bytes: i32| as_f32(bytes.saturating_sub(384).max(16));
        let weighted = charged(lowest) * lowest_area
            + charged(low) * low_area
            + charged(medium) * mid_area
            + charged(cost.high) * high_area;
        weighted / total * 0.004
    }

    /// `bytes` as OpenSim's `float` arithmetic takes an `int`.
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "C#'s implicit int-to-float conversion, which rounds the same way"
    )]
    const fn as_f32(bytes: i32) -> f32 {
        bytes as f32
    }
}

/// OpenSim's cost data for a model, or why it would not give one.
pub(crate) fn open_sim_quote(root: &Llsd) -> Result<Llsd, Unquoted> {
    open_sim::quote(root.get("asset_resources"))
}

/// What Second Life quotes a model at.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Quote {
    /// The price.
    pub upload_price: i32,
    /// The costs, the first answer's `data`.
    pub data: Llsd,
}

/// Why Second Life would not quote a model: an `Upload_InvalidAsset`
/// refusal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Refusal {
    /// The refusal's `message`.
    pub message: String,
    /// What its `error` map states besides.
    pub fields: Vec<(&'static str, Llsd)>,
}

/// Second Life's quote for the model a fee request brings, priced with
/// `prices`, or its refusal. The lists are already known to be there and
/// not empty.
pub(crate) fn second_life_quote(
    root: &Llsd,
    prices: crate::UploadPrices,
) -> Result<Quote, Refusal> {
    second_life::quote(root.get("asset_resources"), prices)
}

/// Second Life's costing, as far as aditi's answers tell it.
///
/// - The **streaming** costs are the reference viewer's own
///   (`LLMeshCostData::getRadiusWeightedTris`): a level's triangles are
///   estimated from its compressed size, and the levels are weighted by the
///   area of the region each is seen from. `model_streaming_cost` weighs them
///   at the instance's radius (half its scale's length) against a budget of
///   300 000 triangles where the viewer has 250 000; `streaming_cost` is the
///   unscaled weighting at a radius of half a metre, whatever the scale.
/// - The **hull** costs 0.04 a point plus one, every point but four is
///   "discounted", and it is the physics cost: the census's instances are of
///   the convex shape type.
/// - A **physics mesh** costs 0.04 over each triangle's longest edge, at
///   least half — fitted to flat sheets; a mesh that is not flat costs more
///   in a way that is not known (see [`physics_mesh_cost`]).
/// - The **price** is the texture price for the model, once, plus 1 an
///   instance and the texture price for each texture. What a physics mesh
///   adds to it is not known and is left out.
mod second_life {
    use super::{Llsd, MeshAsset, Quote, Refusal};
    use crate::UploadPrices;

    /// Bytes per vertex of a quantized position.
    const BYTES_PER_COORD: usize = 6;
    /// Bytes of a level's block that are free (`MeshMetaDataDiscount`).
    const METADATA_DISCOUNT: f64 = 384.0;
    /// The least a level's block is counted as (`MeshMinimumByteSize`).
    const MINIMUM_SIZE: f64 = 16.0;
    /// Bytes per estimated triangle (`MeshBytesPerTriangle`).
    const BYTES_PER_TRIANGLE: f64 = 16.0;
    /// The triangle budget the server weighs a model's streaming against,
    /// fitted: the viewer's `MeshTriangleBudget` is 250 000.
    const TRIANGLE_BUDGET: f64 = 300_000.0;
    /// The radius `streaming_cost` is weighed at, fitted.
    const UNSCALED_RADIUS: f64 = 0.5;
    /// The hull points that cost nothing extra (`hull_discounted_vertices`
    /// counts the rest).
    const FREE_HULL_POINTS: usize = 4;
    /// The keys of a face that shows a texture, missing ones named in this
    /// order.
    const PLACEMENT: [&str; 3] = ["offsett", "imagerot", "offsets"];

    /// A refusal of the model's contents in `message`, stating `fields`
    /// besides.
    fn refusal(message: String, mut fields: Vec<(&'static str, Llsd)>) -> Refusal {
        fields.push(("error", Llsd::String("INVALID_MESH_CONTENTS".to_owned())));
        Refusal { message, fields }
    }

    /// What one mesh of the model brings to its costs.
    struct Mesh {
        /// The compressed size of each level of detail, lowest first, as
        /// the header states them (0 for a level it does not have).
        lod_bytes: [u32; 4],
        /// The points of its bounding hull.
        hull_points: usize,
        /// The triangles of its physics mesh, in the mesh's unit box.
        physics_triangles: Vec<[[f32; 3]; 3]>,
        /// Whether it is rigged.
        rigged: bool,
    }

    /// The sums the first answer states.
    #[derive(Default)]
    struct Sums {
        /// `model_streaming_cost`.
        streaming: f64,
        /// `streaming_cost`.
        unscaled: f64,
        /// `model_physics_cost.hull`.
        hull: f64,
        /// `model_physics_cost.hull_discounted_vertices`.
        hull_discounted: usize,
        /// `model_physics_cost.mesh`.
        physics_mesh: f64,
        /// `model_physics_cost.mesh_triangles`.
        physics_triangles: usize,
        /// `simulation_cost`.
        simulation: f64,
        /// `streaming_params`, lowest first.
        lod_bytes: [u64; 4],
    }

    /// The quote, or the refusal.
    pub(super) fn quote(resources: Option<&Llsd>, prices: UploadPrices) -> Result<Quote, Refusal> {
        let list = |key: &str| {
            resources
                .and_then(|resources| resources.get(key))
                .and_then(Llsd::as_array)
                .unwrap_or_default()
        };
        let meshes = list("mesh_list")
            .iter()
            .enumerate()
            .map(|(index, mesh)| read_mesh(index, mesh.as_binary().unwrap_or_default()))
            .collect::<Result<Vec<Mesh>, Refusal>>()?;
        let instances = list("instance_list");
        let textures = list("texture_list").len();
        let mut sums = Sums::default();
        for (instance_index, instance) in instances.iter().enumerate() {
            check_faces(instance_index, instance)?;
            let mesh = instance
                .get("mesh")
                .and_then(Llsd::as_i32)
                .and_then(|index| usize::try_from(index).ok())
                .and_then(|index| meshes.get(index))
                .ok_or_else(|| {
                    refusal(
                        "Invalid parameters.".to_owned(),
                        vec![
                            (
                                "BadValueTypes",
                                Llsd::Array(vec![Llsd::String("mesh".to_owned())]),
                            ),
                            ("InstanceIndex", integer(instance_index)),
                            ("MissingParameters", Llsd::Array(Vec::new())),
                        ],
                    )
                })?;
            let scale = scale_of(instance);
            let radius = scale
                .iter()
                .map(|side| f64::from(*side) * f64::from(*side))
                .sum::<f64>()
                .sqrt()
                * 0.5;
            let tris = estimated_triangles(mesh.lod_bytes);
            sums.streaming += radius_weighted(tris, radius) / TRIANGLE_BUDGET * 15_000.0;
            sums.unscaled += radius_weighted(tris, UNSCALED_RADIUS);
            sums.hull += f64::from(0.04 * as_f32(mesh.hull_points.saturating_add(1)));
            sums.hull_discounted = sums
                .hull_discounted
                .saturating_add(mesh.hull_points.saturating_sub(FREE_HULL_POINTS));
            sums.physics_mesh += f64::from(physics_mesh_cost(&mesh.physics_triangles, scale));
            sums.physics_triangles = sums
                .physics_triangles
                .saturating_add(mesh.physics_triangles.len());
            sums.simulation += 0.5;
            for (sum, bytes) in sums.lod_bytes.iter_mut().zip(mesh.lod_bytes) {
                *sum = sum.saturating_add(u64::from(bytes));
            }
        }
        let physics = sums.hull;
        let resource = sums.streaming.max(physics).max(sums.simulation);
        // What a physics mesh adds to the price is not known: aditi charged
        // nothing up to a cost of 3.6, 2 from 7.2 to 87 and 10 at 232.
        let mesh_physics = 0;
        let instance_fee = i32::try_from(instances.len()).unwrap_or(i32::MAX);
        let texture_fee = i32::try_from(textures)
            .unwrap_or(i32::MAX)
            .saturating_mul(prices.texture);
        let upload_price = prices
            .texture
            .saturating_add(instance_fee)
            .saturating_add(texture_fee)
            .saturating_add(mesh_physics);
        let [lowest, low, medium, high] = sums.lod_bytes;
        let data = map(vec![
            ("coalesce", Llsd::Boolean(false)),
            (
                "model_physics_cost",
                map(vec![
                    ("decomposition", Llsd::Real(0.0)),
                    ("decomposition_discounted_vertices", Llsd::Integer(0)),
                    ("decomposition_hulls", Llsd::Integer(0)),
                    ("hull", Llsd::Real(sums.hull)),
                    ("hull_discounted_vertices", integer(sums.hull_discounted)),
                    ("mesh", Llsd::Real(sums.physics_mesh)),
                    ("mesh_triangles", integer(sums.physics_triangles)),
                ]),
            ),
            ("model_streaming_cost", Llsd::Real(sums.streaming)),
            ("num_instances", integer(instances.len())),
            ("num_meshes", integer(meshes.len())),
            (
                "num_rigged",
                integer(meshes.iter().filter(|mesh| mesh.rigged).count()),
            ),
            ("num_textures", integer(textures)),
            ("physics_cost", Llsd::Real(physics)),
            ("resource_cost", Llsd::Real(resource)),
            ("simulation_cost", Llsd::Real(sums.simulation)),
            ("streaming_cost", Llsd::Real(sums.unscaled)),
            (
                "streaming_params",
                map(vec![
                    ("high_lod", integer64(high)),
                    ("low_lod", integer64(low)),
                    ("lowest_lod", integer64(lowest)),
                    ("medium_lod", integer64(medium)),
                ]),
            ),
            (
                "upload_price_breakdown",
                map(vec![
                    ("mesh_instance", Llsd::Integer(instance_fee)),
                    ("mesh_physics", Llsd::Integer(mesh_physics)),
                    ("mesh_streaming", Llsd::Integer(0)),
                    ("model", Llsd::Integer(prices.texture)),
                    ("texture", Llsd::Integer(texture_fee)),
                ]),
            ),
        ]);
        Ok(Quote { upload_price, data })
    }

    /// A face that shows a texture has to say where: its offsets and its
    /// rotation.
    fn check_faces(instance_index: usize, instance: &Llsd) -> Result<(), Refusal> {
        let faces = instance
            .get("face_list")
            .and_then(Llsd::as_array)
            .unwrap_or_default();
        for (face_index, face) in faces.iter().enumerate() {
            if face.get("image").is_none() {
                continue;
            }
            let missing: Vec<Llsd> = PLACEMENT
                .into_iter()
                .filter(|key| face.get(key).is_none())
                .map(|key| Llsd::String(key.to_owned()))
                .collect();
            if !missing.is_empty() {
                return Err(refusal(
                    "Invalid parameters.".to_owned(),
                    vec![
                        ("BadValueTypes", Llsd::Array(Vec::new())),
                        ("FaceIndex", integer(face_index)),
                        ("InstanceIndex", integer(instance_index)),
                        ("MissingParameters", Llsd::Array(missing)),
                    ],
                ));
            }
        }
        Ok(())
    }

    /// An instance's scale, one metre a side where it states none.
    fn scale_of(instance: &Llsd) -> [f32; 3] {
        let scale = instance
            .get("scale")
            .and_then(Llsd::as_array)
            .unwrap_or_default();
        let side = |index: usize| scale.get(index).and_then(Llsd::as_f32).unwrap_or(1.0);
        [side(0), side(1), side(2)]
    }

    /// Reads the `index`th mesh of the model as far as its costs need.
    fn read_mesh(index: usize, data: &[u8]) -> Result<Mesh, Refusal> {
        let Some(asset) = MeshAsset::read(data) else {
            return Err(refusal(
                format!("Mesh {index}: can't parse header: {}", header_fault(data)),
                Vec::new(),
            ));
        };
        let block = |name: &str| {
            let offset = usize::try_from(asset.field(name, "offset")?).ok()?;
            let size = usize::try_from(asset.field(name, "size")?).ok()?;
            Some((asset.start.checked_add(offset)?, size))
        };
        // A block the header lacks is the validator's refusal, which names no
        // `error` of its own.
        let missing = |name: &'static str| Refusal {
            message: "MAV_BLOCK_MISSING".to_owned(),
            fields: vec![
                ("BlockName", Llsd::String(name.to_owned())),
                ("Context", Llsd::String("headerHasBlock".to_owned())),
                ("ErrorCode", Llsd::Integer(7)),
                ("MeshIndex", integer(index)),
            ],
        };
        if block("high_lod").is_none() {
            return Err(missing("high_lod"));
        }
        let (hull_at, hull_size) =
            block("physics_convex").ok_or_else(|| missing("physics_convex"))?;
        let unreadable = |name: &str| {
            refusal(
                format!("Mesh {index}: can't read the {name} block"),
                Vec::new(),
            )
        };
        let hull_points = asset
            .inflated(hull_at, hull_size)
            .and_then(|hulls| hulls.get("BoundingVerts")?.as_binary().map(<[u8]>::len))
            .ok_or_else(|| unreadable("physics_convex"))?
            / BYTES_PER_COORD;
        let physics_triangles = match block("physics_mesh") {
            None => Vec::new(),
            Some((at, size)) => asset
                .inflated(at, size)
                .as_ref()
                .and_then(Llsd::as_array)
                .map(|faces| faces.iter().flat_map(face_triangles).collect())
                .ok_or_else(|| unreadable("physics_mesh"))?,
        };
        let size_of = |name: &str| {
            asset
                .field(name, "size")
                .and_then(|size| u32::try_from(size).ok())
                .unwrap_or(0)
        };
        Ok(Mesh {
            lod_bytes: [
                size_of("lowest_lod"),
                size_of("low_lod"),
                size_of("medium_lod"),
                size_of("high_lod"),
            ],
            hull_points,
            physics_triangles,
            rigged: asset.entry("skin").is_some(),
        })
    }

    /// What Second Life's parser says of a header it cannot read: the token
    /// it stops at where the very first one is none (as aditi answered
    /// noise); the parser's own words otherwise, which are this one's, not
    /// Second Life's.
    fn header_fault(data: &[u8]) -> String {
        const TOKENS: &[u8] = b"!10irusldb[{'\"";
        match data.first() {
            Some(first) if !TOKENS.contains(first) => {
                format!("invalid binary token at byte 0: {first}")
            }
            None => "the header is empty".to_owned(),
            Some(_) => match sl_wire::parse_llsd_binary_prefix(data) {
                Err(error) => error.to_string(),
                Ok(_) => "the header is no map".to_owned(),
            },
        }
    }

    /// The triangles of one face of a geometry block, its positions read
    /// back out of the face's `PositionDomain` (the unit box where it states
    /// none). A face with no geometry, or one that does not read, has none.
    #[expect(
        clippy::little_endian_bytes,
        reason = "a mesh block's quantized streams are little-endian"
    )]
    fn face_triangles(face: &Llsd) -> Vec<[[f32; 3]; 3]> {
        let words = |key: &str| -> Vec<u16> {
            face.get(key)
                .and_then(Llsd::as_binary)
                .unwrap_or_default()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect()
        };
        let bound = |key: &str, fallback: f32| -> [f32; 3] {
            let values = face
                .get("PositionDomain")
                .and_then(|domain| domain.get(key))
                .and_then(Llsd::as_array)
                .unwrap_or_default();
            let axis = |index: usize| values.get(index).and_then(Llsd::as_f32).unwrap_or(fallback);
            [axis(0), axis(1), axis(2)]
        };
        let (min, max) = (bound("Min", -0.5), bound("Max", 0.5));
        let positions: Vec<[f32; 3]> = words("Position")
            .as_chunks::<3>()
            .0
            .iter()
            .map(|quantized| {
                let mut point = [0.0_f32; 3];
                for (((slot, low), high), word) in point.iter_mut().zip(min).zip(max).zip(quantized)
                {
                    *slot = low + f32::from(*word) / 65_535.0 * (high - low);
                }
                point
            })
            .collect();
        words("TriangleList")
            .as_chunks::<3>()
            .0
            .iter()
            .filter_map(|[a, b, c]| {
                let corner = |index: &u16| positions.get(usize::from(*index)).copied();
                Some([corner(a)?, corner(b)?, corner(c)?])
            })
            .collect()
    }

    /// What a physics mesh of `triangles` (in the mesh's unit box) costs
    /// drawn at `scale`, fitted to aditi's answers for flat sheets of one
    /// size of triangle: 0.04 over each triangle's longest edge, and never
    /// less than half. A mesh that is not flat costs more than this — aditi
    /// answered three times as much for a rippled sheet — in a way that is
    /// not known; a mesh with no physics mesh costs nothing.
    fn physics_mesh_cost(triangles: &[[[f32; 3]; 3]], scale: [f32; 3]) -> f32 {
        if triangles.is_empty() {
            return 0.0;
        }
        let scaled = |point: [f32; 3]| {
            let [x, y, z] = point;
            let [sx, sy, sz] = scale;
            [x * sx, y * sy, z * sz]
        };
        let length = |from: [f32; 3], to: [f32; 3]| {
            from.iter()
                .zip(to)
                .map(|(start, end)| (end - start) * (end - start))
                .sum::<f32>()
                .sqrt()
        };
        let cost: f32 = triangles
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.map(scaled);
                let longest = length(a, b).max(length(b, c)).max(length(c, a));
                if longest > 0.0 { 0.04 / longest } else { 0.0 }
            })
            .sum();
        cost.max(0.5)
    }

    /// The estimated triangles of each level, lowest first
    /// (`LLMeshCostData::init`): a missing level is counted as the next
    /// finer one.
    fn estimated_triangles(lod_bytes: [u32; 4]) -> [f64; 4] {
        let [lowest, low, medium, high] = lod_bytes;
        let medium = if medium == 0 { high } else { medium };
        let low = if low == 0 { medium } else { low };
        let lowest = if lowest == 0 { low } else { lowest };
        [lowest, low, medium, high].map(|bytes| {
            (f64::from(bytes) - METADATA_DISCOUNT).max(MINIMUM_SIZE) / BYTES_PER_TRIANGLE
        })
    }

    /// The triangles `tris` (lowest first) weighted by the area each level
    /// is seen from at `radius` (`LLMeshCostData::getRadiusWeightedTris`).
    /// The region's circle is π × 181² exactly, not the viewer's rounded
    /// 102 944: with that, a model at ten metres comes to 8.930 where aditi
    /// answered 8.931.
    fn radius_weighted(tris: [f64; 4], radius: f64) -> f64 {
        let max_distance = 512.0_f64;
        let lowest_distance = (radius / 0.03).min(max_distance);
        let low_distance = (radius / 0.06).min(max_distance);
        let mid_distance = (radius / 0.24).min(max_distance);
        let pi = core::f64::consts::PI;
        let max_area = pi * 181.0 * 181.0;
        let min_area = 1.0_f64;
        let mut high_area = (pi * mid_distance * mid_distance).min(max_area);
        let mut mid_area = (pi * low_distance * low_distance).min(max_area);
        let mut low_area = (pi * lowest_distance * lowest_distance).min(max_area);
        let mut lowest_area = max_area;
        lowest_area -= low_area;
        low_area -= mid_area;
        mid_area -= high_area;
        high_area = high_area.clamp(min_area, max_area);
        mid_area = mid_area.clamp(min_area, max_area);
        low_area = low_area.clamp(min_area, max_area);
        lowest_area = lowest_area.clamp(min_area, max_area);
        let total = high_area + mid_area + low_area + lowest_area;
        let [lowest, low, medium, high] = tris;
        high * (high_area / total)
            + medium * (mid_area / total)
            + low * (low_area / total)
            + lowest * (lowest_area / total)
    }

    /// A count as an LLSD integer.
    fn integer(count: usize) -> Llsd {
        Llsd::Integer(i32::try_from(count).unwrap_or(i32::MAX))
    }

    /// A sum of sizes as an LLSD integer.
    fn integer64(count: u64) -> Llsd {
        Llsd::Integer(i32::try_from(count).unwrap_or(i32::MAX))
    }

    /// A map of `entries`.
    fn map(entries: Vec<(&str, Llsd)>) -> Llsd {
        Llsd::Map(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    /// A count as the viewer's `F32` arithmetic takes it.
    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        reason = "counts far below where an f32 loses a unit"
    )]
    const fn as_f32(count: usize) -> f32 {
        count as f32
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use pretty_assertions::assert_eq;

    use super::*;

    /// A map of `entries`.
    fn map(entries: Vec<(&str, Llsd)>) -> Llsd {
        Llsd::Map(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect::<HashMap<_, _>>(),
        )
    }

    /// `value` as a zlib block.
    fn zipped(value: &Llsd) -> Vec<u8> {
        miniz_oxide::deflate::compress_to_vec_zlib(&value.to_llsd_binary(), 6)
    }

    /// Little-endian words.
    #[expect(
        clippy::little_endian_bytes,
        reason = "a mesh block's quantized streams are little-endian"
    )]
    fn words(values: &[u16]) -> Llsd {
        Llsd::Binary(values.iter().flat_map(|word| word.to_le_bytes()).collect())
    }

    /// A geometry block of one face: a flat sheet of `side`² quads across
    /// the unit box, its positions quantized over it.
    fn flat_sheet(side: u16) -> Llsd {
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        let at = |index: u16| {
            let scaled = u32::from(index)
                .saturating_mul(u32::from(u16::MAX))
                .checked_div(u32::from(side))
                .unwrap_or(0);
            u16::try_from(scaled).unwrap_or(u16::MAX)
        };
        for row in 0..=side {
            for column in 0..=side {
                positions.extend([at(column), at(row), 0x8000]);
            }
        }
        let width = side.saturating_add(1);
        for row in 0..side {
            for column in 0..side {
                let corner = row.saturating_mul(width).saturating_add(column);
                let above = corner.saturating_add(width);
                let next = corner.saturating_add(1);
                let diagonal = above.saturating_add(1);
                triangles.extend([corner, next, diagonal, corner, diagonal, above]);
            }
        }
        Llsd::Array(vec![map(vec![
            ("Position", words(&positions)),
            ("TriangleList", words(&triangles)),
        ])])
    }

    /// A mesh asset whose levels of detail state `lod_sizes` (high first),
    /// with a bounding hull of `hull_points` points unless that is zero, and
    /// `physics_mesh` where there is one. The high level is a real block
    /// (one face), the others are only sizes in the header.
    fn asset(lod_sizes: [i32; 4], hull_points: usize, physics_mesh: Option<&Llsd>) -> Vec<u8> {
        let mut body = Vec::new();
        let mut header = Vec::new();
        let mut put = |name: &'static str, block: Vec<u8>, size: Option<i32>| {
            let offset = i32::try_from(body.len()).unwrap_or(0);
            let size = size.unwrap_or_else(|| i32::try_from(block.len()).unwrap_or(0));
            body.extend(block);
            header.push((
                name,
                map(vec![
                    ("offset", Llsd::Integer(offset)),
                    ("size", Llsd::Integer(size)),
                ]),
            ));
        };
        let [high_lod, medium_lod, low_lod, lowest_lod] = lod_sizes;
        let high = zipped(&flat_sheet(1));
        let high_size = high_lod.max(i32::try_from(high.len()).unwrap_or(0));
        let mut padded = high;
        padded.resize(usize::try_from(high_size).unwrap_or(0), 0);
        put("high_lod", padded, Some(high_size));
        for (name, size) in [
            ("medium_lod", medium_lod),
            ("low_lod", low_lod),
            ("lowest_lod", lowest_lod),
        ] {
            put(name, Vec::new(), Some(size));
        }
        if hull_points > 0 {
            put(
                "physics_convex",
                zipped(&map(vec![(
                    "BoundingVerts",
                    Llsd::Binary(vec![0; hull_points.saturating_mul(6)]),
                )])),
                None,
            );
        }
        if let Some(physics_mesh) = physics_mesh {
            put("physics_mesh", zipped(physics_mesh), None);
        }
        let mut out = map(header).to_llsd_binary();
        out.extend(body);
        out
    }

    /// A fee request for `meshes`, an instance of each at `scale`.
    fn request(meshes: Vec<Vec<u8>>, scale: f64) -> Llsd {
        let instances = (0..meshes.len())
            .map(|mesh| {
                map(vec![
                    ("mesh", Llsd::Integer(i32::try_from(mesh).unwrap_or(0))),
                    ("scale", Llsd::Array(vec![Llsd::Real(scale); 3])),
                ])
            })
            .collect();
        map(vec![(
            "asset_resources",
            map(vec![
                (
                    "mesh_list",
                    Llsd::Array(meshes.into_iter().map(Llsd::Binary).collect()),
                ),
                ("instance_list", Llsd::Array(instances)),
            ]),
        )])
    }

    /// `path` of `value`, read as a number to three places as the census
    /// prints it.
    fn at(value: &Llsd, path: &[&str]) -> String {
        let mut entry = value;
        for key in path {
            entry = entry.get(key).unwrap_or(&Llsd::Undef);
        }
        match entry {
            Llsd::Real(real) => format!("{real:.3}"),
            Llsd::Integer(integer) => integer.to_string(),
            other => format!("{other:?}"),
        }
    }

    /// Aditi's unit cube, and a model whose levels differ drawn at one metre
    /// and at ten: the costs it answered, to the census's three places.
    #[test]
    fn second_life_costs_the_census_models_as_aditi_did() -> Result<(), Refusal> {
        let prices = crate::UploadPrices::default();
        let cube = second_life_quote(&request(vec![asset([280; 4], 8, None)], 1.0), prices)?;
        assert_eq!(cube.upload_price, 11);
        let data = &cube.data;
        assert_eq!(at(data, &["model_streaming_cost"]), "0.050");
        assert_eq!(at(data, &["streaming_cost"]), "1.000");
        assert_eq!(at(data, &["physics_cost"]), "0.360");
        assert_eq!(at(data, &["resource_cost"]), "0.500");
        assert_eq!(
            at(data, &["model_physics_cost", "hull_discounted_vertices"]),
            "4"
        );
        assert_eq!(at(data, &["streaming_params", "high_lod"]), "280");

        let detailed = [14_417, 3_779, 1_143, 280];
        let near = second_life_quote(&request(vec![asset(detailed, 8, None)], 1.0), prices)?;
        assert_eq!(at(&near.data, &["model_streaming_cost"]), "0.175");
        assert_eq!(at(&near.data, &["streaming_cost"]), "1.831");
        let far = second_life_quote(&request(vec![asset(detailed, 8, None)], 10.0), prices)?;
        assert_eq!(at(&far.data, &["model_streaming_cost"]), "8.931");
        assert_eq!(at(&far.data, &["streaming_cost"]), "1.831");

        let hull = second_life_quote(&request(vec![asset([280; 4], 32, None)], 1.0), prices)?;
        assert_eq!(at(&hull.data, &["physics_cost"]), "1.320");
        assert_eq!(
            at(
                &hull.data,
                &["model_physics_cost", "hull_discounted_vertices"]
            ),
            "28"
        );
        Ok(())
    }

    /// A flat physics mesh costs what aditi answered for flat sheets: by
    /// its triangles' size at the instance's scale, never under half.
    #[test]
    fn second_life_costs_a_flat_physics_mesh_by_its_triangles() -> Result<(), Refusal> {
        let prices = crate::UploadPrices::default();
        let cost = |side: u16, scale: f64| -> Result<String, Refusal> {
            let sheet = flat_sheet(side);
            let quote = second_life_quote(
                &request(vec![asset([280; 4], 8, Some(&sheet))], scale),
                prices,
            )?;
            Ok(at(&quote.data, &["model_physics_cost", "mesh"]))
        };
        assert_eq!(cost(2, 1.0)?, "0.500");
        assert_eq!(cost(4, 1.0)?, "3.620");
        assert_eq!(cost(8, 1.0)?, "28.963");
        assert_eq!(cost(8, 4.0)?, "7.241");
        Ok(())
    }

    /// Noise, a model with no hull and a textured face that does not say
    /// where are refused in aditi's words.
    #[test]
    fn second_life_refuses_what_aditi_refused() {
        let prices = crate::UploadPrices::default();
        let noise = second_life_quote(&request(vec![vec![0, 37, 74]], 1.0), prices);
        assert_eq!(
            noise.map_err(|refusal| refusal.message),
            Err("Mesh 0: can't parse header: invalid binary token at byte 0: 0".to_owned())
        );
        let hullless = second_life_quote(&request(vec![asset([280; 4], 0, None)], 1.0), prices);
        assert!(hullless.is_err_and(|refusal| {
            refusal.message == "MAV_BLOCK_MISSING"
                && refusal.fields.iter().all(|(key, _value)| *key != "error")
        }));
        let mut textured = request(vec![asset([280; 4], 8, None)], 1.0);
        if let Some(Llsd::Map(resources)) = match &mut textured {
            Llsd::Map(root) => root.get_mut("asset_resources"),
            _ => None,
        } && let Some(Llsd::Array(instances)) = resources.get_mut("instance_list")
            && let Some(Llsd::Map(instance)) = instances.first_mut()
        {
            let _previous = instance.insert(
                "face_list".to_owned(),
                Llsd::Array(vec![map(vec![("image", Llsd::Integer(0))])]),
            );
        }
        let unplaced = second_life_quote(&textured, prices);
        assert!(unplaced.is_err_and(|refusal| refusal.message == "Invalid parameters."));
    }

    /// OpenSim's `ModelCost`, against what the local OpenSim answered.
    #[test]
    fn open_sim_costs_and_refuses_as_the_local_opensim_did() {
        let cube = open_sim_quote(&request(vec![asset([280; 4], 8, None)], 1.0));
        let data = cube.unwrap_or(Llsd::Undef);
        assert_eq!(at(&data, &["model_streaming_cost"]), "0.064");
        assert_eq!(at(&data, &["physics_cost"]), "0.360");
        assert_eq!(at(&data, &["resource_cost"]), "0.500");
        let hull = open_sim_quote(&request(vec![asset([280; 4], 32, None)], 1.0));
        assert_eq!(at(&hull.unwrap_or(Llsd::Undef), &["physics_cost"]), "1.320");
        let detailed = [14_417, 3_779, 1_143, 280];
        let far = open_sim_quote(&request(vec![asset(detailed, 8, None)], 10.0));
        assert_eq!(
            at(&far.unwrap_or(Llsd::Undef), &["model_streaming_cost"]),
            "7.233"
        );
        assert_eq!(
            open_sim_quote(&request(vec![asset([280; 4], 0, None)], 1.0)),
            Err(Unquoted::Refused("Missing physics_convex block".to_owned()))
        );
        assert_eq!(
            open_sim_quote(&request(vec![vec![0, 37, 74]], 1.0)),
            Err(Unquoted::Refused("Invalid model data".to_owned()))
        );
        assert_eq!(
            open_sim_quote(&request(Vec::new(), 1.0)),
            Err(Unquoted::Refused("missing model information.".to_owned()))
        );
    }
}
