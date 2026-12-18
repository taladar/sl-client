//! End-to-end tests of buying an object on the fake grid, through the
//! automation driver alone, on both backends
//! ([[viewer-object-pie-buy-take-chain]]):
//!
//! - the object pie's west slot turns from `Take >` to `Buy` once the grid
//!   says the object is for sale, and Buy opens the Buy window listing the
//!   object's contents; its Buy button takes the price and files the copy in
//!   the Objects folder;
//! - an object whose contents are for sale opens Buy Contents instead, which
//!   lists what the purchase hands over; Buy takes the price and the items
//!   arrive in a folder named after the object.
//!
//! The same two purchases run live ([[test-e2e-live-object-buy]]), one viewer
//! selling a prim it rezzed from the Build window and another buying it from
//! the pie: free on OpenSim, whose stock money module sells nothing for a
//! price, and for L$1 on aditi.

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{InventoryRoot, Locator, Probe, Role, WorldLocator};
    use sl_e2e::{BodyError, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_proto::{
        AgentKey, AssetKey, AssetType, InventoryKey, InventoryType, LindenAmount, ObjectKey,
        RegionLocalObjectId, SaleType, Uuid,
    };
    use sl_test_assets::inventory::fixture_id;
    use sl_viewer_driver::{UiLocator, Viewer, WorldHandle};

    use crate::objects::test as objects;
    use crate::sit::test as sit;
    use crate::two_avatars::test as two_avatars;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// The resident selling both boxes: nobody logged in.
    const SELLER: u128 = 0xB0B5_0000_0000_0000_0000_0000_0000_5E11;

    /// A box on sale: its local id, its key, its name, where it stands, how
    /// it is sold and at what price, and the notecard it holds (item id,
    /// name).
    type Offer = (
        u32,
        u128,
        &'static str,
        f32,
        SaleType,
        u64,
        (u128, &'static str),
    );

    /// The box sold as a copy.
    const COPY_BOX: Offer = (
        0xB0B1,
        0xB0B5_0C01,
        "Copy Box",
        126.0,
        SaleType::Copy,
        10,
        (0xB0B5_1C01, "Note In Copy Box"),
    );

    /// The box whose contents are sold.
    const CONTENTS_BOX: Offer = (
        0xB0B2,
        0xB0B5_0C02,
        "Contents Box",
        130.0,
        SaleType::Contents,
        5,
        (0xB0B5_1C02, "Note In Contents Box"),
    );

    /// A stage on the fake grid's Second Life flavour, which charges for a
    /// purchase.
    fn stage(name: &str) -> StageBuilder {
        StageBuilder::new(name)
            .viewer_binary(VIEWER)
            .viewer("Alpha")
    }

    /// Put both boxes in the region, each for sale and holding its notecard,
    /// and show them.
    async fn offer_boxes(stage: &Stage, label: &str) -> Result<(), BodyError> {
        let agent = stage.agent(label).await?;
        let now = agent.now();
        let mut prims = Vec::new();
        let mut contents = Vec::new();
        for (local_id, key, name, x, sale, price, (item, item_name)) in [COPY_BOX, CONTENTS_BOX] {
            let object = ObjectKey::from(Uuid::from_u128(key));
            let mut prim = sl_fake_grid::world::box_prim(
                RegionLocalObjectId(local_id),
                object,
                AgentKey::from(Uuid::from_u128(SELLER)),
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
            properties.sale_type = sale.to_code();
            properties.sale_price = Some(LindenAmount(price));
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
            .map_err(|error| format!("showing the boxes: {error}"))?;
        Ok(())
    }

    /// The balance once the grid has stated it.
    async fn balance(alpha: &Viewer) -> Result<i64, BodyError> {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Some(balance) = alpha.status().await?.balance {
                    return Ok(balance);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .map_err(|_elapsed| "the grid never stated a balance".to_owned())?
    }

    /// Wait until the balance reads `expected`.
    async fn expect_balance(alpha: &Viewer, expected: i64) -> Result<(), BodyError> {
        tokio::time::timeout(WAIT, async {
            loop {
                if alpha.status().await?.balance == Some(expected) {
                    return Ok::<(), BodyError>(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .map_err(|_elapsed| format!("the balance never came to L${expected}"))?
    }

    /// Wait until the top-level folder `folder` lists an item named `item`.
    async fn expect_in_folder(alpha: &Viewer, folder: &str, item: &str) -> Result<(), BodyError> {
        let _listed = alpha
            .expect_state(Probe::Inventory {
                root: InventoryRoot::Agent,
                path: vec![folder.to_owned()],
            })
            .at("/items")
            .timeout(WAIT)
            .to_include(json!([{ "name": item }]))
            .await?;
        Ok(())
    }

    /// Open the inventory window from the toolbar and search it for `term`,
    /// which fetches the folders nobody has opened — the one a contents
    /// purchase made among them.
    async fn search_inventory(alpha: &Viewer, term: &str) -> Result<UiLocator, BodyError> {
        let inventory = alpha.ui().window("inventory");
        let _clicked = alpha
            .ui()
            .test_id("bottom-toolbar-button:toggle-inventory")
            .click()
            .await?;
        let _shown = alpha.expect(&inventory).to_be_visible().await?;
        let _searched = inventory
            .test_id("inventory:search")
            .role(Role::Textbox)
            .fill(term)
            .await?;
        // A purchase can make both an item and a folder of one name.
        let _row = alpha
            .expect(
                &inventory
                    .get(Locator::role(Role::TreeItem).named(term))
                    .nth(0),
            )
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(inventory)
    }

    /// Pick Buy on `object`'s pie — the west slot, once the grid said the
    /// object is for sale — and return the window it opens, `window`, once it
    /// lists the object's item `note`.
    async fn buy_from_pie(
        alpha: &Viewer,
        object: &WorldHandle,
        window: &str,
        note: &str,
    ) -> Result<UiLocator, BodyError> {
        let _pie = object.open_pie().await?;
        let _buy = alpha
            .pie_slice(Locator::role(Role::MenuItem).name_key("pie-object-buy"))
            .await?;
        let window = alpha.ui().window(window);
        let _listed = alpha
            .expect(&window.get(Locator::role(Role::ListItem).name_containing(note)))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(window)
    }

    /// **Buying from the pie** (`viewer-object-pie-buy-take-chain`): a copy
    /// bought through the Buy window lands in the Objects folder, and contents
    /// bought through Buy Contents in a folder named after the box, each at
    /// the box's price.
    #[sl_e2e::stage_test]
    fn an_object_and_its_contents_are_bought_from_the_pie() -> Result<(), TestError> {
        stage("buy_from_pie")
            .region(RegionConfig::default())
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                offer_boxes(stage, "Alpha").await?;
                let opening = balance(alpha).await?;

                let (_, _, copy_name, _, _, copy_price, (_, copy_note)) = COPY_BOX;
                let copy_box = alpha.world().object_named(copy_name).timeout(WAIT);
                let window = buy_from_pie(alpha, &copy_box, "buy-object", copy_note).await?;
                let _bought = window.test_id("buy-button:buy-button-buy").click().await?;
                let _closed = alpha.expect(&window).to_be_hidden().await?;
                let after_copy = opening.saturating_sub(i64::try_from(copy_price)?);
                expect_balance(alpha, after_copy).await?;
                expect_in_folder(alpha, "Objects", copy_name).await?;

                let (_, _, contents_name, _, _, contents_price, (_, contents_note)) = CONTENTS_BOX;
                let contents_box = alpha.world().object_named(contents_name).timeout(WAIT);
                let window =
                    buy_from_pie(alpha, &contents_box, "buy-contents", contents_note).await?;
                let _bought = window.test_id("buy-button:buy-button-buy").click().await?;
                let _closed = alpha.expect(&window).to_be_hidden().await?;
                expect_balance(
                    alpha,
                    after_copy.saturating_sub(i64::try_from(contents_price)?),
                )
                .await?;
                let _inventory = search_inventory(alpha, contents_note).await?;
                expect_in_folder(alpha, contents_name, contents_note).await?;
                Ok(())
            })?;
        Ok(())
    }

    /// What the live stage names its prim, before the run's stamp.
    const SOLD: &str = "Sold From The Pie";

    /// The price the live stage sells at on aditi. OpenSim's stock money
    /// module refuses every sale but a free one ("Buying anything for a price
    /// other than zero is not implemented"), so there it sells for nothing.
    const ADITI_PRICE: u64 = 1;

    /// How long a live grid may take to tell one viewer what another did.
    const LIVE_WAIT: Duration = Duration::from_secs(120);

    /// The most rows [`discard_purchases`] deletes or purges.
    const DISCARDS: usize = 6;

    /// Put the prim selected in the Build window `build` on sale as a copy at
    /// `price`: For Sale ticked, Copy picked, and the price committed, which
    /// applies the sale while the box is ticked.
    async fn sell_a_copy(alpha: &Viewer, build: &UiLocator, price: u64) -> Result<(), BodyError> {
        let _general = build
            .get(Locator::role(Role::Tab).name_key("build-tab-general"))
            .click()
            .await?;
        let for_sale = build.test_id("build-for-sale:checkbox");
        let apply = build.test_id("build-sale-apply");
        let _owned = alpha
            .expect(&for_sale)
            .timeout(WAIT)
            .to_be_enabled()
            .await?;
        for_sale.check().await?;
        let _copy = build
            .test_id("build-sale-type:combo")
            .select_option(Locator::role(Role::ListItem).name_key("build-sale-copy"))
            .await?;
        let field = build.test_id("build-sale-price:field");
        let _typed = field.fill(&price.to_string()).await?;
        field.press("Enter").await?;
        let _applied = alpha.expect(&apply).timeout(WAIT).to_be_disabled().await?;
        let _on_sale = alpha.expect(&for_sale).to_be_checked().await?;
        Ok(())
    }

    /// Sell the prim selected in the Build window `build` by its contents
    /// instead: Contents picked, then Apply.
    async fn sell_its_contents(alpha: &Viewer, build: &UiLocator) -> Result<(), BodyError> {
        let _contents = build
            .test_id("build-sale-type:combo")
            .select_option(Locator::role(Role::ListItem).name_key("build-sale-contents"))
            .await?;
        let apply = build.test_id("build-sale-apply");
        let _lit = alpha.expect(&apply).timeout(WAIT).to_be_enabled().await?;
        let _applied = apply.click().await?;
        let _out = alpha.expect(&apply).timeout(WAIT).to_be_disabled().await?;
        Ok(())
    }

    /// How many entries named `name` the viewer knows of in the Objects
    /// folder, at the top of the inventory and in the Trash: what a purchase
    /// of the stage's prim left.
    async fn purchases(viewer: &Viewer, name: &str) -> Result<Vec<String>, BodyError> {
        let paths: [(&[&str], &str); 3] = [
            (&["Objects"], "Objects"),
            (&[], "the top"),
            (&["Trash"], "the Trash"),
        ];
        let mut found = Vec::new();
        for (path, place) in paths {
            if let Some(folder) = viewer.inventory(InventoryRoot::Agent, path).await? {
                for (entries, kind) in [(&folder.items, "an item"), (&folder.folders, "a folder")] {
                    for entry in entries.iter().filter(|entry| entry.name == name) {
                        found.push(format!("{kind} in {place} ({})", entry.id));
                    }
                }
            }
        }
        Ok(found)
    }

    /// Take what the purchases of the prim `name` left away for good —
    /// deleted to the Trash, then purged from it — through the inventory
    /// window `inventory`, already narrowed to `name`.
    async fn discard_purchases(
        viewer: &Viewer,
        inventory: &UiLocator,
        name: &str,
    ) -> Result<(), BodyError> {
        for _step in 0..DISCARDS {
            let was = purchases(viewer, name).await?;
            if was.is_empty() {
                return Ok(());
            }
            let row = inventory.get(Locator::role(Role::TreeItem).named(name));
            let _menu = row.nth(0).timeout(WAIT).right_click().await?;
            // A row in the Trash offers Purge, any other Delete; the menu
            // holds only the entry it offers.
            let purge = viewer
                .ui()
                .locator(Locator::role(Role::MenuItem).name_key("menu-inv-purge-item"));
            let delete = viewer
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
            let picked = entry.node().await?.name;
            let _picked = entry.click().await?;
            tracing::info!(?was, ?picked, "discarding a purchase");
            let moved = tokio::time::timeout(WAIT, async {
                while purchases(viewer, name).await.is_ok_and(|now| now == was) {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            if moved.is_err() {
                return Err(format!("{picked:?} left {was:?} as it was").into());
            }
        }
        let left = purchases(viewer, name).await?;
        if left.is_empty() {
            Ok(())
        } else {
            Err(format!("{left:?} were still there").into())
        }
    }

    /// Alpha sells the prim `prim` (named `name`) as a copy at `price`, and
    /// Beta buys one from the pie, which lands in its Objects folder; then
    /// Alpha sells its contents, and Beta buys those, which land in a folder
    /// named after the prim. Beta's balance falls by the price each time. What
    /// Beta bought is thrown away again.
    async fn sell_and_buy(
        alpha: &Viewer,
        beta: &Viewer,
        build: &UiLocator,
        (prim, name): (sl_proto::Uuid, &str),
        price: u64,
    ) -> Result<(), BodyError> {
        let _script = objects::add_a_new_script(alpha, build).await?;
        sell_a_copy(alpha, build, price).await?;
        let price = i64::try_from(price)?;
        let object = beta
            .world()
            .locator(WorldLocator::full_id(prim))
            .timeout(LIVE_WAIT);

        let opening = balance(beta).await?;
        let window = buy_from_pie(beta, &object, "buy-object", objects::NEW_SCRIPT).await?;
        let _bought = window.test_id("buy-button:buy-button-buy").click().await?;
        let _closed = beta.expect(&window).to_be_hidden().await?;
        let after_copy = opening.saturating_sub(price);
        expect_balance(beta, after_copy).await?;
        expect_in_folder(beta, "Objects", name).await?;

        sell_its_contents(alpha, build).await?;
        let window = buy_from_pie(beta, &object, "buy-contents", objects::NEW_SCRIPT).await?;
        let _bought = window.test_id("buy-button:buy-button-buy").click().await?;
        let _closed = beta.expect(&window).to_be_hidden().await?;
        expect_balance(beta, after_copy.saturating_sub(price)).await?;
        let inventory = search_inventory(beta, name).await?;
        expect_in_folder(beta, name, objects::NEW_SCRIPT).await?;

        discard_purchases(beta, &inventory, name).await
    }

    /// **Buying from the pie, live** (`SL_E2E_GRID=opensim|aditi`): Alpha
    /// rezzes a prim holding a new script, names it and puts it on sale as a
    /// copy from the Build window's General tab; Beta, brought beside it,
    /// buys a copy from the pie's Buy, then, once Alpha sells the contents
    /// instead, the script. The prim is deleted however the checks went.
    ///
    /// On aditi Alpha first teleports to the Morris sandbox, as the
    /// friendship stage does, since a login lands wherever the last stage
    /// left the avatar.
    #[sl_e2e::stage_test]
    fn a_live_object_and_its_contents_are_bought_from_the_pie() -> Result<(), TestError> {
        StageBuilder::new("buy_from_pie_live")
            .viewer_binary(VIEWER)
            .viewer("Alpha")
            .viewer("Beta")
            .needs(Need::LiveGrid(
                "a grid's own answer to a purchase of a copy and of an object's contents",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                objects::arrived(alpha).await?;
                objects::arrived(beta).await?;
                if stage.on_grid() == Grid::Aditi {
                    sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                }
                two_avatars::gather(stage, alpha, beta).await?;
                let (build, _spot) = objects::rez_a_prim(stage, alpha).await?;
                let prim = objects::the_selected_prim(alpha).await?;
                let price = if stage.on_grid() == Grid::Aditi {
                    ADITI_PRICE
                } else {
                    0
                };
                let outcome: Result<(), BodyError> = async {
                    let name = objects::name_it(stage, alpha, &build, SOLD).await?;
                    sell_and_buy(alpha, beta, &build, (prim, &name), price).await
                }
                .await;
                let this_prim = alpha.world().locator(WorldLocator::full_id(prim));
                let deleted: Result<(), BodyError> = async {
                    objects::pie(alpha, &this_prim, &objects::DELETE).await?;
                    let _gone = alpha
                        .expect_world(&this_prim)
                        .timeout(LIVE_WAIT)
                        .to_be_detached()
                        .await?;
                    Ok(())
                }
                .await;
                match (outcome, deleted) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(failure), Ok(())) => Err(failure),
                    (Ok(()), Err(undo)) => Err(format!("deleting the prim: {undo}").into()),
                    (Err(failure), Err(undo)) => {
                        Err(format!("{failure} (and deleting the prim failed: {undo})").into())
                    }
                }
            })?;
        Ok(())
    }
}
