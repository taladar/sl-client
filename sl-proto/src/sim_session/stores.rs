//! What this simulator would answer with: the stores a driver seeds.
//!
//! Most of a simulator's answers come out of a world database this crate does
//! not model — the agent's inventory, the region's environment, an object's
//! media or costs, the people service's display names. A [`SimSession`]
//! serves each of them from a small store the driver fills before or between
//! sessions instead, and a handful of capabilities write back to theirs
//! (fixture state, not world authority) so that a follow-up read observes the
//! change. Those stores were twenty-three of [`SimSession`]'s fields,
//! interleaved with the live circuit's; they are [`ServingStores`] now.
//!
//! The two halves differ in lifetime and owner, which is why they are apart: a
//! store is the driver's, written before a request and read on one, and it
//! outlives the circuit (a teleport hands the same tree to the next session),
//! while the circuit state is the session's own and dies with it.
//!
//! What the type owns is the logic that reads or writes a store as a whole —
//! the environment's fallback from parcel to region to the agent's own, the
//! syntax id the feature document advertises, the picker's search, the cost
//! lookups. Telling the driver about a write ([`ServerEvent`](crate::ServerEvent))
//! stays on the session.
//!
//! [`SimSession`]: super::SimSession

use super::{
    AgentPreferences, AttachmentResourcesReport, DisplayName, EnvironmentSettings,
    EnvironmentUpdate, KeptMessage, LegacyMaterial, Llsd, MediaEntry, ObjectCost, ObjectMediaState,
    ObjectPermMasks, ObjectPhysicsData, ParcelScriptResources, RenderMaterialEntry,
    ResourceSummary, SelectedResourceCost, SimExperiences, SimInventoryTree, SimParcel, SimVoice,
    SimulatorFeatures, Wearable, behaviour::ParcelEnvironments,
};
use sl_types::key::{AgentKey, ObjectKey, ParcelKey};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// The `AgentPreferences` set a fresh session starts from — OpenSim's stored
/// defaults (`IAgentPreferencesService.cs`): hover height `0.0`, zero default
/// permission masks, access ceiling `"M"`, language `"en-us"` marked public,
/// and god level `0`. Every field is `Some` so the capability always echoes a
/// full set.
fn default_agent_preferences() -> AgentPreferences {
    AgentPreferences {
        hover_height: Some(0.0),
        default_object_perm_masks: Some(ObjectPermMasks {
            group: 0,
            everyone: 0,
            next_owner: 0,
        }),
        max_access_pref: Some("M".to_owned()),
        language: Some("en-us".to_owned()),
        language_is_public: Some(true),
        god_level: Some(0),
    }
}

/// The driver-seeded stores a [`SimSession`](super::SimSession) answers from.
#[derive(Debug)]
pub(super) struct ServingStores {
    /// The people-service display-name store the `GetDisplayNames` capability
    /// serves from, keyed by agent
    /// ([`SimSession::set_display_name`](super::SimSession::set_display_name)).
    pub(super) display_names: BTreeMap<AgentKey, DisplayName>,
    /// The agent's server-stored preferences, served and updated by the
    /// `AgentPreferences` capability
    /// ([`SimSession::agent_preferences`](super::SimSession::agent_preferences)).
    pub(super) agent_preferences: AgentPreferences,
    /// Instant messages stored while the agent was offline, awaiting the
    /// deliver-once `ReadOfflineMsgs` fetch
    /// ([`SimSession::take_offline_messages`](super::SimSession::take_offline_messages)).
    /// The one store a closed circuit lets go of: they were kept for this
    /// session to hand over.
    pub(super) offline_messages: Vec<KeptMessage>,
    /// The agent's L$ balance, where the grid this session imitates states
    /// one in its upload answers; see
    /// [`SimSession::set_money_balance`](super::SimSession::set_money_balance).
    pub(super) money_balance: Option<i64>,
    /// The agent's outfit as the grid last baked it; see
    /// [`SimSession::set_baked_outfit`](super::SimSession::set_baked_outfit).
    pub(super) baked_outfit: Option<crate::BakedOutfit>,
    /// The GLTF/legacy materials the `RenderMaterials` query serves, keyed by
    /// material id
    /// ([`SimSession::set_region_material`](super::SimSession::set_region_material)).
    pub(super) region_materials: BTreeMap<Uuid, LegacyMaterial>,
    /// The per-object media the `ObjectMedia` GET serves, keyed by object
    /// ([`SimSession::set_object_media`](super::SimSession::set_object_media)).
    pub(super) object_media: BTreeMap<ObjectKey, ObjectMediaState>,
    /// The agent's inventory tree the inventory capabilities
    /// (`FetchInventoryDescendents2`, `FetchInventory2`, `InventoryAPIv3`,
    /// `CreateInventoryCategory`) serve from
    /// ([`SimSession::agent_inventory_mut`](super::SimSession::agent_inventory_mut)).
    /// The AIS3 mutations apply to it, so follow-up fetches observe them.
    pub(super) agent_inventory: SimInventoryTree,
    /// What the simulator holds the agent to be wearing, and the serial it
    /// stamps that state with — the `AgentWearablesUpdate` an
    /// `AgentWearablesRequest` is answered from
    /// ([`set_agent_wearables`](Self::set_agent_wearables)). Held rather than
    /// derived from [`agent_inventory`](Self::agent_inventory) because a
    /// simulator holds it too: the outfit is appearance state the viewer
    /// updates with `AgentIsNowWearing`, and the Current Outfit Folder is the
    /// inventory record that shadows it.
    agent_wearables: (u32, Vec<Wearable>),
    /// The read-only shared-Library tree the `FetchLibDescendents2` /
    /// `FetchLib2` / `LibraryAPIv3` capabilities serve from
    /// ([`SimSession::library_inventory_mut`](super::SimSession::library_inventory_mut));
    /// the mutation caps never touch it (`LibraryAPIv3` is GET-only).
    pub(super) library_inventory: SimInventoryTree,
    /// The feature document the `SimulatorFeatures` capability serves. Its
    /// `lsl_syntax_id` is owned by
    /// [`set_lsl_syntax_document`](Self::set_lsl_syntax_document) so the
    /// advertised id always matches the served `LSLSyntax` document.
    simulator_features: SimulatorFeatures,
    /// The LSL syntax document the `LSLSyntax` capability serves, rendered
    /// once, and the id advertised for it; [`None`] serves an empty table.
    lsl_syntax: Option<(Uuid, Arc<str>)>,
    /// The environment settings the `ExtEnvironment` capability serves and
    /// updates, keyed by parcel id (`-1` = the region entry, seeded at
    /// construction and never removed; a parcel without its own entry falls
    /// back to the region's — SL parcels inherit the region environment).
    environments: BTreeMap<i32, EnvironmentSettings>,
    /// The agent's own environment, which the `ExtEnvironment` capability
    /// serves for the region and every parcel in place of theirs
    /// ([`SimSession::set_agent_environment`](super::SimSession::set_agent_environment));
    /// `None` for none.
    pub(super) agent_environment: Option<EnvironmentSettings>,
    /// The per-object costs the `GetObjectCost` capability serves, keyed by
    /// object ([`SimSession::set_object_cost`](super::SimSession::set_object_cost)).
    pub(super) object_costs: BTreeMap<ObjectKey, ObjectCost>,
    /// The per-object physics data the `GetObjectPhysicsData` capability
    /// serves, keyed by object
    /// ([`SimSession::set_object_physics`](super::SimSession::set_object_physics)).
    pub(super) object_physics: BTreeMap<ObjectKey, ObjectPhysicsData>,
    /// The per-object selection costs the `ResourceCostSelected` capability
    /// sums over, keyed by object
    /// ([`SimSession::set_selection_cost`](super::SimSession::set_selection_cost)).
    /// The request's roots/prims distinction validates the body but does not
    /// change the arithmetic — the driver stores whichever contributions it
    /// wants summed.
    pub(super) selection_costs: BTreeMap<ObjectKey, SelectedResourceCost>,
    /// The parcel-cover rectangles the `RemoteParcelRequest` capability
    /// resolves locations against
    /// ([`SimSession::add_parcel`](super::SimSession::add_parcel)); the first
    /// containing rectangle wins.
    pub(super) parcels: Vec<SimParcel>,
    /// The agent's scripted-attachment report the `AttachmentResources`
    /// capability serves
    /// ([`SimSession::set_attachment_resources`](super::SimSession::set_attachment_resources)).
    pub(super) attachment_resources: AttachmentResourcesReport,
    /// The parcel script-resource summary the `LandResources` follow-up
    /// summary GET serves
    /// ([`SimSession::set_land_resource_summary`](super::SimSession::set_land_resource_summary)).
    /// The POST's parcel id is validated but the stored report is served
    /// as-is — its scope is the driver's choice.
    pub(super) land_resource_summary: ResourceSummary,
    /// The per-parcel script-resource details the `LandResources` follow-up
    /// details GET serves
    /// ([`SimSession::set_land_resource_details`](super::SimSession::set_land_resource_details)).
    pub(super) land_resource_details: Vec<ParcelScriptResources>,
    /// The experience fixture set the thirteen experience capabilities serve
    /// from ([`SimSession::experiences_mut`](super::SimSession::experiences_mut)).
    /// The three mutating caps (`ExperiencePreferences`, `UpdateExperience`,
    /// the `RegionExperiences` POST) apply to it, so follow-up reads observe
    /// them.
    pub(super) experiences: SimExperiences,
    /// The voice signalling stub the three voice capabilities serve from
    /// ([`SimSession::voice_mut`](super::SimSession::voice_mut) to enable a
    /// backend and seed parcel channels; the live WebRTC connections are its
    /// mutable state).
    pub(super) voice: SimVoice,
}

impl Default for ServingStores {
    /// Empty stores, but for the three that always answer something: the
    /// region's default environment, OpenSim's default preferences, and an
    /// attachment report with nothing scripted.
    fn default() -> Self {
        Self {
            display_names: BTreeMap::new(),
            agent_preferences: default_agent_preferences(),
            offline_messages: Vec::new(),
            money_balance: None,
            baked_outfit: None,
            region_materials: BTreeMap::new(),
            object_media: BTreeMap::new(),
            agent_inventory: SimInventoryTree::default(),
            agent_wearables: (0, Vec::new()),
            library_inventory: SimInventoryTree::default(),
            simulator_features: SimulatorFeatures::default(),
            lsl_syntax: None,
            environments: BTreeMap::from([(-1, EnvironmentSettings::default_region())]),
            agent_environment: None,
            object_costs: BTreeMap::new(),
            object_physics: BTreeMap::new(),
            selection_costs: BTreeMap::new(),
            parcels: Vec::new(),
            attachment_resources: AttachmentResourcesReport::nothing_scripted(),
            land_resource_summary: ResourceSummary::default(),
            land_resource_details: Vec::new(),
            experiences: SimExperiences::default(),
            voice: SimVoice::default(),
        }
    }
}

impl ServingStores {
    /// The display-name records matching `names`, at most `page_size` of them
    /// in the store's (id) order — the `AvatarPickerSearch` capability's
    /// lookup.
    ///
    /// Searching the **username and display name** next to the legacy name is
    /// the whole point of the modern picker; the legacy UDP one knew only the
    /// legacy name. The query is tokenised on whitespace and **every** token
    /// must appear somewhere in a record's searchable text, so `"marina
    /// vector"` finds `marina.vector` — the client turns a typed `.` into a
    /// space before sending, and this normalises the stored side the same way.
    /// A blank query matches nobody rather than everybody.
    pub(super) fn search_display_names(&self, names: &str, page_size: u32) -> Vec<DisplayName> {
        let needle = names.to_lowercase();
        let tokens: Vec<&str> = needle.split_whitespace().collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        self.display_names
            .values()
            .filter(|name| {
                let haystack = format!(
                    "{} {} {} {}",
                    name.username, name.display_name, name.legacy_first_name, name.legacy_last_name
                )
                .to_lowercase()
                .replace('.', " ");
                tokens.iter().all(|token| haystack.contains(token))
            })
            .take(usize::try_from(page_size).unwrap_or(usize::MAX))
            .cloned()
            .collect()
    }

    /// Merges an `AgentPreferences` update into the stored set: each `Some`
    /// field overwrites the stored value. `god_level` is ignored — it is
    /// reply-only (the grid reports the agent's administrative level; clients
    /// cannot set it).
    pub(super) fn merge_agent_preferences(&mut self, update: &AgentPreferences) {
        let stored = &mut self.agent_preferences;
        if let Some(hover_height) = update.hover_height {
            stored.hover_height = Some(hover_height);
        }
        if let Some(masks) = update.default_object_perm_masks {
            stored.default_object_perm_masks = Some(masks);
        }
        if let Some(max_access_pref) = &update.max_access_pref {
            stored.max_access_pref = Some(max_access_pref.clone());
        }
        if let Some(language) = &update.language {
            stored.language = Some(language.clone());
        }
        if let Some(language_is_public) = update.language_is_public {
            stored.language_is_public = Some(language_is_public);
        }
    }

    /// Takes `amount` L$ from the balance, where one is kept.
    pub(super) fn charge(&mut self, amount: i32) {
        if let Some(balance) = self.money_balance {
            self.money_balance = Some(balance.saturating_sub(i64::from(amount)));
        }
    }

    /// The materials the `RenderMaterials` query asks for: the subset of the
    /// store whose ids are in `ids`, or — when `ids` is empty (the "fetch all
    /// region materials" form) — every stored material. Unknown ids are
    /// omitted.
    pub(super) fn region_materials(&self, ids: &[Uuid]) -> Vec<RenderMaterialEntry> {
        let entry = |(id, material): (&Uuid, &LegacyMaterial)| RenderMaterialEntry {
            material_id: *id,
            material: material.clone(),
        };
        if ids.is_empty() {
            return self.region_materials.iter().map(entry).collect();
        }
        ids.iter()
            .filter_map(|id| self.region_materials.get_key_value(id).map(entry))
            .collect()
    }

    /// Stores an object's new per-face media under `version`.
    pub(super) fn update_object_media(
        &mut self,
        object_id: ObjectKey,
        version: String,
        faces: Vec<Option<MediaEntry>>,
    ) {
        let _previous = self
            .object_media
            .insert(object_id, ObjectMediaState { version, faces });
    }

    /// Advances an object's media version to `version` after a navigation,
    /// creating an empty media record for an object the store does not know.
    pub(super) fn advance_object_media(&mut self, object_id: ObjectKey, version: String) {
        self.object_media
            .entry(object_id)
            .or_insert_with(|| ObjectMediaState {
                version: String::new(),
                faces: Vec::new(),
            })
            .version = version;
    }

    /// What the simulator holds this agent to be wearing, and the serial that
    /// state carries.
    pub(super) fn agent_wearables(&self) -> (u32, &[Wearable]) {
        let (serial, ref wearables) = self.agent_wearables;
        (serial, wearables)
    }

    /// Replaces what the simulator holds this agent to be wearing, advancing
    /// the serial: a receiver drops an update whose serial is not newer than
    /// the last it applied, so a change that kept it would be ignored.
    pub(super) fn set_agent_wearables(&mut self, wearables: Vec<Wearable>) {
        let (serial, _previous) = &self.agent_wearables;
        self.agent_wearables = (serial.saturating_add(1), wearables);
    }

    /// Replaces the feature document, keeping the syntax id a stored syntax
    /// document advertises in place of the document's own.
    pub(super) fn set_simulator_features(&mut self, mut features: SimulatorFeatures) {
        if let Some((id, _document)) = &self.lsl_syntax {
            features.lsl_syntax_id = Some(*id);
        }
        self.simulator_features = features;
    }

    /// The feature document the `SimulatorFeatures` capability serves.
    pub(super) const fn simulator_features(&self) -> &SimulatorFeatures {
        &self.simulator_features
    }

    /// Replaces the LSL syntax document and advertises `syntax_id` for it in
    /// the feature document.
    pub(super) fn set_lsl_syntax_document(&mut self, syntax_id: Uuid, document: Arc<str>) {
        self.simulator_features.lsl_syntax_id = Some(syntax_id);
        self.lsl_syntax = Some((syntax_id, document));
    }

    /// The LSL syntax document the `LSLSyntax` capability serves, or [`None`]
    /// when none was set.
    pub(super) fn lsl_syntax_document(&self) -> Option<&str> {
        self.lsl_syntax.as_ref().map(|(_id, document)| &**document)
    }

    /// Stores (or replaces) the environment for `environment.parcel_id`.
    pub(super) fn set_environment(&mut self, environment: EnvironmentSettings) {
        let _previous = self.environments.insert(environment.parcel_id, environment);
    }

    /// Forgets a parcel's own environment. The region entry (`-1`) stays: it
    /// is the bottom of the fallback chain.
    pub(super) fn forget_environment(&mut self, parcel_id: i32) {
        if parcel_id != -1 {
            drop(self.environments.remove(&parcel_id));
        }
    }

    /// The environment stored for `parcel_id` (`-1` = the region), or
    /// [`None`] for a parcel with none of its own.
    pub(super) fn stored_environment(&self, parcel_id: i32) -> Option<&EnvironmentSettings> {
        self.environments.get(&parcel_id)
    }

    /// The environment served for `parcel_id`: its own entry when one is
    /// stored, else the region entry (parcels inherit the region
    /// environment). The region entry is seeded at construction and never
    /// removed; the final fallback only fires if it were somehow displaced,
    /// and serves a fresh default rather than panicking.
    pub(super) fn environment(&self, parcel_id: i32) -> EnvironmentSettings {
        self.environments
            .get(&parcel_id)
            .or_else(|| self.environments.get(&-1))
            .cloned()
            .unwrap_or_else(EnvironmentSettings::default_region)
    }

    /// The `ExtEnvironment` reply body for `parcel_id` as things stand: the
    /// agent's own environment where it has one, else the parcel's own (when
    /// `parcels` serves it), else — for a parcel that has none — the
    /// `is_default` body both grids answer with, which carries no day cycle.
    ///
    /// Every body names `region_id`, whatever id the stored settings carried:
    /// a viewer drops a reply naming another region as a leftover from the one
    /// it left, and a driver may store settings recorded somewhere else.
    pub(super) fn environment_body(
        &self,
        parcel_id: i32,
        region_id: Uuid,
        parcels: ParcelEnvironments,
    ) -> Llsd {
        if let Some(own) = &self.agent_environment {
            let mut own = own.clone();
            own.parcel_id = parcel_id;
            own.region_id = region_id;
            return crate::session::environment_to_llsd(&own);
        }
        if parcel_id == -1
            || (parcels == ParcelEnvironments::Served && self.environments.contains_key(&parcel_id))
        {
            let mut served = self.environment(parcel_id);
            served.region_id = region_id;
            return crate::session::environment_to_llsd(&served);
        }
        let region = self.environment(-1);
        crate::session::inheriting_environment_to_llsd(
            parcel_id,
            region_id,
            &region.track_altitudes,
        )
    }

    /// Applies an `ExtEnvironment` PUT: merges the update's `Some` fields over
    /// the effective settings for `parcel_id` (a wholesale day-cycle
    /// replacement), bumps `env_version`, stores the result under
    /// `parcel_id` and returns it.
    pub(super) fn apply_environment_update(
        &mut self,
        parcel_id: i32,
        update: &EnvironmentUpdate,
    ) -> EnvironmentSettings {
        let mut environment = self.environment(parcel_id);
        environment.parcel_id = parcel_id;
        if let Some(day_length) = update.day_length {
            environment.day_length = day_length;
        }
        if let Some(day_offset) = update.day_offset {
            environment.day_offset = day_offset;
        }
        if let Some(track_altitudes) = update.track_altitudes {
            environment.track_altitudes = track_altitudes;
        }
        if let Some(day_cycle) = &update.day_cycle {
            environment.day_cycle = day_cycle.clone();
        }
        environment.flags = update.flags;
        environment.env_version = environment.env_version.saturating_add(1);
        let _previous = self.environments.insert(parcel_id, environment.clone());
        environment
    }

    /// Applies an `ExtEnvironment` DELETE and returns the settings now in
    /// force at `parcel_id`.
    ///
    /// The **region** entry is replaced by the default rather than removed,
    /// and its version bumped: it is the bottom of the fallback chain, so
    /// forgetting it would leave nothing to serve. A parcel entry simply goes,
    /// which is the whole point of the verb.
    pub(super) fn reset_environment(&mut self, parcel_id: i32) -> EnvironmentSettings {
        if parcel_id == -1 {
            let version = self.environment(-1).env_version.saturating_add(1);
            let mut region = EnvironmentSettings {
                env_version: version,
                ..EnvironmentSettings::default_region()
            };
            region.parcel_id = -1;
            drop(self.environments.insert(-1, region));
        } else {
            drop(self.environments.remove(&parcel_id));
        }
        self.environment(parcel_id)
    }

    /// The stored costs for the requested objects, in request order. Unknown
    /// ids are omitted — the capability's "no such object" signal.
    pub(super) fn object_costs(&self, ids: &[ObjectKey]) -> Vec<(ObjectKey, ObjectCost)> {
        ids.iter()
            .filter_map(|id| self.object_costs.get(id).map(|cost| (*id, cost.clone())))
            .collect()
    }

    /// The stored physics data for the requested objects, in request order.
    /// Unknown ids are omitted — the capability's "no such object" signal.
    pub(super) fn object_physics(&self, ids: &[ObjectKey]) -> Vec<(ObjectKey, ObjectPhysicsData)> {
        ids.iter()
            .filter_map(|id| self.object_physics.get(id).map(|data| (*id, *data)))
            .collect()
    }

    /// The component-wise sum of the stored selection costs of the requested
    /// objects; unknown ids contribute zero.
    pub(super) fn selection_cost(&self, ids: &[ObjectKey]) -> SelectedResourceCost {
        ids.iter()
            .filter_map(|id| self.selection_costs.get(id))
            .fold(SelectedResourceCost::default(), |sum, cost| {
                SelectedResourceCost {
                    physics: sum.physics + cost.physics,
                    streaming: sum.streaming + cost.streaming,
                    simulation: sum.simulation + cost.simulation,
                }
            })
    }

    /// The parcel covering the region-local point (`x`, `y`): the first stored
    /// rectangle containing it, `[west, east) × [south, north)`.
    pub(super) fn parcel_at(&self, x: f32, y: f32) -> Option<ParcelKey> {
        self.parcels
            .iter()
            .find(|parcel| {
                parcel.west <= x && x < parcel.east && parcel.south <= y && y < parcel.north
            })
            .map(|parcel| parcel.parcel_id)
    }
}

#[cfg(test)]
mod tests {
    use super::ServingStores;
    use crate::sim_session::SimParcel;
    use crate::sim_session::behaviour::ParcelEnvironments;
    use crate::types::EnvironmentSettings;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_types::key::{ObjectKey, ParcelKey};
    use sl_wire::{SelectedResourceCost, SimulatorFeatures};
    use std::sync::Arc;
    use uuid::Uuid;

    /// An environment stored for `parcel_id`, told apart by its day length.
    fn environment(parcel_id: i32, day_length: i32) -> EnvironmentSettings {
        EnvironmentSettings {
            parcel_id,
            day_length,
            ..EnvironmentSettings::default_region()
        }
    }

    #[test]
    fn a_parcel_without_its_own_environment_is_served_the_regions() {
        let mut stores = ServingStores::default();
        stores.set_environment(environment(-1, 7_200));
        stores.set_environment(environment(5, 3_600));
        assert_eq!(stores.environment(5).day_length, 3_600);
        assert_eq!(stores.environment(6).day_length, 7_200);
        stores.forget_environment(5);
        assert_eq!(stores.environment(5).day_length, 7_200);
        // The region entry is the bottom of the chain and is never forgotten.
        stores.forget_environment(-1);
        assert_eq!(
            stores.stored_environment(-1).map(|e| e.day_length),
            Some(7_200)
        );
    }

    #[test]
    fn resetting_the_region_bumps_its_version_and_a_parcel_simply_goes() {
        let mut stores = ServingStores::default();
        let before = stores.environment(-1).env_version;
        stores.set_environment(environment(5, 3_600));
        let parcel = stores.reset_environment(5);
        assert!(stores.stored_environment(5).is_none());
        assert_eq!(parcel.parcel_id, -1);
        let region = stores.reset_environment(-1);
        assert_eq!(region.env_version, before.saturating_add(1));
    }

    #[test]
    fn the_environment_body_names_this_region_and_obeys_the_parcel_knob() {
        let region_id = Uuid::from_u128(0xBEEF);
        let mut stores = ServingStores::default();
        stores.set_environment(EnvironmentSettings {
            region_id: Uuid::from_u128(1),
            ..environment(5, 3_600)
        });
        let served = stores.environment_body(5, region_id, ParcelEnvironments::Served);
        let inherited = stores.environment_body(5, region_id, ParcelEnvironments::Inherited);
        assert!(format!("{served:?}").contains(&region_id.to_string()));
        assert!(!format!("{served:?}").contains(&Uuid::from_u128(1).to_string()));
        assert_ne!(served, inherited);
        // A parcel with nothing of its own is answered the same either way.
        assert_eq!(
            stores.environment_body(6, region_id, ParcelEnvironments::Served),
            stores.environment_body(6, region_id, ParcelEnvironments::Inherited)
        );
    }

    #[test]
    fn the_advertised_syntax_id_follows_the_document_whichever_is_set_first() {
        let syntax_id = Uuid::from_u128(42);
        let mut stores = ServingStores::default();
        stores.set_lsl_syntax_document(syntax_id, Arc::from("<llsd/>"));
        stores.set_simulator_features(SimulatorFeatures {
            lsl_syntax_id: Some(Uuid::from_u128(1)),
            ..SimulatorFeatures::default()
        });
        assert_eq!(stores.simulator_features().lsl_syntax_id, Some(syntax_id));
        assert_eq!(stores.lsl_syntax_document(), Some("<llsd/>"));
        let mut fresh = ServingStores::default();
        fresh.set_simulator_features(SimulatorFeatures::default());
        fresh.set_lsl_syntax_document(syntax_id, Arc::from(""));
        assert_eq!(fresh.simulator_features().lsl_syntax_id, Some(syntax_id));
    }

    #[test]
    fn a_parcel_rectangle_holds_its_west_and_south_edges_only() {
        let mut stores = ServingStores::default();
        let first = ParcelKey::from(Uuid::from_u128(1));
        let second = ParcelKey::from(Uuid::from_u128(2));
        stores.parcels.push(SimParcel {
            parcel_id: first,
            west: 0.0,
            south: 0.0,
            east: 128.0,
            north: 256.0,
        });
        stores.parcels.push(SimParcel {
            parcel_id: second,
            west: 0.0,
            south: 0.0,
            east: 256.0,
            north: 256.0,
        });
        assert_eq!(stores.parcel_at(0.0, 0.0), Some(first));
        assert_eq!(stores.parcel_at(128.0, 10.0), Some(second));
        assert_eq!(stores.parcel_at(256.0, 10.0), None);
    }

    #[test]
    fn selection_costs_sum_the_known_objects_only() {
        let mut stores = ServingStores::default();
        let a = ObjectKey::from(Uuid::from_u128(1));
        let b = ObjectKey::from(Uuid::from_u128(2));
        let cost = SelectedResourceCost {
            physics: 1.0,
            streaming: 2.0,
            simulation: 0.5,
        };
        let _a = stores.selection_costs.insert(a, cost);
        let _b = stores.selection_costs.insert(b, cost);
        assert_eq!(
            stores.selection_cost(&[a, b, ObjectKey::from(Uuid::from_u128(3))]),
            SelectedResourceCost {
                physics: 2.0,
                streaming: 4.0,
                simulation: 1.0,
            }
        );
    }

    #[test]
    fn every_wearables_change_advances_the_serial() {
        let mut stores = ServingStores::default();
        assert_eq!(stores.agent_wearables().0, 0);
        stores.set_agent_wearables(Vec::new());
        stores.set_agent_wearables(Vec::new());
        assert_eq!(stores.agent_wearables().0, 2);
    }

    #[test]
    fn a_charge_comes_off_a_kept_balance_and_keeps_none_absent() {
        let mut stores = ServingStores::default();
        stores.charge(10);
        assert_eq!(stores.money_balance, None);
        stores.money_balance = Some(25);
        stores.charge(10);
        assert_eq!(stores.money_balance, Some(15));
    }
}
