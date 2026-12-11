//! Content fixtures: typed builders for the world a fake region shows, and
//! the named [`catalogue()`] every consumer of the fake grid loads.
//!
//! [`Scenario`] is the raw content model — a setup closure, an asset store, a
//! [`SceneFixtures`] — and says nothing about *what* the content is. A
//! [`RegionFixture`] is one region's content as a value: its objects, the
//! assets those objects reference, the legacy materials and per-face media
//! their faces name, its environment and its ground. [`into_region`] turns it
//! into the [`RegionConfig`] a grid is built from, wiring each piece to the
//! surface that serves it.
//!
//! [`scenarios`] names the scenes: `stock`, `catalogue`, and whatever comes
//! next. A harness selects one by name rather than by rebuilding a region
//! itself, which is what lets two viewers agree on which scene they
//! photographed.
//!
//! [`into_region`]: RegionFixture::into_region

pub mod arrival;
pub mod border;
pub mod catalogue;
pub mod closed_parcel;
pub mod directory;
pub mod far_floor;
pub mod npcs;
pub mod prims;
pub mod sandbox;
pub mod scenarios;
pub mod scripted_avatar;
pub mod scripts_scene;

use std::sync::Arc;

use sl_proto::{EnvironmentSettings, InMemoryAssetSource, RegionLocalParcelId, SimSession};
use sl_types::key::ObjectKey;
use sl_wire::{LegacyMaterial, MediaEntry};

use crate::runtime::RegionConfig;
use crate::scenario::{HeldObject, Scenario};
use crate::terrain::TerrainFixture;
use crate::timeline::Timeline;
use crate::world::SceneFixtures;

pub use arrival::arrival;
pub use border::border;
pub use catalogue::{CatalogueEntry, catalogue};
pub use far_floor::far_floor;
pub use npcs::{NpcAppearance, NpcBake, NpcFixture};
pub use prims::{
    DEFAULT_FACE_COUNT, FaceStyle, PrimFixture, SculptKind, blank_texture, linkset, sculpt_shape,
};
pub use scenarios::{Landmark, NamedScenario};

/// Everything one fake region shows, as a value.
///
/// Each field is served by a different surface — objects and parcels over UDP,
/// assets over `GetTexture`/`GetMesh2`/`ViewerAsset`, materials over
/// `RenderMaterials`, media over `ObjectMedia`, the environment over
/// `ExtEnvironment`, the ground as `LayerData` and the estate RAW download, the
/// timeline by its own per-session runner — and
/// [`into_region`](Self::into_region) is the one place that knows which goes
/// where. A fixture therefore describes content, not plumbing.
#[derive(Debug, Clone, Default)]
pub struct RegionFixture {
    /// The parcels and objects pushed at an arriving agent and replayed on
    /// request.
    pub world: SceneFixtures,
    /// The binary assets the objects reference: textures, sculpt maps, meshes,
    /// GLTF materials. Folded into the grid-wide store when the grid starts
    /// (`assets.rs`) — a fixture states what its content needs, and every
    /// region then serves it.
    pub assets: InMemoryAssetSource,
    /// The legacy (`LLMaterial`) materials the object faces name, by material
    /// id — what the `RenderMaterials` capability answers with.
    pub materials: Vec<(uuid::Uuid, LegacyMaterial)>,
    /// The per-face media (MOAP) of the objects that have any, a record a
    /// face — what the `ObjectMedia` capability answers with, under the
    /// version in the object's `MediaURL` (one is given to an object that
    /// states none). The region's state from then on: a viewer's `UPDATE`
    /// and navigation change it for everybody.
    pub media: Vec<(ObjectKey, Vec<Option<MediaEntry>>)>,
    /// The region's environment (day cycle, day length, sky altitudes), or
    /// `None` for the session's stock four-hour day.
    pub environment: Option<EnvironmentSettings>,
    /// The environments parcels have of their own, each naming its parcel in
    /// its `parcel_id`; served over `ExtEnvironment` for that parcel in place
    /// of the `is_default` answer. Add one with
    /// [`give_parcel_environment`](Self::give_parcel_environment), which also
    /// tells the parcel's record.
    pub parcel_environments: Vec<EnvironmentSettings>,
    /// The region's ground.
    pub terrain: TerrainFixture,
    /// What happens to a session in this region because **time passed**
    /// ([`crate::timeline`]). Empty for a fixture that is only a scene.
    ///
    /// A fixture describes a region's content, and a script is content: "the
    /// prim over there moves two seconds after you arrive" is as much a
    /// property of the scene as where the prim is.
    pub timeline: Timeline,
    /// The objects the region's prims hold for their scripts to rez
    /// ([`HeldObject`]).
    pub held_objects: Vec<HeldObject>,
}

impl RegionFixture {
    /// An empty fixture: no parcels, no objects, no assets, the stock ground.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives the parcel `parcel` an environment of its own: `environment`
    /// served for it, and the parcel's record carrying its version, which is
    /// what a viewer reads to decide whether to ask. Whether the region
    /// serves it is the estate's ([`SceneFixtures::allow_parcel_environments`]).
    pub fn give_parcel_environment(
        &mut self,
        parcel: RegionLocalParcelId,
        mut environment: EnvironmentSettings,
    ) {
        environment.parcel_id = parcel.0;
        if let Some(record) = self.world.parcel_mut(parcel) {
            record.parcel_environment_version = environment.env_version;
        }
        self.parcel_environments
            .retain(|other| other.parcel_id != environment.parcel_id);
        self.parcel_environments.push(environment);
    }

    /// The fixture as a [`Scenario`]: the world as it is, the assets plus
    /// every NPC's bakes (which the builder then folds into the grid-wide
    /// store), the region's materials and object media kept with its world,
    /// and a setup hook that installs the environment on every fresh session.
    ///
    /// An NPC's baked textures are registered here rather than by the caller
    /// because the appearance already names their ids — the fixture describes
    /// the avatar, and this is the one place that knows a bake is fetched over
    /// `GetTexture` like any other texture.
    ///
    /// The ground is **not** carried here — it belongs to the region, not to
    /// its scenario — so a caller that only wants a scenario keeps whatever
    /// terrain its [`RegionConfig`] already names.
    /// [`into_region`](Self::into_region) sets both.
    #[must_use]
    pub fn into_scenario(self) -> Scenario {
        // Materials and media on a prim are the region's, held with the prim
        // itself.
        let mut world = self.world;
        world.materials.extend(self.materials);
        crate::object_media::seed(&mut world, &self.media);
        let environment = self.environment;
        let parcel_environments = self.parcel_environments;
        // Start from the stock asset store, not an empty one. It carries the
        // built-in library textures every viewer asks any grid for -- the sun
        // and moon discs, the cloud, water normals, the default prim texture,
        // the terrain details -- which are not fixture content and which a
        // fixture has no business dropping. Without them the ground shades
        // flat, the sky has no sun in it, and each missing id burns its whole
        // retry budget on every arrival, so the scene never goes quiet and a
        // capture harness waiting for quiescence always times out.
        //
        // The fixture's own assets are inserted over the top, so a fixture that
        // deliberately replaces a built-in still wins.
        let mut assets = crate::scenario::default_assets();
        for (key, bytes) in self.assets.iter() {
            let _previous = assets.insert(key, bytes.to_vec());
        }
        for npc in &world.npcs {
            for (key, bytes) in npc.bake_assets() {
                let _previous = assets.insert(key, bytes);
            }
        }
        let npc_identities = world
            .npcs
            .iter()
            .map(|npc| npc.identity.display_name_record())
            .collect::<Vec<_>>();
        Scenario {
            setup: Arc::new(move |sim: &mut SimSession, now| {
                // A fixture describes a region's *objects*, not the account
                // logging in and not the region's civic furniture, so it is
                // layered on top of the stock session seeding rather than
                // replacing it. Skipping this used to leave the agent with an
                // empty inventory, and a login response with no
                // `inventory-root` is one no viewer descended from the Linden
                // client will accept: its success check requires a usable
                // inventory root, so the login is refused after otherwise
                // succeeding. The objects and assets below still replace the
                // stock ones, which is what "replaces region content" means.
                crate::scenario::default_setup(sim, now);

                // Every NPC the fixture rezzes needs a people-service record,
                // or its name tag renders as `(???) (???)` — the id lands in
                // the `GetDisplayNames` reply's `bad_ids` and the viewer caches
                // that for an hour.
                for npc in &npc_identities {
                    sim.set_display_name(npc.clone());
                }

                if let Some(environment) = environment.clone() {
                    sim.set_environment(stamped_for(environment, sim.region_id()));
                }
                for environment in &parcel_environments {
                    sim.set_environment(stamped_for(environment.clone(), sim.region_id()));
                }
            }),
            // The identity half of the stock seeding, for the same reason the
            // setup above layers on `default_setup`: a fixture describes a
            // region's objects, not what the account logging in owns, so the
            // agent's own experience lists are the stock ones here too.
            setup_for_agent: Some(Arc::new(crate::scenario::default_agent_setup)),
            assets,
            world,
            timeline: self.timeline,
            held_objects: self.held_objects,
            ..Scenario::empty()
        }
    }

    /// The fixture as a whole region: `base` with the fixture's ground and its
    /// [`into_scenario`](Self::into_scenario) scenario.
    ///
    /// This is what a test hands [`FakeGridBuilder::region`], and it is the
    /// only call that wires every piece of the fixture to the surface serving
    /// it.
    ///
    /// [`FakeGridBuilder::region`]: crate::FakeGridBuilder::region
    #[must_use]
    pub fn into_region(self, base: RegionConfig) -> RegionConfig {
        let terrain = self.terrain.clone();
        RegionConfig {
            terrain,
            scenario: Some(self.into_scenario()),
            ..base
        }
    }
}

/// An environment record stamped with the session's region id when it carries
/// none of its own — the same fill-in the region config's environment gets.
fn stamped_for(environment: EnvironmentSettings, region_id: uuid::Uuid) -> EnvironmentSettings {
    if environment.region_id.is_nil() {
        EnvironmentSettings {
            region_id,
            ..environment
        }
    } else {
        environment
    }
}

#[cfg(test)]
mod test {
    use pretty_assertions::assert_eq;
    use sl_proto::{AssetKey, RegionLocalObjectId};

    use super::*;

    /// The pieces a fixture carries reach the surfaces that serve them: the
    /// materials into the region's world, the world and assets straight onto
    /// the scenario, and the ground onto the region.
    #[expect(
        clippy::float_cmp,
        reason = "the flat ground returns the exactly-representable height it \
                  was built with, so exact equality is the test"
    )]
    #[test]
    fn a_region_fixture_wires_every_piece_to_its_surface() {
        let material_id = uuid::Uuid::from_u128(0xAA);
        let object = ObjectKey::from(uuid::Uuid::from_u128(0xBB));
        let asset = AssetKey::from(uuid::Uuid::from_u128(0xCC));
        let fixture = RegionFixture {
            assets: InMemoryAssetSource::new().with_asset(asset, vec![1, 2, 3]),
            materials: vec![(material_id, catalogue::legacy_material())],
            media: vec![(object, vec![None])],
            terrain: TerrainFixture::flat(33.0),
            ..RegionFixture::new()
        };
        let region = fixture.into_region(crate::RegionConfig::default());
        assert_eq!(region.terrain.height_at(10.0, 10.0), 33.0);
        assert!(
            region
                .scenario
                .as_ref()
                .is_some_and(|scenario| scenario.assets.contains(asset)),
            "the fixture's assets are not on the scenario"
        );
        assert!(
            region
                .scenario
                .is_some_and(|scenario| scenario.world.materials.contains_key(&material_id)),
            "the fixture's materials are not the region's"
        );
    }

    /// A fixture's world objects survive the conversion, which is what an
    /// arriving agent is actually shown.
    #[test]
    fn a_region_fixture_keeps_its_objects() {
        let mut world = SceneFixtures::new();
        world.objects.push(
            PrimFixture::boxed(
                RegionLocalObjectId(7),
                ObjectKey::from(uuid::Uuid::from_u128(7)),
                sl_types::key::AgentKey::from(uuid::Uuid::from_u128(1)),
                sl_types::lsl::Vector {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                },
                sl_types::lsl::Vector {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            )
            .build(),
        );
        let scenario = RegionFixture {
            world,
            ..RegionFixture::new()
        }
        .into_scenario();
        assert_eq!(scenario.world.objects.len(), 1);
    }
}
