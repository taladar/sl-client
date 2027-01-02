//! End-to-end tests for what one viewer's windows show and refuse on the fake
//! grid, through the automation driver alone, on both backends
//! ([[test-e2e-sweep-single-viewer-ui]]):
//!
//! - the notecard and script windows' text bodies grow with the window when
//!   it is resized;
//! - each material edits in a window of its own: an unsaved edit survives a
//!   second material opening and a re-open, Save reports where it was pressed,
//!   and a saved material re-opens as saved;
//! - each worn wearable edits in a window of its own: an unsaved slider move
//!   survives a second wearable opening and a re-open, and Save reports in
//!   the window that saved;
//! - the Build window's material controls grey on a prim the agent may not
//!   modify, and stay live on one it may;
//! - each object's contents open in a window of their own: each lists its own
//!   object, a pick in one is not a pick in the other, a double-click opens
//!   the notecard out of its own object, and closing one leaves the other;
//! - About Region's Experiences tab pins the estate's default experience to
//!   the Key list with no Remove, two About Region windows on two regions each
//!   get a picker of their own and only the one that asked takes the pick, and
//!   a picker closes with its window;
//! - on a grid with no experiences, About Region's Experiences tab shows a
//!   note in place of its lists, and the Experiences window and its search say
//!   experiences are not available instead of waiting;
//! - an experience's profile shows the word Second Life stores for a home
//!   location, and a group's experience its Group row;
//! - a sky editor with unsaved changes asks before its ✕ closes it;
//! - every clothing layer in the inventory shows its own icon;
//! - About Landmark, opened from an inventory landmark, fills every row, shows
//!   the parcel's snapshot, copies its SLURL and commits a title and notes
//!   edit to the grid;
//! - the About window's simulator line names each region's own simulator
//!   across a teleport;
//! - the search window says why it shows nothing: a too-short text refused,
//!   a search the grid never answers; and on a live grid it names a land
//!   row's type and pages an "Any" places search; and no search asks for a
//!   rating above the content rating preference, which disables its boxes;
//! - a border shut because of the next region's rating offers to change that
//!   preference, which then opens it, and a teleport offer into such a region
//!   offers the same before it is taken;
//! - a region restart notice, in either grid's form, opens one countdown card
//!   in place of its alert, which counts down and closes when the restart is
//!   cancelled;
//! - About Region's Access tab shows a ban's banner, which only the
//!   `EstateAccess` capability tells;
//! - About Region's Terrain tab lets the region's owner download and upload
//!   its RAW heightmap through the file chooser, bake after confirming, and
//!   asks before applying an inverted elevation range — and greys the owner's
//!   buttons for an estate manager who does not own the region; on a region
//!   whose slots are materials it switches to its PBR variant and writes the
//!   materials and their transforms;
//! - the balance shows each grid's currency symbol, a Second Life payment
//!   reply raises a payment notice and OpenSim's message box the system tip.

#[cfg(test)]
mod test {
    use core::time::Duration;
    use std::sync::Arc;

    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{Bounds, InventoryRoot, Locator, NodeState, Probe, Role};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::scenario::{Scenario, class_folder};
    use sl_fake_grid::{ImitatedGrid, RegionConfig};
    use sl_proto::{
        AgentKey, AssetKey, AssetType, DirFindFlags, GroupKey, ImDialog, InstantMessage,
        InventoryItem, InventoryKey, InventoryType, LandArea, LindenAmount, Maturity, MoneyBalance,
        MoneyTransaction, ObjectKey, OwnerKey, Permissions, Permissions5, RegionCoordinates,
        RegionLocalObjectId, ServerEvent, TextureKey, Uuid, WearableType, landmark_to_wire,
    };
    use sl_test_assets::inventory::fixture_id;
    use sl_viewer_driver::{UiLocator, Viewer};
    use tokio::sync::broadcast;

    use crate::two_avatars::test as two_avatars;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// How long a teleport may take, handover included.
    const TELEPORT: Duration = Duration::from_secs(120);

    /// A stage for `name` with the one viewer `Alpha`.
    fn stage(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
    }

    // ---- The seeded home region -------------------------------------------

    /// The home region's id, fixed so a landmark can name it and a window
    /// keyed by it can be found.
    const HOME_ID: u128 = 0x57A6_E000_0000_0000_0000_0000_0000_0001;

    /// The neighbour region's id.
    const NEIGHBOUR_ID: u128 = 0x57A6_E000_0000_0000_0000_0000_0000_0002;

    /// The neighbour region's name.
    const NEIGHBOUR: &str = "Neighbour";

    /// The notecard the agent owns, and may edit.
    const NOTECARD: (u128, &str) = (0x57A6_E1E0_0001, "Stage Notecard");

    /// The script the agent owns.
    const SCRIPT: (u128, &str) = (0x57A6_E1E0_0002, "Stage Script");

    /// The landmark the agent owns, onto the home region.
    const LANDMARK: (u128, &str) = (0x57A6_E1E0_0003, "Stage Landmark");

    /// The first material the agent owns, on the stock material asset.
    const MATERIAL_A: (u128, &str) = (0x57A6_E1E0_0004, "Stage Material A");

    /// The second material the agent owns, on an asset of its own.
    const MATERIAL_B: (u128, &str) = (0x57A6_E1E0_0005, "Stage Material B");

    /// The second material's asset.
    const MATERIAL_B_ASSET: u128 = 0x57A6_E1A5_0005;

    /// The landmark's asset: the home region at [`LANDMARK_AT`].
    const LANDMARK_ASSET: u128 = 0x57A6_E1A5_0003;

    /// Where the landmark points, region-local.
    const LANDMARK_AT: (f32, f32, f32) = (100.0, 90.0, 25.0);

    /// The clothing layers the inventory holds one item of each of, and the
    /// glyph each shows (`inventory.rs`'s `wearable_icon`).
    const LAYERS: [(WearableType, &str); 13] = [
        (WearableType::Shirt, "\u{1f455}"),
        (WearableType::Pants, "\u{1f456}"),
        (WearableType::Shoes, "\u{1f45f}"),
        (WearableType::Socks, "\u{1f9e6}"),
        (WearableType::Jacket, "\u{1f9e5}"),
        (WearableType::Gloves, "\u{1f9e4}"),
        (WearableType::Undershirt, "\u{1f3bd}"),
        (WearableType::Underpants, "\u{1fa72}"),
        (WearableType::Skirt, "\u{1f457}"),
        (WearableType::Alpha, "\u{1fae5}"),
        (WearableType::Tattoo, "\u{1f58b}\u{fe0f}"),
        (WearableType::Physics, "\u{269b}\u{fe0f}"),
        (WearableType::Universal, "\u{1f310}"),
    ];

    /// The first clothing item's id; the rest follow it.
    const FIRST_LAYER_ITEM: u128 = 0x57A6_E1E0_0100;

    /// The name the inventory shows the clothing item of `layer` by.
    fn layer_item_name(layer: WearableType) -> String {
        format!("Stage {layer:?} Layer")
    }

    /// An item of the agent's own, with every permission, filed where the grid
    /// files its class.
    fn own_item(
        agent: AgentKey,
        id: u128,
        name: &str,
        asset: Uuid,
        class: (AssetType, InventoryType),
        flags: u32,
    ) -> InventoryItem {
        let (asset_type, inv_type) = class;
        let everything = Permissions5 {
            base: Permissions::ALL,
            owner: Permissions::ALL,
            group: Permissions::NONE,
            everyone: Permissions::NONE,
            next_owner: Permissions::ALL,
        };
        InventoryItem {
            item_id: InventoryKey::from(Uuid::from_u128(id)),
            folder_id: class_folder(asset_type),
            name: name.to_owned(),
            description: String::new(),
            asset_id: asset,
            item_type: i8::try_from(asset_type.to_code()).unwrap_or(0),
            inv_type: i8::try_from(inv_type.to_code()).unwrap_or(0),
            flags,
            sale_type: 0,
            sale_price: None,
            creation_date: 0,
            owner: OwnerKey::Agent(agent),
            last_owner_id: Uuid::nil(),
            creator_id: agent,
            group: None,
            permissions: everything,
        }
    }

    /// What the agent owns beyond the stock fixtures: a notecard and a script
    /// it may edit, a landmark onto the home region, two materials on two
    /// assets, and one clothing item per layer.
    fn own_items(agent: AgentKey) -> Vec<InventoryItem> {
        let mut items = vec![
            own_item(
                agent,
                NOTECARD.0,
                NOTECARD.1,
                fixture_id(AssetType::Notecard),
                (AssetType::Notecard, InventoryType::Notecard),
                0,
            ),
            own_item(
                agent,
                SCRIPT.0,
                SCRIPT.1,
                fixture_id(AssetType::ScriptText),
                (AssetType::ScriptText, InventoryType::Script),
                0,
            ),
            own_item(
                agent,
                LANDMARK.0,
                LANDMARK.1,
                Uuid::from_u128(LANDMARK_ASSET),
                (AssetType::Landmark, InventoryType::Landmark),
                0,
            ),
            own_item(
                agent,
                MATERIAL_A.0,
                MATERIAL_A.1,
                fixture_id(AssetType::Material),
                (AssetType::Material, InventoryType::Material),
                0,
            ),
            own_item(
                agent,
                MATERIAL_B.0,
                MATERIAL_B.1,
                Uuid::from_u128(MATERIAL_B_ASSET),
                (AssetType::Material, InventoryType::Material),
                0,
            ),
        ];
        let mut id = FIRST_LAYER_ITEM;
        for (layer, _glyph) in LAYERS {
            // The icon is chosen by the layer in the item's flags; the body
            // is the stock shirt's, which the grid serves.
            items.push(own_item(
                agent,
                id,
                &layer_item_name(layer),
                fixture_id(AssetType::Clothing),
                (AssetType::Clothing, InventoryType::Wearable),
                u32::from(layer.to_code()),
            ));
            id = id.saturating_add(1);
        }
        items
    }

    /// The stock scenario with the agent's own items, the landmark's asset,
    /// and a snapshot on the stock parcel.
    fn seeded() -> Scenario {
        let mut scenario = Scenario::default();
        let (x, y, z) = LANDMARK_AT;
        let _replaced = scenario.assets.insert(
            AssetKey::from(Uuid::from_u128(LANDMARK_ASSET)),
            landmark_to_wire(Uuid::from_u128(HOME_ID), RegionCoordinates::new(x, y, z)),
        );
        let _replaced = scenario.assets.insert(
            AssetKey::from(Uuid::from_u128(MATERIAL_B_ASSET)),
            sl_test_assets::gltf_material_asset([0.0, 1.0, 0.0, 1.0], None),
        );
        if let Some(parcel) = scenario.world.parcels.first_mut() {
            parcel.snapshot_id = Some(TextureKey::from(fixture_id(AssetType::Texture)));
        }
        let stock = scenario.setup_for_agent.clone();
        scenario.setup_for_agent = Some(Arc::new(move |sim, identity, now| {
            if let Some(stock) = &stock {
                stock(sim, identity, now);
            }
            for item in own_items(identity.agent_id) {
                sim.agent_inventory_mut().insert_item(item);
            }
        }));
        scenario
    }

    /// The home region: the stock region under a fixed id, seeded.
    fn home() -> RegionConfig {
        RegionConfig {
            region_id: Some(Uuid::from_u128(HOME_ID)),
            scenario: Some(seeded()),
            ..RegionConfig::default()
        }
    }

    /// The region east of [`home`], under a fixed id.
    fn neighbour() -> RegionConfig {
        let home = RegionConfig::default();
        RegionConfig {
            name: NEIGHBOUR.to_owned(),
            grid_x: home.grid_x.saturating_add(1),
            region_id: Some(Uuid::from_u128(NEIGHBOUR_ID)),
            ..home
        }
    }

    /// The group that owns the parcel of [`adult_group_home`].
    const LANDLORD_GROUP: u128 = 0x57A6_E160_0003;

    /// [`home`] rated adult, its parcel owned by [`LANDLORD_GROUP`]: the two
    /// things a parcel listing's flags byte says that its other fields do not.
    fn adult_group_home() -> RegionConfig {
        let mut region = home();
        region.maturity = Maturity::Adult;
        if let Some(parcel) = region
            .scenario
            .as_mut()
            .and_then(|scenario| scenario.world.parcels.first_mut())
        {
            let group = GroupKey::from(Uuid::from_u128(LANDLORD_GROUP));
            parcel.owner = OwnerKey::Group(group);
            parcel.group = Some(group);
        }
        region
    }

    // ---- Helpers ----------------------------------------------------------

    /// Wait until the inventory window's model holds `name` in the top-level
    /// folder `folder`: the folder's page has arrived, so the rows a search
    /// shows have stopped moving under the pointer.
    async fn item_known(alpha: &Viewer, folder: &str, name: &str) -> Result<(), BodyError> {
        let _listed = alpha
            .expect_state(Probe::Inventory {
                root: InventoryRoot::Agent,
                path: vec![folder.to_owned()],
            })
            .at("/items")
            .timeout(WAIT)
            .to_include(json!([{ "name": name }]))
            .await?;
        Ok(())
    }

    /// Open the inventory, narrow it to `name` — an item of the top-level
    /// folder `folder` — and pick the row's context menu entry whose caption
    /// is `entry`. The search is what fetches the folders nobody has opened.
    async fn inventory_item_menu(
        alpha: &Viewer,
        folder: &str,
        name: &str,
        entry: &str,
    ) -> Result<(), BodyError> {
        let inventory = inventory(alpha, name).await?;
        item_known(alpha, folder, name).await?;
        let _menu = item_row(&inventory, name).right_click().await?;
        let _picked = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key(entry))
            .click()
            .await?;
        Ok(())
    }

    /// The inventory window, open and searched for `term`. It opens from the
    /// toolbar button rather than Ctrl+I, which a focused text field keeps.
    async fn inventory(alpha: &Viewer, term: &str) -> Result<UiLocator, BodyError> {
        let inventory = alpha.ui().window("inventory");
        if !inventory.is_visible().await? {
            let _clicked = alpha
                .ui()
                .test_id("bottom-toolbar-button:toggle-inventory")
                .click()
                .await?;
            let _shown = alpha.expect(&inventory).to_be_visible().await?;
        }
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill(term)
            .await?;
        Ok(inventory)
    }

    /// The inventory row naming the item `name`.
    fn item_row(inventory: &UiLocator, name: &str) -> UiLocator {
        inventory
            .get(Locator::role(Role::TreeItem).named(name))
            .timeout(WAIT)
    }

    /// Close `window` with its own close button, and wait for it to go.
    async fn close_window(alpha: &Viewer, window: &UiLocator) -> Result<(), BodyError> {
        let _closed = window.test_id("floater-button:close").click().await?;
        let _gone = alpha.expect(window).to_be_hidden().await?;
        Ok(())
    }

    /// The box of the one node `locator` names, once it shows.
    async fn bounds_of(alpha: &Viewer, locator: &UiLocator) -> Result<Bounds, BodyError> {
        let shown = alpha.expect(locator).timeout(WAIT).to_be_visible().await?;
        shown
            .first()
            .map(|node| node.bounds)
            .ok_or_else(|| "no node to measure".into())
    }

    /// Read `locator`'s box until it is at least `width` × `height`, a layout
    /// pass or two after whatever changed it; the last box read either way.
    async fn bounds_reaching(
        locator: &UiLocator,
        width: f32,
        height: f32,
    ) -> Result<Bounds, BodyError> {
        let mut last = locator.node().await?.bounds;
        for _read in 0..30 {
            if last.width >= width && last.height >= height {
                break;
            }
            last = locator.node().await?.bounds;
        }
        Ok(last)
    }

    /// Wait until the grid's session reports an event `wanted` accepts: the
    /// viewer's `what` reaching the grid.
    async fn grid_hears<T>(
        heard: &mut broadcast::Receiver<ServerEvent>,
        what: &str,
        wanted: impl Fn(&ServerEvent) -> Option<T> + Send + Sync,
    ) -> Result<T, BodyError> {
        let seen = tokio::time::timeout(WAIT, async {
            loop {
                match heard.recv().await {
                    Ok(event) => {
                        if let Some(found) = wanted(&event) {
                            return Ok(found);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match seen {
            Ok(Ok(found)) => Ok(found),
            Ok(Err(error)) => Err(format!("the grid's event stream: {error}").into()),
            Err(_elapsed) => Err(format!("the grid never heard the {what}").into()),
        }
    }

    /// Teleport to `region` through the world map's search, and wait until
    /// the agent is there; the map is closed again afterwards.
    async fn teleport_by_map(alpha: &Viewer, region: &str) -> Result<(), BodyError> {
        let _opened = alpha
            .menu_path(&["menu-bar-world", "menu-bar-world-map"])
            .await?;
        let map = alpha.ui().window("worldmap");
        let _typed = map
            .test_id("worldmap:search")
            .role(Role::Textbox)
            .fill(region)
            .await?;
        // The map searches on Enter, never as it is typed in.
        map.test_id("worldmap:search")
            .role(Role::Textbox)
            .press("Enter")
            .await?;
        let _picked = map
            .get(Locator::role(Role::ListItem).named(region))
            .timeout(WAIT)
            .click()
            .await?;
        let _asked = map
            .test_id("worldmap-button:teleport-selected")
            .click()
            .await?;
        let _arrived = alpha
            .expect_state(Probe::Agent)
            .at("/region/name")
            .timeout(TELEPORT)
            .to_equal(json!(region))
            .await?;
        Ok(())
    }

    // ---- Multi-line fields ------------------------------------------------

    /// How far the editors' windows are dragged bigger.
    const GROW: (f32, f32) = (160.0, 120.0);

    /// **A body that fills its window**: the notecard and the script windows
    /// are dragged bigger by their resize grip, and their text bodies grow by
    /// as much — not a lake of empty window around a field that kept its size.
    #[sl_e2e::stage_test]
    fn a_notecard_and_a_script_body_grow_with_their_window() -> Result<(), TestError> {
        stage("multiline_fills_its_window")
            .region(home())
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                for ((id, name), folder, kind, body) in [
                    (
                        NOTECARD,
                        "Notecards",
                        "notecard-editor",
                        "notecard-body:field",
                    ),
                    (SCRIPT, "Scripts", "script-editor", "script-body:field"),
                ] {
                    inventory_item_menu(alpha, folder, name, "menu-inv-open").await?;
                    let window = alpha
                        .ui()
                        .window(&format!("{kind}#{}", Uuid::from_u128(id)));
                    let field = window.test_id(body);
                    let before = bounds_of(alpha, &field).await?;
                    let (wider, taller) = GROW;
                    let _dragged = window
                        .test_id("floater-resize")
                        .drag_by(wider, taller)
                        .await?;
                    // The field takes the window's growth less nothing: allow
                    // a few pixels for rounding at the edges.
                    let want_width = before.width + wider - 4.0;
                    let want_height = before.height + taller - 4.0;
                    let after = bounds_reaching(&field, want_width, want_height).await?;
                    assert!(
                        after.width >= want_width && after.height >= want_height,
                        "the {kind} body grew from {before:?} to {after:?} in a window grown by \
                         {GROW:?}"
                    );
                    close_window(alpha, &window).await?;
                }
                Ok(())
            })?;
        Ok(())
    }

    /// **A notecard reads on each grid** (`gridspec-notecards-gestures`): the
    /// viewer reads a notecard through its item over the UDP transfer, the
    /// reference's road — Second Life refuses every notecard over
    /// `ViewerAsset`, and the Second Life flavour does too — so its body
    /// arrives on both.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_notecard_reads_on_each_grid(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("notecard_reads", flavour);
        stage(name)
            .region(home())
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let (id, item) = NOTECARD;
                inventory_item_menu(alpha, "Notecards", item, "menu-inv-open").await?;
                let window = alpha
                    .ui()
                    .window(&format!("notecard-editor#{}", Uuid::from_u128(id)));
                let _read = alpha
                    .expect(&window.test_id("notecard-body:field"))
                    .timeout(WAIT)
                    .to_contain_text("The fake grid's seeded notecard.")
                    .await?;
                close_window(alpha, &window).await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- One material window per material -----------------------------------

    /// Open the material `(id, name)` from its inventory row's Edit, close the
    /// inventory so it covers nothing, and return the material's window once
    /// its controls have built (the asset has decoded).
    async fn open_material(
        alpha: &Viewer,
        (id, name): (u128, &str),
    ) -> Result<UiLocator, BodyError> {
        inventory_item_menu(alpha, "Materials", name, "menu-inv-edit").await?;
        close_window(alpha, &alpha.ui().window("inventory")).await?;
        let window = alpha
            .ui()
            .window(&format!("material-editor#{}", Uuid::from_u128(id)));
        let _built = alpha
            .expect(&window.test_id("material-metallic:field"))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(window)
    }

    /// The number `window`'s metallic factor spinner holds (its text is its
    /// label).
    async fn metallic_of(window: &UiLocator) -> Result<f32, BodyError> {
        match window.test_id("material-metallic:field").value().await? {
            Some(sl_automation_proto::NodeValue::Number(value)) => Ok(value),
            other => Err(format!("the metallic field holds no number: {other:?}").into()),
        }
    }

    /// Whether the metallic factor `value` is the 0.25 the test types.
    fn is_typed_metallic(value: f32) -> bool {
        (value - 0.25).abs() < 1e-3
    }

    /// **One window per material** (`viewer-key-material-editor`): two
    /// materials open two windows; an unsaved edit in the first survives
    /// opening the second and re-opening the first, and does not show in the
    /// second; Save reports in the window that saved; closing one leaves the
    /// other; and a saved material re-opens as it was saved, not as it was
    /// before.
    #[sl_e2e::stage_test]
    fn each_material_edits_in_a_window_of_its_own() -> Result<(), TestError> {
        stage("material_window_per_material")
            .region(home())
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let first = open_material(alpha, MATERIAL_A).await?;
                let metallic = first.test_id("material-metallic:field");
                let _typed = metallic.fill("0.25").await?;
                metallic.press("Enter").await?;

                let second = open_material(alpha, MATERIAL_B).await?;
                let _kept = alpha.expect(&metallic).to_contain_text("0.25").await?;
                let other = metallic_of(&second).await?;
                assert!(
                    !is_typed_metallic(other),
                    "the second material's window shows the first's edit: {other:?}"
                );

                // Re-opening the first raises it; it must not reload over the
                // edit nobody has saved.
                let again = open_material(alpha, MATERIAL_A).await?;
                let _still = alpha
                    .expect(&again.test_id("material-metallic:field"))
                    .to_contain_text("0.25")
                    .await?;
                let _both = alpha.expect(&second).to_be_visible().await?;

                let _saved = first.test_id("material-button:Save").click().await?;
                let _reported = alpha
                    .expect(&first.test_id("material-status"))
                    .timeout(WAIT)
                    .to_have_text("Saved.")
                    .await?;
                // An empty status line is no node at all, so the window that
                // did not save shows none.
                let quiet = second.test_id("material-status").count().await?;
                assert_eq!(
                    quiet, 0,
                    "the save reported in the window that did not save"
                );

                close_window(alpha, &first).await?;
                let _left = alpha.expect(&second).to_be_visible().await?;

                // A fresh window on the saved material loads what the save
                // wrote, not the asset the item had before it.
                let reopened = open_material(alpha, MATERIAL_A).await?;
                let saved = metallic_of(&reopened).await?;
                assert!(
                    is_typed_metallic(saved),
                    "the saved material re-opened as it was before the save: {saved:?}"
                );
                close_window(alpha, &reopened).await?;
                close_window(alpha, &second).await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- One wearable window per wearable ------------------------------------

    /// The `avatar_lad` id of the shirt's Sleeve Length slider.
    const SLEEVE_LENGTH: i32 = 800;

    /// The `avatar_lad` id of the pants' Pants Length slider.
    const PANTS_LENGTH: i32 = 815;

    /// The id of the clothing item of `layer`.
    fn layer_item_id(layer: WearableType) -> Result<u128, BodyError> {
        let index = LAYERS
            .iter()
            .position(|(each, _glyph)| *each == layer)
            .ok_or_else(|| format!("no stage item for {layer:?}"))?;
        Ok(FIRST_LAYER_ITEM.saturating_add(u128::try_from(index)?))
    }

    /// Put on the stage's clothing item of `layer` from its inventory row.
    async fn wear(alpha: &Viewer, layer: WearableType) -> Result<(), BodyError> {
        inventory_item_menu(alpha, "Clothing", &layer_item_name(layer), "menu-inv-wear").await
    }

    /// Open the editor on the worn clothing item of `layer` from the Edit of
    /// the `row`th inventory row of its name, close the inventory so it covers
    /// nothing, and return the item's window once its slider `param` shows.
    ///
    /// A worn item is listed twice: in its own folder, and as the Current
    /// Outfit Folder's link to it. Both rows edit the item.
    async fn open_wearable(
        alpha: &Viewer,
        (layer, row): (WearableType, u32),
        param: i32,
    ) -> Result<UiLocator, BodyError> {
        let name = layer_item_name(layer);
        let inventory = inventory(alpha, &name).await?;
        item_known(alpha, "Clothing", &name).await?;
        let edit = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-edit"));
        // Edit is offered once the outfit says the item is worn, which follows
        // the Wear a moment later: open the menu until it is.
        let started = tokio::time::Instant::now();
        loop {
            let _menu = item_row(&inventory, &name).nth(row).right_click().await?;
            let enabled = alpha.expect(&edit).timeout(WAIT).to_be_visible().await?;
            if enabled
                .first()
                .is_some_and(|node| !node.has_state(NodeState::Disabled))
            {
                break;
            }
            alpha.press("Escape").await?;
            if started.elapsed() > WAIT {
                return Err(format!("{name} never became editable: is it worn?").into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let _picked = edit.click().await?;
        close_window(alpha, &inventory).await?;
        let window = alpha.ui().window(&format!(
            "wearable-editor#{}",
            Uuid::from_u128(layer_item_id(layer)?)
        ));
        let _built = alpha
            .expect(&window.test_id(&format!("wearable-slider:{param}")))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(window)
    }

    /// The value `window`'s slider for `param` holds.
    async fn slider_of(window: &UiLocator, param: i32) -> Result<f32, BodyError> {
        match window
            .test_id(&format!("wearable-slider:{param}"))
            .value()
            .await?
        {
            Some(sl_automation_proto::NodeValue::Number(value)) => Ok(value),
            other => Err(format!("slider {param} holds no number: {other:?}").into()),
        }
    }

    /// **One window per wearable** (`viewer-key-wearable-editor`): two worn
    /// wearables open two windows; a slider moved in the first and not saved
    /// survives opening the second and re-opening the first; Save reports in
    /// the window that saved; and closing one leaves the other.
    #[sl_e2e::stage_test]
    fn each_wearable_edits_in_a_window_of_its_own() -> Result<(), TestError> {
        stage("wearable_window_per_wearable")
            .region(home())
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                wear(alpha, WearableType::Shirt).await?;
                wear(alpha, WearableType::Pants).await?;

                let shirt = open_wearable(alpha, (WearableType::Shirt, 0), SLEEVE_LENGTH).await?;
                let before = slider_of(&shirt, SLEEVE_LENGTH).await?;
                shirt
                    .test_id(&format!("wearable-slider:{SLEEVE_LENGTH}"))
                    .press("End")
                    .await?;
                let moved = slider_of(&shirt, SLEEVE_LENGTH).await?;
                assert!(
                    (moved - before).abs() > 1e-3,
                    "End did not move the sleeve slider from {before}"
                );

                let pants = open_wearable(alpha, (WearableType::Pants, 0), PANTS_LENGTH).await?;
                let _both = alpha.expect(&shirt).to_be_visible().await?;
                let kept = slider_of(&shirt, SLEEVE_LENGTH).await?;
                assert!(
                    (kept - moved).abs() < 1e-3,
                    "opening the pants reset the shirt's unsaved edit: {moved} -> {kept}"
                );

                // Re-opening the shirt — from its other row, so the item's
                // own row and its outfit link both — raises its one window; it
                // must not re-seed over the edit nobody has saved.
                let again = open_wearable(alpha, (WearableType::Shirt, 1), SLEEVE_LENGTH).await?;
                let windows = alpha
                    .ui()
                    // The title is `wearable-editor-title`, whose name
                    // placeable Fluent isolates.
                    .locator(
                        Locator::role(Role::Window)
                            .named("Edit: \u{2068}Stage Shirt Layer\u{2069}"),
                    )
                    .count()
                    .await?;
                assert_eq!(windows, 1, "the shirt's two rows opened two windows");
                let still = slider_of(&again, SLEEVE_LENGTH).await?;
                assert!(
                    (still - moved).abs() < 1e-3,
                    "re-opening the shirt reset its unsaved edit: {moved} -> {still}"
                );

                let _saved = shirt.test_id("wearable-button:Save").click().await?;
                let _reported = alpha
                    .expect(&shirt.test_id("wearable-status"))
                    .timeout(WAIT)
                    .to_have_text("Saved.")
                    .await?;
                // An empty status line is no node at all, so the window that
                // did not save shows none.
                let quiet = pants.test_id("wearable-status").count().await?;
                assert_eq!(
                    quiet, 0,
                    "the save reported in the window that did not save"
                );

                // The shirt is in front (its re-open raised it), and saved, so
                // its close asks nothing.
                close_window(alpha, &shirt).await?;
                let _left = alpha.expect(&pants).to_be_visible().await?;
                close_window(alpha, &pants).await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- A new wearable, and its copy -------------------------------------

    /// The name New Clothes ▸ New Shirt files a shirt under.
    const NEW_SHIRT: &str = "New Shirt";

    /// The name the editor's Save As files the shirt's copy under.
    const SHIRT_COPY: &str = "New Shirt (copy)";

    /// The glyph an inventory row of a shirt shows (`inventory.rs`'s
    /// `wearable_icon`), which it reads off the item's flags.
    const SHIRT_GLYPH: &str = "\u{1f455}";

    /// The ids and names of the shirts this stage makes — clothing items named
    /// [`NEW_SHIRT`] or [`SHIRT_COPY`] — that the viewer lists in the top-level
    /// folder `folder`, once it has the folder's contents.
    async fn stage_shirts_in(
        alpha: &Viewer,
        folder: &str,
    ) -> Result<Vec<(Uuid, String)>, BodyError> {
        let path = [folder];
        let loaded = tokio::time::timeout(WAIT, async {
            loop {
                match alpha.inventory(InventoryRoot::Agent, &path).await {
                    Ok(Some(listed)) if listed.loaded => return Ok(listed),
                    Ok(_unloaded) => tokio::time::sleep(Duration::from_millis(250)).await,
                    Err(error) => return Err(error),
                }
            }
        })
        .await
        .map_err(|_elapsed| format!("the viewer never had the {folder} folder's contents"))??;
        Ok(loaded
            .items
            .into_iter()
            .filter(|item| {
                item.kind == "clothing" && [NEW_SHIRT, SHIRT_COPY].contains(&&*item.name)
            })
            .map(|item| (item.id, item.name))
            .collect())
    }

    /// How many of the stage's shirts the Clothing folder and the Trash hold.
    async fn stage_shirt_rows(alpha: &Viewer) -> Result<(usize, usize), BodyError> {
        Ok((
            stage_shirts_in(alpha, "Clothing").await?.len(),
            stage_shirts_in(alpha, "Trash").await?.len(),
        ))
    }

    /// The most shirt rows [`clear_stage_shirts`] takes away.
    const SHIRT_SWEEP: usize = 8;

    /// Take every shirt this stage makes away for good — to the Trash, then
    /// out of it — through the inventory window `inventory`, already narrowed
    /// to [`NEW_SHIRT`] (which both names start with). On a live grid these are
    /// the stage's own leftovers, from a run that stopped before its cleanup:
    /// a second item of either name would make the stage's rows ambiguous.
    async fn clear_stage_shirts(alpha: &Viewer, inventory: &UiLocator) -> Result<(), BodyError> {
        for _step in 0..SHIRT_SWEEP {
            let was = stage_shirt_rows(alpha).await?;
            if was == (0, 0) {
                return Ok(());
            }
            let copies = inventory.get(Locator::role(Role::TreeItem).named(SHIRT_COPY));
            let row = if copies.count().await? > 0 {
                copies
            } else {
                inventory.get(Locator::role(Role::TreeItem).named(NEW_SHIRT))
            };
            let _menu = row.nth(0).timeout(WAIT).right_click().await?;
            // A row in the Trash offers Purge, any other Delete; the menu
            // holds only the entry it offers.
            let purge = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-purge-item"));
            let delete = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-delete"));
            let entry = tokio::time::timeout(WAIT, async {
                loop {
                    if purge.count().await.unwrap_or(0) > 0 {
                        return purge.clone();
                    }
                    if delete.count().await.unwrap_or(0) > 0 {
                        return delete.clone();
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(|_elapsed| "the row's menu offered neither Delete nor Purge")?;
            let _picked = entry.click().await?;
            let changed = tokio::time::timeout(WAIT, async {
                while stage_shirt_rows(alpha).await.is_ok_and(|now| now == was) {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            if changed.is_err() {
                return Err(format!(
                    "a shirt row stayed where it was ({was:?} in Clothing and the Trash)"
                )
                .into());
            }
        }
        Err(format!("more than {SHIRT_SWEEP} shirt rows to clear").into())
    }

    /// Wait until the viewer lists a shirt named `name` in the Clothing
    /// folder, and return its id.
    async fn stage_shirt_named(alpha: &Viewer, name: &str) -> Result<Uuid, BodyError> {
        let found = tokio::time::timeout(WAIT, async {
            loop {
                match stage_shirts_in(alpha, "Clothing").await {
                    Ok(shirts) => {
                        if let Some((id, _name)) =
                            shirts.into_iter().find(|(_id, each)| each == name)
                        {
                            return Ok(id);
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match found {
            Ok(result) => result,
            Err(_elapsed) => Err(format!("no {name:?} came to the Clothing folder").into()),
        }
    }

    /// Check on the fake grid that the item `id` is a shirt in the grid's own
    /// records — its flags carry the shirt slot, which the viewer never sends
    /// separately — and that the asset it names is a shirt called `name`.
    async fn grid_holds_a_shirt(stage: &Stage, id: Uuid, name: &str) -> Result<(), BodyError> {
        let agent = stage.agent("Alpha").await?;
        let held = agent
            .with_sim(|sim| {
                sim.agent_inventory()
                    .items()
                    .find(|item| item.item_id.uuid() == id)
                    .map(|item| (item.flags, item.item_type, item.asset_id))
            })
            .await
            .ok_or_else(|| format!("the grid holds no item {id}"))?;
        let (flags, item_type, asset) = held;
        assert_eq!(
            (flags, i32::from(item_type)),
            (
                u32::from(WearableType::Shirt.to_code()),
                AssetType::Clothing.to_code()
            ),
            "the grid's {name:?} is not a clothing item of the shirt slot"
        );
        let bytes = agent
            .stored_asset(AssetKey::from(asset))
            .await
            .ok_or_else(|| format!("the grid stores no asset for {name:?}"))?;
        let wearable = sl_client_bevy::WearableAsset::parse(&String::from_utf8_lossy(&bytes))
            .map_err(|error| format!("{name:?}'s asset is not a wearable: {error:?}"))?;
        assert_eq!(
            (wearable.wearable_type, wearable.name.as_str()),
            (WearableType::Shirt, name),
            "the asset the grid holds for {name:?}"
        );
        Ok(())
    }

    /// Wait until the inventory row `name` shows the shirt glyph: the viewer
    /// reads the slot off the item's flags, so this is the slot the grid
    /// stamped, on any grid.
    async fn shows_a_shirt(
        alpha: &Viewer,
        inventory: &UiLocator,
        name: &str,
    ) -> Result<(), BodyError> {
        let row = item_row(inventory, name);
        let _icon = alpha
            .expect(&row.get(Locator::role(Role::Text).named(SHIRT_GLYPH)))
            .timeout(WAIT)
            .to_be_attached()
            .await
            .map_err(|error| format!("{name:?} shows no shirt icon: {error}"))?;
        Ok(())
    }

    /// Wait until the Current Outfit Folder no longer links [`NEW_SHIRT`].
    async fn shirt_taken_off(alpha: &Viewer) -> Result<(), BodyError> {
        let path = ["Current Outfit"];
        let off = tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(Some(listed)) = alpha.inventory(InventoryRoot::Agent, &path).await
                    && listed.loaded
                    && !listed.items.iter().any(|item| item.name == NEW_SHIRT)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await;
        off.map_err(|_elapsed| format!("{NEW_SHIRT:?} stayed in the outfit").into())
    }

    /// **A new shirt, and a copy of it**: New Clothes ▸ New Shirt on the
    /// Clothing folder makes a shirt there, which the viewer shows as a shirt;
    /// worn and opened in the appearance editor, its Save As makes "New Shirt
    /// (copy)" beside it and says so. Both are made the reference's way — the
    /// asset over `AssetUploadRequest`, the item by a `CreateInventoryItem`
    /// naming it — since Second Life takes a wearable over
    /// `NewFileAgentInventory` only at L$ 10. On the fake grid both items are
    /// checked as shirts in the grid's own records. The shirt is taken off and
    /// both items (with any a stopped run left) deleted afterwards.
    async fn a_new_shirt_is_made_and_copied(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let inventory = inventory(alpha, NEW_SHIRT).await?;
        clear_stage_shirts(alpha, &inventory).await?;

        // New Clothes ▸ New Shirt, on the Clothing folder's own row.
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill("Clothing")
            .await?;
        let _menu = item_row(&inventory, "Clothing")
            .nth(0)
            .right_click()
            .await?;
        let _hovered = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-new-clothes"))
            .timeout(WAIT)
            .hover()
            .await?;
        let _picked = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-new-shirt"))
            .timeout(WAIT)
            .click()
            .await?;
        let shirt = stage_shirt_named(alpha, NEW_SHIRT).await?;
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill(NEW_SHIRT)
            .await?;
        shows_a_shirt(alpha, &inventory, NEW_SHIRT).await?;
        if stage.on_grid() == Grid::Fake {
            grid_holds_a_shirt(stage, shirt, NEW_SHIRT).await?;
        }

        // Worn, then opened in the appearance editor: Edit is offered once
        // the outfit says the shirt is worn, a moment after the Wear.
        let _menu = item_row(&inventory, NEW_SHIRT).nth(0).right_click().await?;
        let _worn = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-wear"))
            .click()
            .await?;
        let edit = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-edit"));
        let started = tokio::time::Instant::now();
        loop {
            let _menu = item_row(&inventory, NEW_SHIRT).nth(0).right_click().await?;
            let shown = alpha.expect(&edit).timeout(WAIT).to_be_visible().await?;
            if shown
                .first()
                .is_some_and(|node| !node.has_state(NodeState::Disabled))
            {
                break;
            }
            alpha.press("Escape").await?;
            if started.elapsed() > WAIT {
                return Err(format!("{NEW_SHIRT:?} never became editable: is it worn?").into());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let _picked = edit.click().await?;
        close_window(alpha, &inventory).await?;
        let editor = alpha.ui().window(&format!("wearable-editor#{shirt}"));
        let save_as = editor.test_id("wearable-button:Save As");
        let _built = alpha.expect(&save_as).timeout(WAIT).to_be_visible().await?;
        let _copied = save_as.click().await?;
        let _reported = alpha
            .expect(&editor.test_id("wearable-status"))
            .timeout(WAIT)
            .to_have_text("Saved a copy to inventory.")
            .await?;
        let copy = stage_shirt_named(alpha, SHIRT_COPY).await?;
        close_window(alpha, &editor).await?;
        let inventory = self::inventory(alpha, NEW_SHIRT).await?;
        shows_a_shirt(alpha, &inventory, SHIRT_COPY).await?;
        if stage.on_grid() == Grid::Fake {
            grid_holds_a_shirt(stage, copy, SHIRT_COPY).await?;
        }

        // Taken off, then both gone for good.
        let _menu = item_row(&inventory, NEW_SHIRT).nth(0).right_click().await?;
        let _off = alpha
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key("menu-inv-take-off"))
            .click()
            .await?;
        shirt_taken_off(alpha).await?;
        clear_stage_shirts(alpha, &inventory).await?;
        close_window(alpha, &inventory).await?;
        Ok(())
    }

    /// **A new shirt and its copy, on the Second-Life-flavoured fake grid**:
    /// that grid refuses a wearable over `NewFileAgentInventory` at no price,
    /// as Second Life does (`book/src/gridspec/assets.md` § Uploads), so both
    /// the New Shirt and the editor's Save As have to go the reference's
    /// transaction road for either item to exist.
    #[sl_e2e::stage_test]
    fn a_new_shirt_and_its_copy_are_made_on_the_second_life_flavour() -> Result<(), TestError> {
        stage("new_shirt_second_life")
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .run(a_new_shirt_is_made_and_copied)?;
        Ok(())
    }

    /// **A new shirt and its copy, on Second Life** (`SL_E2E_GRID=aditi`).
    #[sl_e2e::stage_test]
    fn a_new_shirt_and_its_copy_are_made_on_second_life() -> Result<(), TestError> {
        stage("new_shirt_live")
            .needs(Need::LiveGrid(
                "a grid's own upload, create and inventory answers",
            ))
            .needs(Need::SecondLife(
                "the price Second Life puts on a wearable upload",
            ))
            .run(a_new_shirt_is_made_and_copied)?;
        Ok(())
    }

    // ---- The Build window's material gate ---------------------------------

    /// The Build window's floater id.
    const BUILD_WINDOW: &str = "build-tools";

    /// The prim the agent owns, beside the stock box.
    const OWN_PRIM: &str = "Own Prim";

    /// Its region-local id, clear of the stock scene's.
    const OWN_PRIM_LOCAL_ID: u32 = 0x57A6;

    /// The material controls the gate greys, one per material mode, with the
    /// mode tab that shows it.
    const MATERIAL_CONTROLS: [(&str, &str); 2] = [
        ("build-tex-matmedia-material", "build-tex-alpha-mode:combo"),
        (
            "build-tex-matmedia-pbr",
            "build-tex-pbr-material:texture-swatch",
        ),
    ];

    /// Put a prim the agent `label` owns beside the stock box, and show it.
    async fn rez_own_prim(stage: &Stage, label: &str) -> Result<(), BodyError> {
        let agent = stage.agent(label).await?;
        let now = agent.now();
        let mut prim = sl_fake_grid::world::box_prim(
            RegionLocalObjectId(OWN_PRIM_LOCAL_ID),
            ObjectKey::from(Uuid::from_u128(0x57A6_0B1E)),
            stage.agent_id(label)?,
            sl_proto::Vector {
                x: 126.0,
                y: 124.0,
                z: 25.5,
            },
            sl_proto::Vector {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        );
        let mut properties = sl_fake_grid::world::default_object_properties(&prim);
        properties.name = OWN_PRIM.to_owned();
        prim.properties = Some(properties);
        agent
            .with_world(|world, sim| {
                world.objects.push(prim.clone());
                sl_fake_grid::world::send_objects(sim, &[prim], now)
            })
            .await
            .map_err(|error| format!("showing the own prim: {error}"))?;
        Ok(())
    }

    /// Select `object` with the Build window's Move tool and show the Texture
    /// tab's mode `mode`.
    async fn material_page(
        alpha: &Viewer,
        object: &str,
        mode: &str,
    ) -> Result<UiLocator, BodyError> {
        let build = alpha.ui().window(BUILD_WINDOW);
        let _moving = build
            .get(Locator::role(Role::Radio).name_key("build-tool-move"))
            .click()
            .await?;
        let _selected = alpha.world().object_named(object).select().await?;
        let _texture = build
            .get(Locator::role(Role::Tab).name_key("build-tab-texture"))
            .click()
            .await?;
        let _mode = build
            .get(Locator::role(Role::Tab).name_key(mode))
            .click()
            .await?;
        Ok(build)
    }

    /// **The material gate**: with the stock box selected — somebody else's,
    /// which the agent may not modify — each material mode's controls are
    /// greyed; with the agent's own prim selected they are live again.
    #[sl_e2e::stage_test]
    fn the_material_controls_grey_on_a_prim_the_agent_may_not_modify() -> Result<(), TestError> {
        stage("material_permission_gate")
            .needs(Need::GridControl)
            .needs(Need::Content(
                "the stock scene's box, owned by somebody else",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                rez_own_prim(stage, "Alpha").await?;
                let _named = alpha
                    .world()
                    .object_named(OWN_PRIM)
                    .timeout(WAIT)
                    .node()
                    .await?;
                alpha.press("Ctrl+B").await?;
                let _open = alpha
                    .expect(&alpha.ui().window(BUILD_WINDOW))
                    .to_be_visible()
                    .await?;
                for (mode, control) in MATERIAL_CONTROLS {
                    let build = material_page(alpha, "Object", mode).await?;
                    let _greyed = alpha
                        .expect(&build.test_id(control))
                        .to_be_disabled()
                        .await?;
                    let build = material_page(alpha, OWN_PRIM, mode).await?;
                    let _live = alpha
                        .expect(&build.test_id(control))
                        .to_be_enabled()
                        .await?;
                }
                Ok(())
            })?;
        Ok(())
    }

    // ---- One Object Contents window per object ----------------------------

    /// A prim whose contents the test opens: region-local id, grid-wide key,
    /// name, where it stands, and the notecard it holds (item id, name).
    type Holder = (u32, u128, &'static str, f32, (u128, &'static str));

    /// The two prims whose contents the test opens.
    const HOLDERS: [Holder; 2] = [
        (
            0x57A7,
            0x57A6_0C0A,
            "Holder A",
            126.0,
            (0x57A6_1C0A, "Note In A"),
        ),
        (
            0x57A8,
            0x57A6_0C0B,
            "Holder B",
            130.0,
            (0x57A6_1C0B, "Note In B"),
        ),
    ];

    /// Put the [`HOLDERS`] in the region, each holding its one notecard, and
    /// show them.
    async fn rez_holders(stage: &Stage, label: &str) -> Result<(), BodyError> {
        let agent = stage.agent(label).await?;
        let owner = stage.agent_id(label)?;
        let now = agent.now();
        let mut prims = Vec::new();
        let mut contents = Vec::new();
        for (local_id, key, name, x, (item, item_name)) in HOLDERS {
            let object = ObjectKey::from(Uuid::from_u128(key));
            let mut prim = sl_fake_grid::world::box_prim(
                RegionLocalObjectId(local_id),
                object,
                owner,
                sl_proto::Vector {
                    x,
                    y: 124.0,
                    z: 25.5,
                },
                sl_proto::Vector {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            );
            let mut properties = sl_fake_grid::world::default_object_properties(&prim);
            properties.name = name.to_owned();
            prim.properties = Some(properties);
            prims.push(prim);
            let notecard = sl_proto::TaskInventoryItem {
                item_id: InventoryKey::from(Uuid::from_u128(item)),
                parent_task: object,
                asset_id: Some(AssetKey::from(fixture_id(AssetType::Notecard))),
                asset_type: AssetType::Notecard,
                inv_type: InventoryType::Notecard,
                name: item_name.to_owned(),
                ..sl_fake_grid::scenario::stock_script_item()
            };
            contents.push((local_id, notecard));
        }
        agent
            .with_world(|world, sim| {
                world.objects.extend(prims.iter().cloned());
                for (local_id, notecard) in contents {
                    let _stated = world.objects.set_contents(
                        RegionLocalObjectId(local_id),
                        sl_fake_grid::world::TaskInventory::stated(1, vec![notecard]),
                    );
                }
                sl_fake_grid::world::send_objects(sim, &prims, now)
            })
            .await
            .map_err(|error| format!("showing the holders: {error}"))?;
        Ok(())
    }

    /// Open the contents of the holder `name` from its pie, and return its
    /// window once its notecard is listed.
    async fn open_contents(
        alpha: &Viewer,
        (key, name, note): (u128, &str, &str),
    ) -> Result<UiLocator, BodyError> {
        let object = alpha.world().object_named(name).timeout(WAIT);
        let _pie = object.open_pie().await?;
        let _open = alpha
            .pie_slice(Locator::role(Role::MenuItem).name_key("pie-object-open"))
            .await?;
        let window = alpha
            .ui()
            .window(&format!("object-contents#{}", Uuid::from_u128(key)));
        let _listed = alpha
            .expect(&contents_row(&window, note))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(window)
    }

    /// The row of `window`'s list naming `note`.
    fn contents_row(window: &UiLocator, note: &str) -> UiLocator {
        window.get(Locator::role(Role::ListItem).name_containing(note))
    }

    /// Whether the row of `window`'s list naming `note` is selected.
    async fn row_selected(window: &UiLocator, note: &str) -> Result<bool, BodyError> {
        Ok(contents_row(window, note)
            .node()
            .await?
            .has_state(NodeState::Selected))
    }

    /// **One window per object** (`viewer-key-object-contents`): two objects'
    /// Open slices open two windows, each listing its own object; a row picked
    /// in one is not picked in the other; a double-click opens the notecard
    /// out of the object whose window it was in; and closing one window leaves
    /// the other.
    #[sl_e2e::stage_test]
    fn each_object_lists_its_contents_in_a_window_of_its_own() -> Result<(), TestError> {
        stage("contents_window_per_object")
            .region(home())
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                rez_holders(stage, "Alpha").await?;
                let [
                    (_, key_a, name_a, _, (item_a, note_a)),
                    (_, key_b, name_b, _, (_, note_b)),
                ] = HOLDERS;

                let first = open_contents(alpha, (key_a, name_a, note_a)).await?;
                // Out of the way: the second holder's pie opens where the
                // first window landed.
                let _moved = first
                    .test_id("floater-title-bar")
                    .drag_by(750.0, 0.0)
                    .await?;
                let second = open_contents(alpha, (key_b, name_b, note_b)).await?;
                let _both = alpha.expect(&first).to_be_visible().await?;
                // Each lists its own object, and only that.
                let strays = (
                    contents_row(&first, note_b).count().await?,
                    contents_row(&second, note_a).count().await?,
                );
                assert_eq!(strays, (0, 0), "a window lists the other object's contents");

                // A pick in one window is that window's alone.
                let _picked = contents_row(&second, note_b).click().await?;
                let _picked = contents_row(&first, note_a).click().await?;
                assert!(
                    row_selected(&first, note_a).await?,
                    "the click did not pick the row"
                );
                assert!(
                    row_selected(&second, note_b).await?,
                    "a pick in the first window cleared the second's"
                );

                // A double-click opens the notecard out of its own object.
                let _opened = contents_row(&first, note_a).double_click().await?;
                let editor = alpha.ui().window(&format!(
                    "notecard-editor#{}/{}",
                    Uuid::from_u128(key_a),
                    Uuid::from_u128(item_a)
                ));
                let _shown = alpha.expect(&editor).timeout(WAIT).to_be_visible().await?;
                close_window(alpha, &editor).await?;

                close_window(alpha, &first).await?;
                let _left = alpha.expect(&second).to_be_visible().await?;
                close_window(alpha, &second).await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- About Region's experiences and their pickers ---------------------

    /// The Region / Estate window's menu path.
    const REGION_ESTATE: [&str; 2] = ["menu-bar-world", "menu-bar-region-estate"];

    /// The estate's default experience, as the fake grid names it.
    const DEFAULT_EXPERIENCE: &str = "Fake Grid Estate Default";

    /// An experience the fake grid lists as trusted, beside the default.
    const TRUSTED_EXPERIENCE: &str = "Fake Grid Weather";

    /// The narrowest an experience row's name cell may be: room for a name,
    /// not an ellipsis.
    const NAME_CELL_MIN: f32 = 100.0;

    /// The fixture's land-scoped experience beside the default, which the
    /// Allowed picker offers.
    const LAND_EXPERIENCE: &str = "Fake Grid Arena";

    /// The grid-scoped experience the picker test blocks.
    const PICKED_EXPERIENCE: &str = "Fake Grid Tour";

    /// The About Region window of the region `id`.
    fn about_region(alpha: &Viewer, id: u128) -> UiLocator {
        alpha
            .ui()
            .window(&format!("about-region#{}", Uuid::from_u128(id)))
    }

    /// Open the Region / Estate window on the region the agent is in — the
    /// region `id` — on its Experiences tab.
    async fn experiences_tab(alpha: &Viewer, id: u128) -> Result<UiLocator, BodyError> {
        let _opened = alpha.menu_path(&REGION_ESTATE).await?;
        let window = about_region(alpha, id);
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-region-tab-experiences"))
            .click()
            .await?;
        Ok(window)
    }

    /// **The Region tab on each grid** (`gridspec-region-info`): the
    /// fly-over and search boxes only the `DispatchRegionInfo` capability can
    /// save are open to an estate manager on Second Life and greyed on
    /// OpenSim, which grants no such capability; and an Apply that saves a
    /// rating other than the handshake's raises the reference's
    /// `RegionMaturityChange` notice.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_region_tab_follows_each_grids_capability_and_rating(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("region_tab", flavour);
        stage(name)
            .region(home())
            .estate_manager("Alpha")
            .configure_grid(move |grid| grid.imitates(flavour))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _opened = alpha.menu_path(&REGION_ESTATE).await?;
                let window = about_region(alpha, HOME_ID);
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let fly_over = window.test_id("about-region-block-fly-over:checkbox");
                let search = window.test_id("about-region-block-parcel-search:checkbox");
                let fly = window.test_id("about-region-block-fly:checkbox");
                // The manager's rights arrive first: the plain box opens.
                let _open = alpha.expect(&fly).timeout(WAIT).to_be_enabled().await?;
                for only_over_the_capability in [&fly_over, &search] {
                    if flavour == ImitatedGrid::SecondLife {
                        let _open = alpha
                            .expect(only_over_the_capability)
                            .timeout(WAIT)
                            .to_be_enabled()
                            .await?;
                    } else {
                        let _greyed = alpha
                            .expect(only_over_the_capability)
                            .to_be_disabled()
                            .await?;
                    }
                }
                let _rated = window
                    .test_id("about-region-maturity-combo:combo")
                    .select_option(
                        Locator::role(Role::ListItem).name_key("about-region-rating-mature"),
                    )
                    .await?;
                // The Region, Debug and Terrain tabs each have an Apply;
                // the Region tab's is the first built.
                let _applied = window
                    .test_id("about-region-button:about-region-apply")
                    .nth(0)
                    .click()
                    .await?;
                let _notice = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("RegionMaturityChange")
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// Open the Region / Estate window on the region the agent is in — the
    /// region `id` — on its Terrain tab.
    async fn terrain_tab(alpha: &Viewer, id: u128) -> Result<UiLocator, BodyError> {
        let _opened = alpha.menu_path(&REGION_ESTATE).await?;
        let window = about_region(alpha, id);
        let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("about-region-tab-terrain"))
            .click()
            .await?;
        Ok(window)
    }

    /// One of the Terrain tab's owner-only buttons, by its label key.
    fn terrain_button(window: &UiLocator, key: &str) -> UiLocator {
        window.test_id(&format!("about-region-button:about-region-terrain-{key}"))
    }

    /// Wait for the modal notice `template`, then dismiss it with its OK — a
    /// modal alert refuses every other click while it is up.
    async fn acknowledge(alpha: &Viewer, template: &str) -> Result<(), BodyError> {
        let _notice = alpha
            .expect_notification()
            .timeout(WAIT)
            .to_show(template)
            .await?;
        let ok = alpha.ui().test_id("toast-button:OK");
        let _ok = ok.click().await?;
        let _gone = alpha.expect(&ok).to_be_detached().await?;
        Ok(())
    }

    /// A throwaway directory under the system temp dir, unique to this run.
    fn scratch_dir(label: &str) -> Result<std::path::PathBuf, BodyError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("sl-e2e-{label}-{}-{nanos}", std::process::id()));
        fs_err::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// **The Terrain tab's owner actions** (`viewer-region-options-terrain`):
    /// the region's owner downloads its heightmap to the file a save chooser
    /// names, uploads a file back (the grid receives exactly its bytes, under
    /// the file's own name), bakes after confirming, and an Apply whose
    /// elevation range is inverted asks first and sends once it is waved
    /// through.
    #[sl_e2e::stage_test]
    fn the_region_owner_transfers_raw_terrain_and_confirms_bake() -> Result<(), TestError> {
        stage("terrain_owner_actions")
            .region(home())
            .estate_manager("Alpha")
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let mut heard = stage.agent("Alpha").await?.events();
                let window = terrain_tab(alpha, HOME_ID).await?;
                let dir = scratch_dir("terrain-raw")?;

                // Download: a save chooser, and the file written where it says.
                let download = terrain_button(&window, "download-raw");
                let _open = alpha
                    .expect(&download)
                    .timeout(WAIT)
                    .to_be_enabled()
                    .await?;
                let _asked = download.click().await?;
                let saved = dir.join("island.raw");
                let dialog = alpha.answer_file_dialog(Some(&saved)).await?;
                assert_eq!(dialog.purpose, "about-region-terrain-raw-download");
                acknowledge(alpha, "FinishedRawDownload").await?;
                let raw = fs_err::read(&saved)?;
                assert!(
                    !raw.is_empty() && raw.len() % 13 == 0,
                    "a RAW heightmap is 13 bytes a sample: {} bytes",
                    raw.len()
                );

                // Upload: a changed copy, received byte for byte under its own
                // name — never the local directory.
                let mut changed = raw.clone();
                if let Some(height) = changed.first_mut() {
                    *height = height.wrapping_add(40);
                }
                let upload_file = dir.join("hills.raw");
                fs_err::write(&upload_file, &changed)?;
                let _asked = terrain_button(&window, "upload-raw").click().await?;
                let dialog = alpha.answer_file_dialog(Some(&upload_file)).await?;
                assert_eq!(dialog.purpose, "about-region-terrain-raw-upload");
                acknowledge(alpha, "RawUploadStarted").await?;
                let (filename, received) =
                    grid_hears(&mut heard, "terrain RAW upload", |event| match event {
                        ServerEvent::XferReceived { filename, data, .. } => {
                            Some((filename.clone(), data.clone()))
                        }
                        _ => None,
                    })
                    .await?;
                assert_eq!(filename, "hills.raw", "only the file's own name");
                assert!(received == changed, "the grid holds the uploaded bytes");

                // Bake: asked first, sent on OK.
                let _asked = terrain_button(&window, "bake").click().await?;
                acknowledge(alpha, "ConfirmBakeTerrain").await?;
                grid_hears(&mut heard, "terrain bake", |event| {
                    matches!(event, ServerEvent::TerrainBakeRequested).then_some(())
                })
                .await?;

                // An inverted range: the first corner's low above its high.
                let low = window.test_id("about-region-corner-low:field").nth(0);
                let _typed = low.fill("70").await?;
                low.press("Enter").await?;
                let high = window.test_id("about-region-corner-high:field").nth(0);
                let _typed = high.fill("10").await?;
                high.press("Enter").await?;
                // The Region, Debug and Terrain tabs each have an Apply, built
                // in that order.
                let _applied = window
                    .test_id("about-region-button:about-region-apply")
                    .nth(2)
                    .click()
                    .await?;
                let _asked = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("ConfirmTextureHeights")
                    .await?;
                let _yes = alpha.ui().test_id("toast-button:Yes").click().await?;
                let corner = grid_hears(&mut heard, "elevation ranges", |event| match event {
                    ServerEvent::EstateOwnerRequest { method, params, .. }
                        if method == "textureheights" =>
                    {
                        params.first().cloned()
                    }
                    _ => None,
                })
                .await?;
                let numbers: Vec<f32> = corner
                    .split_whitespace()
                    .filter_map(|word| word.parse().ok())
                    .collect();
                assert_eq!(numbers, [0.0, 70.0, 10.0], "corner 0 as typed: {corner}");
                fs_err::remove_dir_all(&dir)?;
                Ok(())
            })?;
        Ok(())
    }

    /// [`home`] with PBR terrain: all four detail slots name the material
    /// [`MATERIAL_B_ASSET`], which the scenario serves.
    fn pbr_terrain_home() -> RegionConfig {
        let mut region = home();
        region.terrain.composition.detail_textures = [Uuid::from_u128(MATERIAL_B_ASSET); 4];
        region
    }

    /// **The Terrain tab's PBR variant** (`viewer-region-options-terrain`): on
    /// a region whose detail slots are materials, the tab finds that out from
    /// what decodes, ticks "PBR Metallic Roughness", shows the material
    /// swatches and the Transforms section in place of the texture swatches —
    /// and an Apply sends the materials in the `texturedetail` slots and the
    /// edited transform over `ModifyRegion`.
    #[sl_e2e::stage_test]
    fn a_pbr_terrain_region_edits_its_materials_and_transforms() -> Result<(), TestError> {
        stage("terrain_pbr_variant")
            .region(pbr_terrain_home())
            .estate_manager("Alpha")
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let mut heard = agent.events();
                let window = terrain_tab(alpha, HOME_ID).await?;
                let _pbr = alpha
                    .expect(&window.test_id("about-region-terrain-pbr:checkbox"))
                    .timeout(WAIT)
                    .to_be_checked()
                    .await?;
                let material = window
                    .test_id("about-region-terrain-material:texture-swatch")
                    .nth(0);
                let _shown = alpha.expect(&material).to_be_visible().await?;
                let texture = window
                    .test_id("about-region-terrain-detail:texture-swatch")
                    .nth(0);
                let _hidden = alpha.expect(&texture).to_be_hidden().await?;

                // The first material's scale u, the first transform field, on
                // the Transforms sub-tab only a materials region shows.
                let _tab = window
                    .get(Locator::role(Role::Tab).name_key("about-region-terrain-transforms-tab"))
                    .click()
                    .await?;
                let scale_u = window
                    .test_id("about-region-terrain-transform:field")
                    .nth(0);
                let _shown = alpha.expect(&scale_u).to_be_visible().await?;
                let _typed = scale_u.fill("4").await?;
                scale_u.press("Enter").await?;
                let _applied = window
                    .test_id("about-region-button:about-region-apply")
                    .nth(2)
                    .click()
                    .await?;
                let slot = grid_hears(&mut heard, "material slots", |event| match event {
                    ServerEvent::EstateOwnerRequest { method, params, .. }
                        if method == "texturedetail" =>
                    {
                        params.first().cloned()
                    }
                    _ => None,
                })
                .await?;
                assert_eq!(
                    slot,
                    format!("0 {}", Uuid::from_u128(MATERIAL_B_ASSET)),
                    "the material goes in the slot"
                );
                let written = tokio::time::timeout(WAIT, async {
                    loop {
                        let scale = agent
                            .with_world(|world, _sim| {
                                world
                                    .terrain_material_overrides
                                    .0
                                    .first()
                                    .and_then(|slot| slot.get("ti"))
                                    .and_then(|infos| infos.as_array()?.first().cloned())
                                    .and_then(|info| info.get("s").cloned())
                            })
                            .await;
                        if let Some(scale) = scale {
                            return scale;
                        }
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                })
                .await
                .map_err(|_elapsed| "the grid never stored the transform")?;
                let scale: Vec<f32> = written
                    .as_array()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|value| value.as_f32())
                    .collect();
                assert_eq!(scale, [4.0, 1.0], "the edited scale u, v untouched");
                Ok(())
            })?;
        Ok(())
    }

    /// **The owner's buttons are the owner's**: a second estate manager, who
    /// does not own the region, sees Download / Upload RAW and Bake greyed
    /// while the tab's Apply stays live — as the reference's `owner_or_god`.
    /// The region is on textures, so the PBR switch is off and there is no
    /// Transforms tab.
    #[sl_e2e::stage_test]
    fn a_manager_who_does_not_own_the_region_cannot_transfer_terrain() -> Result<(), TestError> {
        stage("terrain_owner_actions_manager")
            .viewer("Beta")
            .region(home())
            // The first estate manager is the grid's estate owner.
            .estate_manager("Alpha")
            .estate_manager("Beta")
            .run(async |stage: &Stage| {
                let beta = &stage.viewer("Beta")?;
                let window = terrain_tab(beta, HOME_ID).await?;
                let apply = window
                    .test_id("about-region-button:about-region-apply")
                    .nth(2);
                let _live = beta.expect(&apply).timeout(WAIT).to_be_enabled().await?;
                // A textures region: the PBR switch off, no Transforms tab.
                let _textures = beta
                    .expect(&window.test_id("about-region-terrain-pbr:checkbox"))
                    .to_be_unchecked()
                    .await?;
                let _no_transforms = beta
                    .expect(&window.get(
                        Locator::role(Role::Tab).name_key("about-region-terrain-transforms-tab"),
                    ))
                    .to_be_hidden()
                    .await?;
                for key in ["download-raw", "upload-raw", "bake"] {
                    let _greyed = beta
                        .expect(&terrain_button(&window, key))
                        .to_be_disabled()
                        .await?;
                }
                Ok(())
            })?;
        Ok(())
    }

    /// The row of `list` (`trusted`, `allowed`, `blocked`) naming `name`.
    fn experience_row(window: &UiLocator, list: &str, name: &str) -> UiLocator {
        window
            .test_id(&format!("about-region-experiences-{list}:table"))
            .get(Locator::role(Role::ListItem).name_containing(name))
            .timeout(WAIT)
    }

    /// **The estate's default experience**: About Region's Experiences tab
    /// lists it in the Key list beside the region's trusted one, and only the
    /// trusted one's row offers Remove.
    #[sl_e2e::stage_test]
    fn the_default_experience_is_a_key_row_that_cannot_be_removed() -> Result<(), TestError> {
        stage("experiences_default")
            .region(home())
            .estate_manager("Alpha")
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let window = experiences_tab(alpha, HOME_ID).await?;
                let default = experience_row(&window, "trusted", DEFAULT_EXPERIENCE);
                let trusted = experience_row(&window, "trusted", TRUSTED_EXPERIENCE);
                let _listed = alpha.expect(&default).timeout(WAIT).to_be_visible().await?;
                let _beside = alpha.expect(&trusted).to_be_visible().await?;
                // Named in full, but also *shown*: the name's cell has room
                // beside the rating and the buttons, not an ellipsis.
                let name_cell = default.test_id("about-region-experiences-trusted:table-cell:0");
                let shown = bounds_of(alpha, &name_cell).await?;
                assert!(
                    shown.width >= NAME_CELL_MIN,
                    "the default experience's name has {shown:?} to show in"
                );
                let remove = |row: &UiLocator| row.test_id("about-region-experience-row:Remove");
                let _sticky = alpha.expect(&remove(&default)).to_be_hidden().await?;
                let _removable = alpha.expect(&remove(&trusted)).to_be_visible().await?;
                // The default is not on offer to allow, either.
                let _add = window
                    .test_id("about-region-button:about-region-experiences-add-allowed")
                    .click()
                    .await?;
                let picker = alpha.ui().window(&format!(
                    "experience-picker#about-region/{}/about-region-experience-allowed",
                    Uuid::from_u128(HOME_ID)
                ));
                // Allowed takes land-scoped experiences: the fixture's other
                // one is rated Moderate, so the filter must admit it.
                let _shown = alpha.expect(&picker).timeout(WAIT).to_be_visible().await?;
                let _rating = picker
                    .test_id("experience-picker-rating:combo")
                    .select_option(
                        Locator::role(Role::ListItem).name_key("experience-rating-moderate"),
                    )
                    .await?;
                let results = picker_search(alpha, &picker, "Fake Grid").await?;
                let _others = alpha
                    .expect(
                        &results
                            .get(Locator::role(Role::ListItem).name_containing(LAND_EXPERIENCE)),
                    )
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _excluded = alpha
                    .expect(
                        &results
                            .get(Locator::role(Role::ListItem).name_containing(DEFAULT_EXPERIENCE)),
                    )
                    .to_be_detached()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The notice an experience surface raises on a grid with no experiences.
    const EXPERIENCES_UNAVAILABLE: &str = "ViewerExperiencesUnavailable";

    /// **Experiences on a grid that has none**
    /// (`viewer-refused-capability-silent-drops`): the OpenSim flavour grants
    /// no experience capability, as a stock OpenSim does not. Region /
    /// Estate's Experiences tab shows a note in place of its three lists; the
    /// Experiences window says experiences are not available as it opens,
    /// instead of five lists waiting for replies that never come; and its
    /// search says so too, instead of "Searching…".
    ///
    /// Region / Estate first: its note follows the region's grants whenever
    /// they arrive, so seeing it is what says they have — the Experiences
    /// window reads them once, as it opens.
    #[sl_e2e::stage_test]
    fn experiences_say_they_are_unavailable_on_the_opensim_flavour() -> Result<(), TestError> {
        stage("experiences_unavailable_opensim")
            .region(home())
            .estate_manager("Alpha")
            .configure_grid(|grid| grid.imitates(ImitatedGrid::OpenSim))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let region = experiences_tab(alpha, HOME_ID).await?;
                let _note = alpha
                    .expect(&region.get(
                        Locator::role(Role::Text).name_key("about-region-experiences-unavailable"),
                    ))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _no_lists = alpha
                    .expect(&region.test_id("about-region-experiences-trusted:table"))
                    .to_be_hidden()
                    .await?;
                close_window(alpha, &region).await?;

                let _opened = alpha.menu_path(&EXPERIENCES).await?;
                let window = alpha.ui().window("experiences");
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let _said = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show(EXPERIENCES_UNAVAILABLE)
                    .await?;
                // The window opens on Allowed, as the reference's does.
                let _search = window
                    .get(Locator::role(Role::Tab).name_key("experiences-tab-search"))
                    .click()
                    .await?;
                let query = window.test_id("experiences-query:field");
                let _typed = query.fill("Fake Grid").await?;
                query.press("Enter").await?;
                let _status = alpha
                    .expect(&window.get(
                        Locator::role(Role::Text).name_containing("not available on this grid"),
                    ))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The Avatar ▸ Experiences menu path.
    const EXPERIENCES: [&str; 2] = ["menu-bar-avatar", "menu-bar-experiences"];

    /// The fake grid's tour experience — [`PICKED_EXPERIENCE`], one the agent
    /// has allowed — by id (`sl_fake_grid::experiences`, catalogue offset 1).
    const TOUR_ID: u128 = 0x00E4_0001;

    /// The fake grid's arena — [`LAND_EXPERIENCE`], a group's experience the
    /// agent administers — by id (catalogue offset 3).
    const ARENA_ID: u128 = 0x00E4_0003;

    /// How long a clicked experience row has to show as selected before the
    /// click is taken to have landed on another row.
    const ROW_SELECT_WAIT: Duration = Duration::from_secs(5);

    /// How many times an experience row is clicked before giving up.
    const ROW_SELECT_TRIES: u32 = 5;

    /// From the open Experiences window, open the profile of the experience
    /// `(id, name)` listed on the tab `tab` (its panel `panel` and table
    /// `table`), and answer the profile window once it names it.
    ///
    /// The row is clicked until it is the selected one. A row whose
    /// experience has not been described yet shows its short id, which sorts
    /// before every name, so when a description arrives between finding the
    /// row and pressing on it, the rows swap and the press lands on the
    /// neighbour. Profile would then open the neighbour's profile.
    async fn experience_profile(
        alpha: &Viewer,
        (tab, panel, table): (&str, u32, &str),
        (id, name): (u128, &str),
    ) -> Result<UiLocator, BodyError> {
        let window = alpha.ui().window("experiences");
        let _tab = window
            .get(Locator::role(Role::Tab).name_key(tab))
            .click()
            .await?;
        let pane = window.test_id(&format!("experiences-tabs:panel:{panel}"));
        let rows = pane.test_id(&format!("{table}:table"));
        let row = Locator::role(Role::ListItem).name_containing(name);
        for attempt in 1..=ROW_SELECT_TRIES {
            let _row = rows.get(row.clone()).timeout(WAIT).click().await?;
            let selected = alpha
                .expect(&rows.get(row.clone().selected(true)))
                .timeout(ROW_SELECT_WAIT)
                .to_be_attached()
                .await;
            match selected {
                Ok(_selected) => break,
                Err(error) if attempt == ROW_SELECT_TRIES => return Err(error.into()),
                Err(error) => {
                    tracing::info!(name, attempt, %error, "the row click selected another row");
                }
            }
        }
        let _profile = pane.test_id("experiences-action:profile").click().await?;
        let profile = alpha
            .ui()
            .window(&format!("experience-profile#{}", Uuid::from_u128(id)));
        let _named = alpha
            .expect(&profile.get(Locator::role(Role::Text).name_containing(name)))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(profile)
    }

    /// **An experience's profile shows what Second Life sends**: the tour the
    /// agent has allowed carries the word `last` as its home location — as
    /// about one aditi record in five does — and reads "(last location)",
    /// with no Group row; the arena the agent administers is a group's
    /// experience and shows the Group row beside its owner.
    #[sl_e2e::stage_test]
    fn an_experience_profile_shows_its_location_word_and_its_group() -> Result<(), TestError> {
        stage("experience_profile_fields")
            .region(home())
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _opened = alpha.menu_path(&EXPERIENCES).await?;
                let _shown = alpha
                    .expect(&alpha.ui().window("experiences"))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let group = |profile: &UiLocator| {
                    profile.get(Locator::role(Role::Text).name_key("experience-profile-group"))
                };
                let tour = experience_profile(
                    alpha,
                    ("experiences-tab-allowed", 1, "experiences-allowed"),
                    (TOUR_ID, PICKED_EXPERIENCE),
                )
                .await?;
                let _last = alpha
                    .expect(&tour.get(Locator::role(Role::Text).name_containing("(last location)")))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _no_group = alpha.expect(&group(&tour)).to_be_hidden().await?;
                // It sits over the Experiences window's tab strip.
                let _closed = tour.test_id("floater-button:close").click().await?;
                let arena = experience_profile(
                    alpha,
                    ("experiences-tab-admin", 3, "experiences-admin"),
                    (ARENA_ID, LAND_EXPERIENCE),
                )
                .await?;
                let _group = alpha
                    .expect(&group(&arena))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// Search `picker` for `term`, and answer its results table.
    async fn picker_search(
        alpha: &Viewer,
        picker: &UiLocator,
        term: &str,
    ) -> Result<UiLocator, BodyError> {
        let _shown = alpha.expect(picker).timeout(WAIT).to_be_visible().await?;
        let query = picker.test_id("experience-picker-query:field");
        let _typed = query.fill(term).await?;
        query.press("Enter").await?;
        Ok(picker.test_id("experience-picker-results:table"))
    }

    /// **One picker per window**: About Region on the home region and Add on
    /// its Blocked list; a teleport next door, About Region there too — a
    /// second window, keyed by the other region — and Add on its Blocked list
    /// opens a second picker rather than taking over the first. A pick in the
    /// second lands in the second window's list and is posted once, while the
    /// first window's list and picker are untouched. Each picker closes with
    /// the window that opened it.
    #[sl_e2e::stage_test]
    fn two_region_windows_each_get_their_own_picker_and_pick() -> Result<(), TestError> {
        stage("experience_picker_per_window")
            .region(home())
            .region(neighbour())
            .estate_manager("Alpha")
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let picker_of = |id: u128| {
                    alpha.ui().window(&format!(
                        "experience-picker#about-region/{}/about-region-experience-blocked",
                        Uuid::from_u128(id)
                    ))
                };
                let add = "about-region-button:about-region-experiences-add-blocked";

                let first = experiences_tab(alpha, HOME_ID).await?;
                let _first_add = first.test_id(add).click().await?;
                let first_picker = picker_of(HOME_ID);
                let _first_open = alpha
                    .expect(&first_picker)
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;

                teleport_by_map(alpha, NEIGHBOUR).await?;
                let second = experiences_tab(alpha, NEIGHBOUR_ID).await?;
                let _second_add = second.test_id(add).click().await?;
                let second_picker = picker_of(NEIGHBOUR_ID);
                let _second_open = alpha
                    .expect(&second_picker)
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _both = alpha.expect(&first_picker).to_be_attached().await?;

                let mut heard = stage.agent("Alpha").await?.events();
                let results = picker_search(alpha, &second_picker, PICKED_EXPERIENCE).await?;
                let _row = results
                    .get(Locator::role(Role::ListItem).name_containing(PICKED_EXPERIENCE))
                    .timeout(WAIT)
                    .click()
                    .await?;
                let _picked = second_picker
                    .get(Locator::role(Role::Button).name_key("experience-picker-select"))
                    .click()
                    .await?;
                let posted = grid_hears(&mut heard, "blocked-list post", |event| match event {
                    ServerEvent::RegionExperiencesSet { blocked, .. } => Some(blocked.clone()),
                    _ => None,
                })
                .await?;
                assert_eq!(
                    posted.len(),
                    2,
                    "the stock blocked experience and the picked one: {posted:?}"
                );
                let _second_lists = alpha
                    .expect(&experience_row(&second, "blocked", PICKED_EXPERIENCE))
                    .timeout(WAIT)
                    .to_be_attached()
                    .await?;
                let _first_does_not = alpha
                    .expect(&experience_row(&first, "blocked", PICKED_EXPERIENCE))
                    .to_be_detached()
                    .await?;
                let _first_waits = alpha.expect(&first_picker).to_be_attached().await?;

                // The second window is on top: close it, then the first.
                close_window(alpha, &second).await?;
                let _second_gone = alpha.expect(&second_picker).to_be_detached().await?;
                let _first_stays = alpha.expect(&first_picker).to_be_attached().await?;
                close_window(alpha, &first).await?;
                let _first_gone = alpha.expect(&first_picker).to_be_detached().await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- A dirty editor's close -------------------------------------------

    /// The sky editor's floater id.
    const SKY_EDITOR: &str = "settings-editor-sky";

    /// The confirmation an editor with unsaved changes asks before closing.
    const CONFIRM_LOSS: &str = "SettingsConfirmLoss";

    /// **A dirty editor asks before it closes**: a new sky from My
    /// Environments, opened in the sky editor and a knob moved, is asked to
    /// close by its ✕ — it stays, and asks; No keeps it open; asked again,
    /// Yes closes it.
    #[sl_e2e::stage_test]
    fn a_sky_editor_with_unsaved_changes_asks_before_it_closes() -> Result<(), TestError> {
        stage("dirty_editor_close").run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let _opened = alpha
                .menu_path(&[
                    "menu-bar-world",
                    "menu-bar-environment",
                    "menu-bar-my-environments",
                ])
                .await?;
            let environments = alpha.ui().window("my-environments");
            let _created = environments
                .test_id("my-environments-new-sky:button")
                .click()
                .await?;
            // A live account may still hold a new sky of a run that failed
            // before it deleted its own: any of them will do.
            let row = new_skies(&environments).nth(0).timeout(WAIT);
            let _menu = row.right_click().await?;
            let _edit = alpha
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-my-env-edit"))
                .click()
                .await?;
            let editor = alpha.ui().window(SKY_EDITOR);
            let _shown = alpha.expect(&editor).timeout(WAIT).to_be_visible().await?;
            editor
                .test_id("settings-editor-sky-haze-density:slider")
                .press("End")
                .await?;
            let close = editor.test_id("floater-button:close");

            let _asked = close.click().await?;
            let _confirm = alpha
                .expect_notification()
                .timeout(WAIT)
                .to_show(CONFIRM_LOSS)
                .await?;
            let _kept = alpha.expect(&editor).to_be_visible().await?;
            let no = alpha.ui().test_id("toast-button:Cancel");
            let _no = no.click().await?;
            let _answered = alpha.expect(&no).to_be_detached().await?;
            let _still = alpha.expect(&editor).to_be_visible().await?;

            let _again = close.click().await?;
            let _yes = alpha.ui().test_id("toast-button:OK").click().await?;
            let _closed = alpha.expect(&editor).to_be_hidden().await?;
            delete_new_skies(alpha, &environments).await
        })?;
        Ok(())
    }

    /// The rows of My Environments' new skies.
    fn new_skies(environments: &UiLocator) -> UiLocator {
        environments.get(Locator::role(Role::ListItem).name_containing("New Sky"))
    }

    /// Delete every new sky My Environments lists, one at a time: a live
    /// grid keeps each in the account's inventory, so a run that left its
    /// own makes the next one's ambiguous.
    async fn delete_new_skies(alpha: &Viewer, environments: &UiLocator) -> Result<(), BodyError> {
        let rows = new_skies(environments);
        loop {
            let listed = rows.count().await?;
            if listed == 0 {
                return Ok(());
            }
            let _picked = rows.nth(0).click().await?;
            let _deleted = environments
                .test_id("my-environments-delete:button")
                .click()
                .await?;
            let _asked = alpha
                .expect_notification()
                .timeout(WAIT)
                .to_show("DeleteItems")
                .await?;
            let _yes = alpha.ui().test_id("toast-button:Yes").click().await?;
            tokio::time::timeout(WAIT, async {
                while rows.count().await? >= listed {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Ok::<_, BodyError>(())
            })
            .await
            .map_err(|_elapsed| "a deleted new sky stayed in My Environments")??;
        }
    }

    // ---- Inventory icons --------------------------------------------------

    /// **One icon per clothing layer**: each clothing item in the inventory
    /// shows its own layer's glyph beside its name — not every one the shirt.
    #[sl_e2e::stage_test]
    fn every_clothing_layer_shows_its_own_icon() -> Result<(), TestError> {
        stage("clothing_icons")
            .region(home())
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let inventory = inventory(alpha, "Layer").await?;
                for (layer, glyph) in LAYERS {
                    let row = item_row(&inventory, &layer_item_name(layer));
                    // Attached, not visible: the list is taller than its
                    // window, and a row below the fold is still bound.
                    let _icon = alpha
                        .expect(&row.get(Locator::role(Role::Text).named(glyph)))
                        .timeout(WAIT)
                        .to_be_attached()
                        .await
                        .map_err(|error| format!("the {layer:?} item's icon: {error}"))?;
                }
                Ok(())
            })?;
        Ok(())
    }

    // ---- About Landmark ---------------------------------------------------
    //
    // The parcel rows of this window (name, rating, owner, traffic, area) come
    // from the parcel's *listing* (`ParcelInfoReply`). These tests need
    // `Need::GridControl`, so they run against the fake grid only, which
    // answers a listing from the live parcel record. If one is ever ported to
    // the live OpenSim (`SL_E2E_GRID=opensim`) and a row shows the parcel as
    // it was before an edit, that is OpenSim's listing cache — an entry lives
    // 30 s past its last read, so reopening the window to look again keeps the
    // stale answer alive. Wait ~45 s without opening anything that asks for
    // the listing. Measured by the `parcel-info-dwell` conformance case
    // (`LISTING_CACHE_WAIT`); written up in `book/src/gridspec/land.md`,
    // § Parcel info.

    /// The About Landmark window of the seeded landmark.
    fn about_landmark(alpha: &Viewer) -> UiLocator {
        alpha
            .ui()
            .window(&format!("about-landmark#{}", Uuid::from_u128(LANDMARK.0)))
    }

    /// The landmark's new title and notes.
    const NEW_TITLE: &str = "Stage Landmark Renamed";

    /// The notes the test writes.
    const NEW_NOTES: &str = "Where the stage starts";

    /// Whether `event` rewrites the seeded landmark's name and description in
    /// a way `wanted` accepts — over the legacy `UpdateInventoryItem` or the
    /// inventory API's item patch, whichever the viewer used.
    fn landmark_written(event: &ServerEvent, wanted: impl Fn(&str, &str) -> bool) -> Option<()> {
        let landmark = InventoryKey::from(Uuid::from_u128(LANDMARK.0));
        let written = match event {
            ServerEvent::UpdateAgentInventoryItems { items, .. } => items.iter().any(|updated| {
                updated.item.item_id == landmark
                    && wanted(&updated.item.name, &updated.item.description)
            }),
            ServerEvent::InventoryItemUpdated {
                item_id,
                name,
                description,
            } => *item_id == landmark && wanted(name, description),
            _ => false,
        };
        written.then_some(())
    }

    /// **About Landmark, the listing's flags**: a landmark onto a group's
    /// parcel in an adult region is rated Adult and owned by the group on
    /// either grid. The two pack an adult rating differently in the listing's
    /// flags byte — Second Life sets the moderate bit beside the adult one,
    /// OpenSim does not — and group ownership is the bit this viewer once took
    /// for "for sale" (`gridspec-parcel-info-dwell`).
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn about_landmark_reads_the_rating_and_the_group_owner_on_each_grid(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("about_landmark_flags", flavour);
        stage(name)
            .region(adult_group_home())
            .configure_grid(move |grid| grid.imitates(flavour))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                inventory_item_menu(alpha, "Landmarks", LANDMARK.1, "menu-inv-about-landmark")
                    .await?;
                let window = about_landmark(alpha);
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let _rated = alpha
                    .expect(&window.get(Locator::role(Role::Text).named("Adult")))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                // No grid here knows the group's name, so the row shows its
                // id the way an unresolved group is shown — in brackets,
                // which an agent of that id never is.
                let group = GroupKey::from(Uuid::from_u128(LANDLORD_GROUP));
                let _owned = alpha
                    .expect(&window.get(Locator::role(Role::Text).named(format!("({group})"))))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// **About Landmark**: opened from the inventory row's About Landmark
    /// entry, it resolves the landmark to its region and coordinates, the
    /// parcel's name and snapshot; Copy SLURL puts the SLURL where a paste
    /// finds it; a title and a notes edit, each committed with Enter, reach
    /// the grid as the item's new name and description.
    #[sl_e2e::stage_test]
    fn about_landmark_fills_its_rows_copies_its_slurl_and_commits_edits() -> Result<(), TestError> {
        stage("about_landmark")
            .region(home())
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                inventory_item_menu(alpha, "Landmarks", LANDMARK.1, "menu-inv-about-landmark")
                    .await?;
                let window = about_landmark(alpha);
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let text = |content: &str| window.get(Locator::role(Role::Text).named(content));
                let (x, y, z) = LANDMARK_AT;
                let region_line = format!("{} ({x}, {y}, {z})", stage.home_region());
                let _region = alpha
                    .expect(
                        &window.get(Locator::role(Role::Text).name_containing(stage.home_region())),
                    )
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _parcel = alpha
                    .expect(&text("Fake Grid Parcel"))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                // Every "(loading)" is gone once the rows resolve and the
                // snapshot lands (its placeholder goes with it), and the box
                // never says it has no image.
                let _resolved = alpha
                    .expect(&text("(loading)"))
                    .timeout(WAIT)
                    .to_be_detached()
                    .await?;
                let _pictured = alpha.expect(&text("(no image)")).to_be_detached().await?;

                let _copied = window
                    .test_id("about-landmark:about-landmark-copy-slurl")
                    .click()
                    .await?;
                let bar = alpha.ui().test_id("nearby-chat-bar").role(Role::Textbox);
                let _focused = bar.click().await?;
                bar.press("Ctrl+V").await?;
                let pasted = alpha.expect(&bar).to_contain_text("secondlife").await?;
                let slurl = pasted
                    .first()
                    .and_then(|node| match &node.value {
                        Some(sl_automation_proto::NodeValue::Text(text)) => Some(text.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                assert!(
                    slurl.contains(&stage.home_region().replace(' ', "%20"))
                        && slurl.contains("/100/90/25"),
                    "the SLURL names the region and the landmark's place: {slurl:?} (the region \
                     line reads {region_line:?})"
                );
                let _cleared = bar.fill("").await?;

                let mut heard = stage.agent("Alpha").await?.events();
                let title = window.test_id("about-landmark-name:field");
                let _titled = title.fill(NEW_TITLE).await?;
                title.press("Enter").await?;
                grid_hears(&mut heard, "title edit", |event| {
                    landmark_written(event, |name, _notes| name == NEW_TITLE)
                })
                .await?;
                let notes = window.test_id("about-landmark-notes:field");
                let _noted = notes.fill(NEW_NOTES).await?;
                notes.press("Enter").await?;
                grid_hears(&mut heard, "notes edit", |event| {
                    landmark_written(event, |_name, notes| notes == NEW_NOTES)
                })
                .await
            })?;
        Ok(())
    }

    // ---- The About window's simulator line --------------------------------

    /// The neighbour's simulator, unlike the home region's stock one.
    const NEIGHBOUR_SIMULATOR: &str = "Stage Neighbour Simulator 7.1";

    /// **The simulator line follows a teleport**: two regions whose
    /// simulators name themselves differently; the About window's support
    /// block names the home one, and after a teleport the neighbour's.
    #[sl_e2e::stage_test]
    fn the_about_simulator_line_names_each_regions_own_simulator() -> Result<(), TestError> {
        let neighbour = RegionConfig {
            simulator_version: Some(NEIGHBOUR_SIMULATOR.to_owned()),
            ..neighbour()
        };
        stage("about_simulator_version")
            .region(RegionConfig::default())
            .region(neighbour)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let about_path = ["menu-bar-help", "menu-bar-about"];
                let _opened = alpha.menu_path(&about_path).await?;
                let block = alpha
                    .ui()
                    .window("about")
                    .test_id("about:info:support-block");
                let _home = alpha
                    .expect(&block)
                    .to_contain_text("Simulator version: sl-fake-grid")
                    .await?;
                let _closed = alpha.menu_path(&about_path).await?;
                teleport_by_map(alpha, NEIGHBOUR).await?;
                let _reopened = alpha.menu_path(&about_path).await?;
                let _there = alpha
                    .expect(&block)
                    .timeout(WAIT)
                    .to_contain_text(&format!("Simulator version: {NEIGHBOUR_SIMULATOR}"))
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Search ----------------------------------------------------------

    /// **The search window says why it shows nothing**: a people search for
    /// two letters is refused as the reference refuses it — Second Life
    /// would answer it with nothing at all — and a places search for a word
    /// no parcel has reads "Nothing found" where the grid says so (Second
    /// Life, and the fake grid imitating it), and is said to be unanswered
    /// where the grid never answers one (OpenSim, and the fake grid
    /// imitating it) rather than left reading "No results"
    /// (`book/src/gridspec/search.md`).
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_search_window_says_why_it_shows_nothing(flavour: ImitatedGrid) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("search_status_line", flavour);
        stage(name)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let search = alpha.open_floater("search").await?;
                let tab = |key: &str| search.get(Locator::role(Role::Tab).name_key(key));
                let query = search.test_id("search-query:field");

                let _people = tab("search-tab-people").click().await?;
                let _typed = query.fill("ab").await?;
                query.press("Enter").await?;
                let _short = alpha
                    .expect(&search.test_id("search-status-people"))
                    .timeout(WAIT)
                    .to_contain_text("The search text is too short")
                    .await?;

                let answered = match stage.on_grid() {
                    Grid::Fake => flavour == ImitatedGrid::SecondLife,
                    Grid::Aditi => true,
                    _ => false,
                };
                let _places = tab("search-tab-places").click().await?;
                let _typed = query.fill("castle").await?;
                query.press("Enter").await?;
                let places = search.test_id("search-status-places");
                let _status = alpha
                    .expect(&places)
                    .timeout(WAIT)
                    .to_contain_text(if answered {
                        "Nothing found"
                    } else {
                        "The grid did not answer this search"
                    })
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// Pick the content rating whose name is `key` in Preferences, and close
    /// the window with OK.
    async fn prefer_rating(alpha: &Viewer, key: &str) -> Result<(), BodyError> {
        let window = alpha.open_floater("preferences").await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key("preferences-tab-general"))
            .click()
            .await?;
        let _picked = window
            .test_id("preferences-row-maturity:combo")
            .select_option(Locator::role(Role::ListItem).name_key(key))
            .await?;
        let _ok = window
            .test_id("preferences:button:preferences-ok")
            .click()
            .await?;
        Ok(())
    }

    /// **A search never asks for a rating above the preference**: with every
    /// rating ticked, the flags the grid receives are General's alone while
    /// the preference is General, with the other boxes disabled, and all
    /// three again, boxes and flags, once it is Adult.
    #[sl_e2e::stage_test]
    fn a_search_asks_for_no_rating_above_the_preference() -> Result<(), TestError> {
        stage("search_ratings")
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let mut heard = stage.agent("Alpha").await?.events();
                let every = DirFindFlags::INC_PG
                    .union(DirFindFlags::INC_MATURE)
                    .union(DirFindFlags::INC_ADULT);
                let general = DirFindFlags::INC_PG.union(DirFindFlags::PG_SIMS_ONLY);

                // The account prefers Adult; tick the one box that starts off.
                let search = alpha.open_floater("search").await?;
                let _places = search
                    .get(Locator::role(Role::Tab).name_key("search-tab-places"))
                    .click()
                    .await?;
                let panel = search.test_id("search-tabs:panel:3");
                let moderate = panel.test_id("search-maturity-moderate:checkbox");
                let adult = panel.test_id("search-maturity-adult:checkbox");
                let _enabled = alpha.expect(&adult).timeout(WAIT).to_be_enabled().await?;
                let _ticked = adult.click().await?;
                let _is_ticked = alpha.expect(&adult).timeout(WAIT).to_be_checked().await?;

                for (preference, wanted) in [
                    (None, every),
                    (Some("preferences-maturity-general"), general),
                    (Some("preferences-maturity-adult"), every),
                ] {
                    if let Some(key) = preference {
                        prefer_rating(alpha, key).await?;
                    }
                    for rated in [&moderate, &adult] {
                        let rated = alpha.expect(rated).timeout(WAIT);
                        let _gated = if wanted == general {
                            rated.to_be_disabled().await?
                        } else {
                            rated.to_be_enabled().await?
                        };
                    }
                    // The ticks stay as the resident left them.
                    let _kept = alpha.expect(&adult).timeout(WAIT).to_be_checked().await?;
                    let query = search.test_id("search-query:field");
                    let _typed = query.fill("castle").await?;
                    query.press("Enter").await?;
                    let flags = grid_hears(&mut heard, "places search", |event| match event {
                        ServerEvent::DirPlacesQuery { flags, .. } => Some(*flags),
                        _ => None,
                    })
                    .await?;
                    assert_eq!(
                        flags,
                        wanted.union(DirFindFlags::DWELL_SORT),
                        "after picking {preference:?}"
                    );
                }
                Ok(())
            })?;
        Ok(())
    }

    /// Wait until the grid has stored `preference` as Alpha's maturity
    /// preference.
    async fn grid_stores_preference(stage: &Stage, preference: &str) -> Result<(), BodyError> {
        let agent = stage.agent("Alpha").await?;
        tokio::time::timeout(WAIT, async {
            while agent
                .with_sim(|sim| sim.agent_preferences().max_access_pref.clone())
                .await
                .as_deref()
                != Some(preference)
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .map_err(|_elapsed| format!("the grid never stored the preference {preference}").into())
    }

    /// **A border shut for a region's rating offers to open it**: an agent
    /// that prefers General is kept out of the Moderate region next door and
    /// asked whether to change that; OK stores the new preference with the
    /// grid, and the same crossing goes through.
    #[sl_e2e::stage_test]
    fn a_border_shut_for_its_rating_offers_to_change_the_preference() -> Result<(), TestError> {
        stage("border_rating")
            .region(home())
            .region(RegionConfig {
                maturity: Maturity::Mature,
                ..neighbour()
            })
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                prefer_rating(alpha, "preferences-maturity-general").await?;
                grid_stores_preference(stage, "PG").await?;

                let agent = stage.agent("Alpha").await?;
                let landing = RegionCoordinates::new(2.0, 128.0, 25.0);
                let east = sl_proto::Vector {
                    x: 3.0,
                    y: 0.0,
                    z: 0.0,
                };
                let refused = stage
                    .grid()?
                    .cross_agent(&agent, NEIGHBOUR, landing, east.clone())
                    .await;
                assert!(
                    matches!(refused, Err(sl_fake_grid::Error::EntryRefused { .. })),
                    "{refused:?}"
                );
                acknowledge(alpha, "RegionEntryAccessBlocked_Change").await?;
                grid_stores_preference(stage, "M").await?;

                let _crossed = stage
                    .grid()?
                    .cross_agent(&agent, NEIGHBOUR, landing, east)
                    .await
                    .map_err(|error| format!("the second crossing: {error}"))?;
                let _over = alpha
                    .expect_state(Probe::Agent)
                    .at("/region/name")
                    .timeout(WAIT)
                    .to_equal(json!(NEIGHBOUR))
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// **A border shut to the account offers no change**: an account that may
    /// see nothing above General is told so, and its preference stays.
    #[sl_e2e::stage_test]
    fn a_border_shut_to_the_account_offers_no_change() -> Result<(), TestError> {
        stage("border_ceiling")
            .region(home())
            .region(RegionConfig {
                maturity: Maturity::Mature,
                ..neighbour()
            })
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .maturity_ceiling("Alpha", Maturity::Pg)
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let refused = stage
                    .grid()?
                    .cross_agent(
                        &agent,
                        NEIGHBOUR,
                        RegionCoordinates::new(2.0, 128.0, 25.0),
                        sl_proto::Vector {
                            x: 3.0,
                            y: 0.0,
                            z: 0.0,
                        },
                    )
                    .await;
                assert!(
                    matches!(refused, Err(sl_fake_grid::Error::EntryRefused { .. })),
                    "{refused:?}"
                );
                let _told = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("RegionEntryAccessBlocked_AdultsOnlyContent")
                    .await?;
                // Cancel: OK would open the page on maturity ratings.
                let cancel = alpha.ui().test_id("toast-button:Cancel");
                let _declined = cancel.click().await?;
                let _gone = alpha.expect(&cancel).to_be_detached().await?;
                grid_stores_preference(stage, "PG").await?;
                Ok(())
            })?;
        Ok(())
    }

    /// An offer of a teleport into the Moderate region next door, as Second
    /// Life sends one. Its id is a packed place, which the fake grid reads on
    /// either flavour, so that it needs nobody to stand there.
    fn offer_next_door(stage: &Stage) -> Result<InstantMessage, BodyError> {
        let region_handle = stage
            .grid()?
            .region_handle(NEIGHBOUR)
            .ok_or("the stage has no neighbour region")?;
        let lure = sl_proto::FakeParcelId {
            region_handle,
            x: 100,
            y: 100,
            z: 30,
        }
        .to_uuid();
        two_avatars::lure_from_stranger(
            stage,
            "Alpha",
            ImDialog::LureUser,
            lure,
            b"256256|256000|100|100|30|-1|0|-0|M \0",
        )
    }

    /// **A teleport offer above the preference asks before it is taken**: an
    /// agent that prefers General is offered a teleport into the Moderate
    /// region next door, whose card offers to change the preference; agreeing
    /// stores it with the grid and then carries the teleport out. The grid
    /// refuses an offer taken ahead of the preference, so arriving shows the
    /// order.
    #[sl_e2e::stage_test]
    fn a_teleport_offer_above_the_preference_changes_it_first() -> Result<(), TestError> {
        stage("lure_rating")
            .region(home())
            .region(RegionConfig {
                maturity: Maturity::Mature,
                ..neighbour()
            })
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                prefer_rating(alpha, "preferences-maturity-general").await?;
                grid_stores_preference(stage, "PG").await?;

                two_avatars::deliver(stage, "Alpha", &offer_next_door(stage)?).await?;
                let _asked = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("TeleportOffered_MaturityExceeded")
                    .await?;
                two_avatars::answer_offer(alpha, "Accept").await?;
                grid_stores_preference(stage, "M").await?;
                let _arrived = alpha
                    .expect_state(Probe::Agent)
                    .at("/region/name")
                    .timeout(WAIT)
                    .to_equal(json!(NEIGHBOUR))
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// **A teleport offer the account may not take is declined for it**: an
    /// account that may see nothing above General is told of the offer with
    /// nothing to press, and the offerer is told that it cannot come.
    #[sl_e2e::stage_test]
    fn a_teleport_offer_closed_to_the_account_is_declined() -> Result<(), TestError> {
        stage("lure_ceiling")
            .region(home())
            .region(RegionConfig {
                maturity: Maturity::Mature,
                ..neighbour()
            })
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .maturity_ceiling("Alpha", Maturity::Pg)
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let mut heard = stage.agent("Alpha").await?.events();
                let offer = offer_next_door(stage)?;
                two_avatars::deliver(stage, "Alpha", &offer).await?;
                let _told = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("TeleportOffered_MaturityBlocked")
                    .await?;
                for dialog in [ImDialog::Message, ImDialog::LureDeclined] {
                    let _answer = two_avatars::grid_hears(
                        &mut heard,
                        "answer to the closed offer",
                        |event| {
                            matches!(event, ServerEvent::InstantMessage(im)
                                if im.dialog == dialog
                                    && im.to_agent_id == offer.from_agent_id
                                    && (dialog == ImDialog::Message || im.id == offer.id))
                        },
                    )
                    .await?;
                }
                assert_eq!(
                    two_avatars::offer_card(alpha).count().await?,
                    0,
                    "there is nothing to answer"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// **The search window on a live grid**: on Second Life the Land tab
    /// names each row's type from the grid's land products (the event-queue
    /// rows' `ProductSKU`, looked up in `ProductInfoRequest`), and "Any"
    /// places, sent as `C_ANY`, fill a page; on OpenSim, which answers
    /// neither search, both tabs say the grid did not answer
    /// (`book/src/gridspec/search.md`).
    #[sl_e2e::stage_test]
    fn the_search_window_on_a_live_grid_names_land_types() -> Result<(), TestError> {
        stage("search_live")
            .needs(Need::LiveGrid(
                "a grid's own search index and land products",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let second_life = stage.on_grid() == Grid::Aditi;
                let search = alpha.open_floater("search").await?;
                let tab = |key: &str| search.get(Locator::role(Role::Tab).name_key(key));
                let query = search.test_id("search-query:field");
                let unanswered = "The grid did not answer this search";

                let _land = tab("search-tab-land").click().await?;
                query.press("Enter").await?;
                if second_life {
                    // Every land product's description but one is "kind /
                    // size": a row naming one has its type from the list.
                    let _named = alpha
                        .expect(
                            &search
                                .test_id("search-land:table")
                                .get(Locator::role(Role::ListItem).name_containing(" / ")),
                        )
                        .timeout(WAIT)
                        .to_be_visible()
                        .await?;
                } else {
                    let _silent = alpha
                        .expect(&search.test_id("search-status-land"))
                        .timeout(WAIT)
                        .to_have_text(unanswered)
                        .await?;
                }

                let _places = tab("search-tab-places").click().await?;
                let _typed = query.fill("linden").await?;
                query.press("Enter").await?;
                let places = search.test_id("search-status-places");
                let wanted = if second_life {
                    // Fluent isolates each interpolated number.
                    "Showing \u{2068}1\u{2069}\u{2013}\u{2068}100\u{2069}"
                } else {
                    unanswered
                };
                let _paged = alpha
                    .expect(&places)
                    .timeout(WAIT)
                    .to_have_text(wanted)
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Region restart ----------------------------------------------------

    /// The template the restart countdown card reports as.
    const RESTART_CARD: &str = "RegionRestarting";

    /// **A region restart notice opens one countdown card**, from Second
    /// Life's keyed alert and from OpenSim's spelled-out agent alert alike, and
    /// not the alert's own toast; the card counts down, and a "Region restart
    /// cancelled." notice closes it (`book/src/gridspec/estate.md`).
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_restart_notice_counts_down_and_a_cancellation_closes_it(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("restart_countdown", flavour);
        stage(name)
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let agent_id = stage.agent_id("Alpha")?;
                let notice = sl_fake_grid::estate::restart_notice(
                    flavour.estate_policy().restart_notice,
                    30,
                    &RegionConfig::default().name,
                );
                let now = agent.now();
                agent
                    .with_sim(|sim| match &notice {
                        sl_fake_grid::estate::Notice::AgentAlert(text) => {
                            sim.send_agent_alert_message(agent_id, false, text, now)
                        }
                        sl_fake_grid::estate::Notice::Alert { message, info } => {
                            sim.send_alert_message(message, info, &[], now)
                        }
                    })
                    .await
                    .map_err(|error| format!("sending the notice: {error}"))?;
                let _shown = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show(RESTART_CARD)
                    .await?;
                // It counts down from 30, so it soon reads 2x (Fluent sets
                // the number in isolation marks).
                let countdown = alpha
                    .ui()
                    .test_id(sl_viewer_notices::region_restart::COUNTDOWN_NAME);
                let _ticking = alpha
                    .expect(&countdown)
                    .timeout(WAIT)
                    .to_contain_text(": \u{2068}2")
                    .await?;
                let raised: Vec<(String, String)> = alpha
                    .notifications()
                    .await?
                    .into_iter()
                    .map(|readout| (readout.template, readout.text))
                    .collect();
                assert_eq!(
                    raised
                        .iter()
                        .filter(|(template, _text)| template == RESTART_CARD)
                        .count(),
                    1,
                    "one card: {raised:?}"
                );
                // The notice's own toast: a catalogue restart template, or
                // the spelled-out text as a system message.
                let is_the_alert = |template: &str, text: &str| {
                    let keyed = template.starts_with("RegionRestart");
                    let spelled = text.contains("will restart");
                    template != RESTART_CARD && (keyed || spelled)
                };
                assert!(
                    !raised
                        .iter()
                        .any(|(template, text)| is_the_alert(template, text)),
                    "the notice raised its alert as well: {raised:?}"
                );

                let now = agent.now();
                agent
                    .with_sim(|sim| {
                        sim.send_agent_alert_message(
                            agent_id,
                            false,
                            "/Region restart cancelled.",
                            now,
                        )
                    })
                    .await
                    .map_err(|error| format!("sending the cancellation: {error}"))?;
                let deadline = tokio::time::Instant::now()
                    .checked_add(WAIT)
                    .ok_or("the deadline overflows")?;
                loop {
                    let live = alpha
                        .notifications()
                        .await?
                        .into_iter()
                        .any(|readout| readout.template == RESTART_CARD && readout.live);
                    if !live {
                        break;
                    }
                    if tokio::time::Instant::now() >= deadline {
                        return Err("the cancellation left the countdown up".into());
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                Ok(())
            })?;
        Ok(())
    }

    // ---- About Region's covenant and region message ------------------------

    /// The covenant the home region's estate starts with in
    /// [`a_manager_sets_resets_the_covenant_and_messages_the_region`]; the grid
    /// serves its stock covenant body for it.
    const STAGE_COVENANT: u128 = 0x57A6_EC0F_0001;

    /// **An estate manager sets, resets and reads the covenant, and messages
    /// the region**: the covenant reads over the estate's own transfer, a
    /// notecard dropped on the Covenant tab is confirmed, read through its item
    /// and set, Reset clears it, and the Region tab's message prompt sends what
    /// was typed to everyone in the region.
    #[sl_e2e::stage_test]
    fn a_manager_sets_resets_the_covenant_and_messages_the_region() -> Result<(), TestError> {
        stage("estate_covenant_and_message")
            .region(home())
            .estate_manager("Alpha")
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                agent
                    .with_world(|world, _sim| {
                        world.estate.covenant = Some(Uuid::from_u128(STAGE_COVENANT));
                    })
                    .await;
                let mut heard = agent.events();

                // The covenant the estate has, read over the estate transfer.
                let _opened = alpha.menu_path(&REGION_ESTATE).await?;
                let window = about_region(alpha, HOME_ID);
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let _tab = window
                    .get(Locator::role(Role::Tab).name_key("about-region-tab-covenant"))
                    .click()
                    .await?;
                let panel = window.test_id("about-region-tabs:panel:4");
                let body = window.test_id("about-region-covenant-body");
                let _read = alpha
                    .expect(&body)
                    .timeout(WAIT)
                    .to_contain_text("Fake grid covenant: be excellent to each other.")
                    .await?;

                // A notecard dropped on the tab: asked, read, and set.
                let (_id, name) = NOTECARD;
                let inventory = inventory(alpha, name).await?;
                item_known(alpha, "Notecards", name).await?;
                let row = item_row(&inventory, name).timeout(WAIT);
                let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                let _dropped = row.drag_to(&panel).await?;
                acknowledge(alpha, "EstateChangeCovenant").await?;
                let set_to = estate_command(&mut heard, "estatechangecovenantid").await?;
                assert_eq!(
                    set_to,
                    vec![fixture_id(AssetType::Notecard).to_string()],
                    "the covenant is the dropped notecard's asset"
                );
                let _shown = alpha
                    .expect(&body)
                    .timeout(WAIT)
                    .to_contain_text("The fake grid's seeded notecard.")
                    .await?;

                // Reset: asked, and the covenant cleared. The inventory the
                // notecard came from is closed first; it stands over the tab.
                close_window(alpha, &inventory).await?;
                let _reset = window
                    .test_id("about-region-button:about-region-reset-covenant")
                    .click()
                    .await?;
                acknowledge(alpha, "EstateChangeCovenant").await?;
                let cleared = estate_command(&mut heard, "estatechangecovenantid").await?;
                assert_eq!(
                    cleared,
                    vec![Uuid::nil().to_string()],
                    "Reset sends the nil id"
                );
                let _none = alpha
                    .expect(&body)
                    .timeout(WAIT)
                    .to_contain_text("There is no Covenant provided for this Estate.")
                    .await?;

                // The region message: typed into the prompt, sent on OK.
                let _tab = window
                    .get(Locator::role(Role::Tab).name_key("about-region-tab-region"))
                    .click()
                    .await?;
                let _asked = window
                    .test_id("about-region-button:about-region-message-region")
                    .click()
                    .await?;
                let _prompt = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("MessageRegion")
                    .await?;
                let _typed = alpha
                    .ui()
                    .test_id("toast-input:field")
                    .fill("The region restarts at noon.")
                    .await?;
                let _ok = alpha.ui().test_id("toast-button:OK").click().await?;
                let message = estate_command(&mut heard, "simulatormessage").await?;
                assert_eq!(
                    message.last().map(String::as_str),
                    Some("The region restarts at noon."),
                    "the message is the method's last parameter: {message:?}"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// The parameters of the next estate command `method` the grid hears.
    async fn estate_command(
        heard: &mut broadcast::Receiver<ServerEvent>,
        method: &str,
    ) -> Result<Vec<String>, BodyError> {
        grid_hears(heard, method, |event| match event {
            ServerEvent::EstateOwnerRequest {
                method: heard,
                params,
                ..
            } if heard == method => Some(params.clone()),
            _ => None,
        })
        .await
    }

    // ---- About Region's access lists --------------------------------------

    /// A resident the home region's estate bans, who never logs in.
    const BANNED: u128 = 0x57A6_EBA0_0001;

    /// **A ban's details come over the capability**: About Region's banned
    /// list names who set a ban, which the `setaccess` reply does not carry,
    /// and reads "n/a" for the dates the fake grid does not keep.
    #[sl_e2e::stage_test]
    fn the_banned_list_names_who_set_each_ban() -> Result<(), TestError> {
        stage("estate_ban_details")
            .region(home())
            .estate_manager("Alpha")
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let alpha_id = stage.agent_id("Alpha")?;
                stage
                    .agent("Alpha")
                    .await?
                    .with_world(|world, _sim| {
                        world.estate.banned_agents.push(Uuid::from_u128(BANNED));
                        let _previous = world
                            .estate
                            .banned_by
                            .insert(Uuid::from_u128(BANNED), alpha_id.uuid());
                    })
                    .await;
                let _opened = alpha.menu_path(&REGION_ESTATE).await?;
                let window = about_region(alpha, HOME_ID);
                let _shown = alpha.expect(&window).timeout(WAIT).to_be_visible().await?;
                let _tab = window
                    .get(Locator::role(Role::Tab).name_key("about-region-tab-access"))
                    .click()
                    .await?;
                // The row reads its cells in order: the resident (whose name
                // never resolves), the two dates and the banner.
                let row = window
                    .test_id("about-region-banned:table")
                    .get(Locator::role(Role::ListItem).name_containing("n/a n/a Stage Alpha"));
                let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                // And each cell has the room to show its text, not an ellipsis.
                for column in 0..4 {
                    let shown = bounds_of(
                        alpha,
                        &row.test_id(&format!("about-region-banned:table-cell:{column}")),
                    )
                    .await?;
                    assert!(
                        shown.width >= 100.0,
                        "the banned list's column {column} has {shown:?} to show in"
                    );
                }
                Ok(())
            })?;
        Ok(())
    }

    // ---- Money -------------------------------------------------------------

    /// `text` without Fluent's isolation marks around each placeable.
    fn plain(text: &str) -> String {
        text.replace(['\u{2068}', '\u{2069}'], "")
    }

    /// **Money as each grid tells it** (`book/src/gridspec/economy.md`): the
    /// status bar shows the balance in `L$` on Second Life and in `OS$` on
    /// OpenSim; Second Life's balance reply for a gift the agent gave itself
    /// is a "You paid …" notice worded from its transaction block, and
    /// OpenSim's refusal of a paid purchase — a message box from nobody — the
    /// system tip.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn money_is_shown_and_told_as_each_grid_tells_it(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("money", flavour);
        let symbol = match flavour {
            ImitatedGrid::SecondLife => "L$",
            ImitatedGrid::OpenSim => "OS$",
        };
        stage(name)
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let balance = alpha.ui().test_id("status-readout:balance");
                let _shown = alpha
                    .expect(&balance)
                    .timeout(WAIT)
                    .to_contain_text(symbol)
                    .await?;
                let agent = stage.agent("Alpha").await?;
                let agent_id = stage.agent_id("Alpha")?;
                let now = agent.now();
                let (template, wanted) = match flavour {
                    ImitatedGrid::SecondLife => {
                        let reply = MoneyBalance {
                            agent_id,
                            transaction_id: Uuid::from_u128(0x5001),
                            success: true,
                            balance: LindenAmount(0),
                            square_meters_credit: LandArea(0),
                            square_meters_committed: LandArea(0),
                            description: "You paid yourself L$1.".to_owned(),
                            transaction: Some(MoneyTransaction {
                                transaction_type: 5001,
                                source: OwnerKey::Agent(agent_id),
                                dest: OwnerKey::Agent(agent_id),
                                amount: LindenAmount(1),
                                item_description: "Payment".to_owned(),
                            }),
                        };
                        agent
                            .with_sim(|sim| sim.send_money_balance_reply(&reply, now))
                            .await
                            .map_err(|error| format!("sending the balance: {error}"))?;
                        ("PaymentSent", "L$1.")
                    }
                    _ => {
                        let refusal = InstantMessage {
                            from_agent_id: AgentKey::from(Uuid::nil()),
                            from_agent_name: String::new(),
                            to_agent_id: agent_id,
                            dialog: ImDialog::MessageBox,
                            from_group: false,
                            region_id: None,
                            position: RegionCoordinates::new(0.0, 0.0, 0.0),
                            offline: false,
                            timestamp: None,
                            id: Uuid::nil(),
                            parent_estate_id: 0,
                            message: "Buying anything for a price other than zero is not \
                                          implemented"
                                .to_owned(),
                            binary_bucket: Vec::new(),
                        };
                        agent
                            .with_sim(|sim| sim.send_instant_message(&refusal, now))
                            .await
                            .map_err(|error| format!("sending the refusal: {error}"))?;
                        ("SystemMessageTip", "other than zero is not implemented")
                    }
                };
                let _told = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show(template)
                    .await?;
                let told: Vec<String> = alpha
                    .notifications()
                    .await?
                    .into_iter()
                    .filter(|readout| readout.template == template)
                    .map(|readout| plain(&readout.text))
                    .collect();
                assert!(
                    told.iter().any(|text| text.contains(wanted)),
                    "{flavour:?}: {template} reads {told:?}"
                );
                if flavour == ImitatedGrid::SecondLife {
                    assert!(
                        told.iter().any(|text| text.starts_with("You paid ")),
                        "the notice names the payee: {told:?}"
                    );
                }
                Ok(())
            })?;
        Ok(())
    }
}
