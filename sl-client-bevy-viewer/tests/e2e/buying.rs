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

#[cfg(test)]
mod test {
    use core::time::Duration;

    use serde_json::json;
    use sl_automation_proto::{InventoryRoot, Locator, Probe, Role};
    use sl_e2e::{BodyError, Need, Stage, StageBuilder};
    use sl_fake_grid::RegionConfig;
    use sl_proto::{
        AgentKey, AssetKey, AssetType, InventoryKey, InventoryType, LindenAmount, ObjectKey,
        RegionLocalObjectId, SaleType, Uuid,
    };
    use sl_test_assets::inventory::fixture_id;
    use sl_viewer_driver::{UiLocator, Viewer};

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
    async fn search_inventory(alpha: &Viewer, term: &str) -> Result<(), BodyError> {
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
        let _row = alpha
            .expect(&inventory.get(Locator::role(Role::TreeItem).named(term)))
            .timeout(WAIT)
            .to_be_visible()
            .await?;
        Ok(())
    }

    /// Pick Buy on the box `name`'s pie — the west slot, once the grid said
    /// the box is for sale — and return the window it opens, `window`, once it
    /// lists the box's notecard `note`.
    async fn buy_from_pie(
        alpha: &Viewer,
        name: &str,
        window: &str,
        note: &str,
    ) -> Result<UiLocator, BodyError> {
        let object = alpha.world().object_named(name).timeout(WAIT);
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
                let window = buy_from_pie(alpha, copy_name, "buy-object", copy_note).await?;
                let _bought = window.test_id("buy-button:buy-button-buy").click().await?;
                let _closed = alpha.expect(&window).to_be_hidden().await?;
                let after_copy = opening.saturating_sub(i64::try_from(copy_price)?);
                expect_balance(alpha, after_copy).await?;
                expect_in_folder(alpha, "Objects", copy_name).await?;

                let (_, _, contents_name, _, _, contents_price, (_, contents_note)) = CONTENTS_BOX;
                let window =
                    buy_from_pie(alpha, contents_name, "buy-contents", contents_note).await?;
                let _bought = window.test_id("buy-button:buy-button-buy").click().await?;
                let _closed = alpha.expect(&window).to_be_hidden().await?;
                expect_balance(
                    alpha,
                    after_copy.saturating_sub(i64::try_from(contents_price)?),
                )
                .await?;
                search_inventory(alpha, contents_note).await?;
                expect_in_folder(alpha, contents_name, contents_note).await?;
                Ok(())
            })?;
        Ok(())
    }
}
