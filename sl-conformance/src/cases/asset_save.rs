//! A census of what a grid keeps of a save: whether re-fetching the asset a
//! save named returns the bytes that were saved, and — where it does not —
//! what the grid changed; and what happens when two avatars save into the same
//! prim's notecard and script.
//!
//! Two avatars, `A` and `B`. Every body comes from `sl-test-assets`' fixture
//! table (`sl_test_assets::inventory::seeded_assets`), so what is written is
//! a valid body of its class, and every read-back is described against the
//! bytes written: `the bytes written`, or the *shape* of the difference — the
//! same LLSD or JSON written out again, the text lines that changed, or a
//! binary body of another length.
//!
//! **A's own saves**, in a run folder `F`:
//!
//! 1. **Uploads** of a texture, a sound and an animation over
//!    `NewFileAgentInventory` (`Command::UploadAsset`, at the price the login's
//!    benefits state): the classes no viewer saves in place.
//! 2. **Capability saves** of a notecard, a gesture, a settings asset and a
//!    material over `Update*AgentInventory` onto an item made with
//!    `CreateInventoryItem`, and of a script over `UpdateScriptAgent`.
//! 3. **Wearables** — a shirt and a shape — made with an asset
//!    (`CreateInventoryItemWithAsset`), then saved over twice, once by each road
//!    the reference has for the item update that binds a transaction upload to
//!    the item: the UDP `UpdateInventoryItem` (sent raw here, after a raw
//!    `AssetUploadRequest`), and AIS3's `PATCH /item/<id>` with the
//!    transaction as `hash_id`, which is what `update_inventory_item` sends
//!    wherever AIS3 is granted. Then once more by the client's own
//!    `Command::SaveInventoryAsset`.
//!
//! Every save records the answer, the asset the item names afterwards, and
//! both roads a viewer has to the body: `ViewerAsset` and the UDP
//! `TransferRequest` of an inventory item.
//!
//! **Two avatars, one prim.** A befriends B and grants it the right to modify
//! its objects, rezzes a cube, drops a notecard and makes a script in it; both
//! hold the cube selected. Then A saves the notecard, B saves it, both save it
//! at once, A saves the script and B saves it. After each: the answer, how far
//! the contents serial moved and whether the item kept its id, what each
//! avatar was sent (the prim's record, an unasked listing, the prim again, a
//! `ScriptRunning`, the script's line of chat) and the body A reads back.
//!
//! What each live grid answered is written up in
//! `book/src/gridspec/assets.md` § Saving, and every run is held to it.
//!
//! `2av`, live grids only: what the fake grid should do is this census's
//! output, not something it can answer.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::{Duration, Instant};

use reqwest::header::ACCEPT;
use sl_client_tokio::{
    AnyMessage, AssetKey, AssetType, AssetUpdateLocation, CircuitProbe, Command, Event, FolderType,
    FriendRights, ImDialog, InventoryFolderKey, InventoryItem, InventoryKey, InventoryType,
    NewInventoryItem, Object, ObjectKey, ObjectUpdateForm, Permissions, RestoreItem,
    RezScriptParams, ScriptTarget, ScriptUploadLocation, TaskInventoryKey, TransactionId,
    UpdatableAssetType, UploadClass, Uuid, WearableType, ais_item_update_body,
    expected_upload_cost, update_inventory_item_message,
};
use sl_test_assets::inventory::{SeededAsset, seeded_assets};
use sl_wire::Llsd;
use sl_wire::messages::{AssetUploadRequest, AssetUploadRequestAssetBlockBlock};

use crate::cases::asset_http::without_ids;
use crate::cases::inventory_fetch::{
    AIS, CAP_WAIT, Census, FI2, FID2, HTTP_TIMEOUT, Made, View, clean_up as clean_up_folders,
    uuid_of,
};
use crate::cases::inventory_mutations::{ItemState, item_state};
use crate::cases::object_rez_derez::{
    Answer, Folders, Pace, REZ_LIFT_M, Residue, Run, SETTLE_WINDOW, STEP_TIMEOUT,
    clean_up as clean_up_objects, rez_cube,
};
use crate::cases::task_inventory::{
    OPENSIM_START, create_item, drop_item, find_object, hold_to_measured, listing, login_folders,
    notecard_bytes,
};
use crate::context::{Session, TestContext, TestFailure};
use crate::grid::Grid;
use crate::measured::Measured;
use crate::metrics::Metrics;
use crate::registry::{GridTest, TestFuture};
use crate::support::{REGION_TIMEOUT, REPLY_TIMEOUT, end_any_friendship, is_opensim, settle_scene};

/// Where the measurements below are written down.
const SOURCE: &str = "book/src/gridspec/assets.md § Saving (asset-save, 2026-12-13)";

/// How long a save may take to be answered.
const SAVE_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a UDP asset transfer may take.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(20);

/// How long what a grid sends after a write into the prim is listened for.
const WINDOW: Duration = Duration::from_secs(6);

/// How long what an earlier step caused is let arrive before the next one.
const DRAIN: Duration = Duration::from_secs(2);

/// How long each grant of the friend's rights waits for the grantor's echo
/// before it is sent again (see `grant-user-rights`).
const GRANT_ATTEMPT_WINDOW: Duration = Duration::from_secs(2);

/// The capability a viewer reads an asset through.
const VIEWER_ASSET: &str = "ViewerAsset";

/// The notecard dropped into the prim.
const PRIM_NOTE: &str = "SLClientAssetSaveNote";

/// The script made in the prim.
const PRIM_SCRIPT: &str = "SLClientAssetSaveScript";

/// The line a script saved into the prim says when it starts, followed by
/// who saved it.
const STARTED: &str = "asset-save started by";

/// An answer both grids give.
const fn both(answer: Answer) -> Measured<Answer> {
    Measured {
        second_life: answer,
        opensim: answer,
        source: SOURCE,
    }
}

/// An answer the grids differ in.
const fn each(second_life: Answer, opensim: Answer) -> Measured<Answer> {
    Measured {
        second_life,
        opensim,
        source: SOURCE,
    }
}

/// What each grid was measured to answer, by the metric the census records it
/// under. Which of two notecard saves sent at once wins on Second Life turns on
/// which lands last, so it is recorded but not held.
const MEASURED: &[(&str, Measured<Answer>)] = &[
    (
        "animation_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "animation_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    ("animation_upload", both(Answer::Text("uploaded"))),
    (
        "animation_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    (
        "friend_rights",
        both(Answer::Text("echoed, the friend told")),
    ),
    ("gesture_item_asset", both(Answer::Text("the saved asset"))),
    ("gesture_save", both(Answer::Text("saved"))),
    (
        "gesture_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "gesture_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    (
        "material_item_asset",
        each(
            Answer::Text("the saved asset"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "material_save",
        each(Answer::Text("saved"), Answer::Text("no capability")),
    ),
    (
        "material_transfer",
        each(
            Answer::Text("received: the bytes written"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "material_viewer_asset",
        each(
            Answer::Text("200: the bytes written"),
            Answer::Text("no capability"),
        ),
    ),
    ("note_by_a_a_save", both(Answer::Text("saved"))),
    (
        "note_by_a_alert_a",
        each(Answer::Text("none"), Answer::Text("Notecard updated")),
    ),
    ("note_by_a_alert_b", both(Answer::Text("none"))),
    ("note_by_a_item", both(Answer::Text("the same item"))),
    ("note_by_a_read", both(Answer::Text("A's, whole"))),
    ("note_by_a_serial_step", both(Answer::Count(1))),
    (
        "note_by_a_told_a",
        each(
            Answer::Text("properties+full update"),
            Answer::Text("nothing"),
        ),
    ),
    (
        "note_by_a_told_b",
        each(
            Answer::Text("properties+full update"),
            Answer::Text("nothing"),
        ),
    ),
    ("note_by_b_alert_a", both(Answer::Text("none"))),
    ("note_by_b_alert_b", both(Answer::Text("none"))),
    (
        "note_by_b_b_save",
        each(
            Answer::Text("saved"),
            Answer::Text("failed: Failed to update inventory item asset"),
        ),
    ),
    ("note_by_b_item", both(Answer::Text("the same item"))),
    (
        "note_by_b_read",
        each(Answer::Text("B's, whole"), Answer::Text("A's, whole")),
    ),
    (
        "note_by_b_serial_step",
        each(Answer::Count(1), Answer::Count(0)),
    ),
    (
        "note_by_b_told_a",
        each(
            Answer::Text("properties+full update"),
            Answer::Text("nothing"),
        ),
    ),
    (
        "note_by_b_told_b",
        each(
            Answer::Text("properties+full update"),
            Answer::Text("nothing"),
        ),
    ),
    ("note_race_a_save", both(Answer::Text("saved"))),
    (
        "note_race_alert_a",
        each(Answer::Text("none"), Answer::Text("Notecard updated")),
    ),
    ("note_race_alert_b", both(Answer::Text("none"))),
    (
        "note_race_b_save",
        each(
            Answer::Text("saved"),
            Answer::Text("failed: Failed to update inventory item asset"),
        ),
    ),
    ("note_race_item", both(Answer::Text("the same item"))),
    ("note_race_read", both(Answer::Any)),
    (
        "note_race_serial_step",
        each(Answer::Count(2), Answer::Count(1)),
    ),
    (
        "note_race_told_a",
        each(
            Answer::Text("properties+full update"),
            Answer::Text("nothing"),
        ),
    ),
    (
        "note_race_told_b",
        each(
            Answer::Text("properties+full update"),
            Answer::Text("nothing"),
        ),
    ),
    ("notecard_item_asset", both(Answer::Text("the saved asset"))),
    ("notecard_save", both(Answer::Text("saved"))),
    (
        "notecard_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "notecard_viewer_asset",
        each(Answer::Text("503"), Answer::Text("200: the bytes written")),
    ),
    ("script_by_a_a_heard_start", both(Answer::Text("A"))),
    ("script_by_a_a_save", both(Answer::Text("saved"))),
    ("script_by_a_alert_a", both(Answer::Text("none"))),
    ("script_by_a_alert_b", both(Answer::Text("none"))),
    ("script_by_a_b_heard_start", both(Answer::Text("A"))),
    ("script_by_a_item", both(Answer::Text("the same item"))),
    ("script_by_a_read", both(Answer::Text("A's, whole"))),
    ("script_by_a_running", both(Answer::Text("running"))),
    (
        "script_by_a_serial_step",
        each(Answer::Count(3), Answer::Count(1)),
    ),
    (
        "script_by_a_told_a",
        each(
            Answer::Text("properties+listing+full update"),
            Answer::Text("properties+full update"),
        ),
    ),
    (
        "script_by_a_told_b",
        each(
            Answer::Text("properties+listing+full update"),
            Answer::Text("full update"),
        ),
    ),
    ("script_by_b_a_heard_start", both(Answer::Text("B"))),
    ("script_by_b_alert_a", both(Answer::Text("none"))),
    ("script_by_b_alert_b", both(Answer::Text("none"))),
    ("script_by_b_b_heard_start", both(Answer::Text("B"))),
    ("script_by_b_b_save", both(Answer::Text("saved"))),
    ("script_by_b_item", both(Answer::Text("the same item"))),
    ("script_by_b_read", both(Answer::Text("B's, whole"))),
    ("script_by_b_running", both(Answer::Text("running"))),
    (
        "script_by_b_serial_step",
        each(Answer::Count(3), Answer::Count(1)),
    ),
    (
        "script_by_b_told_a",
        each(
            Answer::Text("properties+listing+full update"),
            Answer::Text("full update"),
        ),
    ),
    (
        "script_by_b_told_b",
        each(
            Answer::Text("properties+listing+full update"),
            Answer::Text("properties+full update"),
        ),
    ),
    (
        "script_item_asset",
        each(Answer::Text("nil"), Answer::Text("the saved asset")),
    ),
    ("script_save", both(Answer::Text("saved, compiled"))),
    (
        "script_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "script_viewer_asset",
        each(
            Answer::Text("no asset"),
            Answer::Text("200: the bytes written"),
        ),
    ),
    ("settings_item_asset", both(Answer::Text("the saved asset"))),
    ("settings_save", both(Answer::Text("saved"))),
    (
        "settings_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "settings_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    (
        "shape_ais_answer",
        each(
            Answer::Text(
                "200: _base_uri,_links,_updated_category_versions,_updated_items,agent_id,asset_id,created_at,desc,flags,inv_type,item_id,name,parent_id,permissions,sale_info,type; names the item updated",
            ),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shape_ais_item_asset",
        each(
            Answer::Text("the saved asset"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shape_ais_save",
        each(
            Answer::Text("stored, the item not updated"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shape_ais_transfer",
        each(
            Answer::Text("received: the bytes written"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shape_ais_viewer_asset",
        each(
            Answer::Text("200: the bytes written"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shape_client_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "shape_client_save",
        both(Answer::Text("stored, the item updated to it")),
    ),
    (
        "shape_client_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "shape_client_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    ("shape_made", both(Answer::Text("announced"))),
    (
        "shape_made_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "shape_made_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "shape_made_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    (
        "shape_udp_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "shape_udp_save",
        each(
            Answer::Text("stored, the item not updated"),
            Answer::Text("stored, the item updated to it"),
        ),
    ),
    (
        "shape_udp_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "shape_udp_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    (
        "shirt_ais_answer",
        each(
            Answer::Text(
                "200: _base_uri,_links,_updated_category_versions,_updated_items,agent_id,asset_id,created_at,desc,flags,inv_type,item_id,name,parent_id,permissions,sale_info,type; names the item updated",
            ),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shirt_ais_item_asset",
        each(
            Answer::Text("the saved asset"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shirt_ais_save",
        each(
            Answer::Text("stored, the item not updated"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shirt_ais_transfer",
        each(
            Answer::Text("received: the bytes written"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shirt_ais_viewer_asset",
        each(
            Answer::Text("200: the bytes written"),
            Answer::Text("no capability"),
        ),
    ),
    (
        "shirt_client_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "shirt_client_save",
        both(Answer::Text("stored, the item updated to it")),
    ),
    (
        "shirt_client_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "shirt_client_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    ("shirt_made", both(Answer::Text("announced"))),
    (
        "shirt_made_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "shirt_made_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "shirt_made_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    (
        "shirt_udp_item_asset",
        both(Answer::Text("the saved asset")),
    ),
    (
        "shirt_udp_save",
        each(
            Answer::Text("stored, the item not updated"),
            Answer::Text("stored, the item updated to it"),
        ),
    ),
    (
        "shirt_udp_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    (
        "shirt_udp_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    ("sound_item_asset", both(Answer::Text("the saved asset"))),
    (
        "sound_transfer",
        both(Answer::Text("received: the bytes written")),
    ),
    ("sound_upload", both(Answer::Text("uploaded"))),
    (
        "sound_viewer_asset",
        both(Answer::Text("200: the bytes written")),
    ),
    ("texture_item_asset", both(Answer::Text("the saved asset"))),
    (
        "texture_transfer",
        each(
            Answer::Text("received: 417 bytes for 385"),
            Answer::Text("received: the bytes written"),
        ),
    ),
    ("texture_upload", both(Answer::Text("uploaded"))),
    (
        "texture_viewer_asset",
        each(
            Answer::Text("200: 417 bytes for 385"),
            Answer::Text("200: the bytes written"),
        ),
    ),
];

/// The census of what a grid keeps of a save.
#[derive(Debug)]
pub struct AssetSave;

impl GridTest for AssetSave {
    fn name(&self) -> &'static str {
        "asset-save"
    }

    fn description(&self) -> &'static str {
        "Whether a re-fetch returns the bytes a save wrote, class by class and road by road, and \
         what two avatars saving into one prim leave behind"
    }

    fn grids(&self) -> &'static [Grid] {
        &[Grid::Opensim, Grid::Aditi]
    }

    fn accounts(&self) -> u8 {
        2
    }

    fn rezzes_objects(&self) -> bool {
        true
    }

    fn start_location(&self, grid: Grid) -> &'static str {
        if is_opensim(grid) {
            OPENSIM_START
        } else {
            "last"
        }
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(25 * 60)
    }

    fn run<'a>(&'a self, ctx: &'a mut TestContext) -> TestFuture<'a> {
        Box::pin(async move {
            let grid = ctx.grid();
            let folders = login_folders(ctx.primary()).await?;
            // The arrival burst is only there to be read right after login.
            let scene = settle_both(ctx).await?;
            let mut metrics = Metrics::new();
            let own = own_saves(ctx.primary(), &mut metrics).await;
            ctx.metrics().merge(metrics.clone());
            own?;
            let mut residue = Residue::default();
            let shared = shared_prim(ctx, folders, scene, &mut residue, &mut metrics).await;
            ctx.metrics().merge(metrics.clone());
            let objects = clean_up_objects(ctx.primary(), &residue, folders.trash).await;
            let friendship = match ctx.secondary_or_fail()?.require_agent_id() {
                Ok(other) => end_any_friendship(ctx.primary(), other)
                    .await
                    .map(|_ended| ()),
                Err(error) => Err(error),
            };
            shared
                .and(objects)
                .and(friendship)
                .and_then(|()| hold_to_measured(grid, &metrics, MEASURED, SOURCE))
        })
    }
}

// ---------------------------------------------------------------------------
// Describing what came back.
// ---------------------------------------------------------------------------

/// What `bytes` read back are, against the `written` ones, in words that name
/// no id.
fn describe(bytes: &[u8], written: &[u8]) -> String {
    if bytes == written {
        return "the bytes written".to_owned();
    }
    if bytes.is_empty() {
        return "empty".to_owned();
    }
    if let (Ok(was), Ok(is)) = (
        sl_wire::parse_llsd_serialized(written),
        sl_wire::parse_llsd_serialized(bytes),
    ) && !matches!(was, Llsd::Undef)
    {
        return if was == is {
            format!(
                "the same LLSD written again, {} bytes for {}",
                bytes.len(),
                written.len()
            )
        } else {
            format!("other LLSD: {}", llsd_differences(&was, &is))
        };
    }
    if let (Ok(was), Ok(is)) = (
        serde_json::from_slice::<serde_json::Value>(written),
        serde_json::from_slice::<serde_json::Value>(bytes),
    ) {
        return if was == is {
            format!(
                "the same JSON written again, {} bytes for {}",
                bytes.len(),
                written.len()
            )
        } else {
            format!("other JSON: {}", json_differences(&was, &is))
        };
    }
    if let (Ok(was), Ok(is)) = (std::str::from_utf8(written), std::str::from_utf8(bytes)) {
        return text_differences(was, is);
    }
    if bytes.len() == written.len() {
        format!("{} bytes, the length written, other bytes", bytes.len())
    } else {
        format!("{} bytes for {}", bytes.len(), written.len())
    }
}

/// The lines two texts differ in: how many each has the other has not, and
/// the first word of each such line (ids taken out), in order.
fn text_differences(was: &str, is: &str) -> String {
    let before: Vec<&str> = was.lines().collect();
    let after: Vec<&str> = is.lines().collect();
    let kept_before: BTreeSet<&str> = before.iter().copied().collect();
    let kept_after: BTreeSet<&str> = after.iter().copied().collect();
    let removed: Vec<&str> = before
        .iter()
        .copied()
        .filter(|line| !kept_after.contains(line))
        .collect();
    let added: Vec<&str> = after
        .iter()
        .copied()
        .filter(|line| !kept_before.contains(line))
        .collect();
    if removed.is_empty() && added.is_empty() {
        return format!("the same lines, {} bytes for {}", is.len(), was.len());
    }
    let mut words: Vec<String> = Vec::new();
    for line in removed.iter().chain(added.iter()) {
        let word = without_ids(line.split_whitespace().next().unwrap_or("(blank)"));
        if !words.contains(&word) {
            words.push(word);
        }
    }
    format!(
        "text, {} line(s) gone and {} new: {}",
        removed.len(),
        added.len(),
        words.join(",")
    )
}

/// The paths two LLSD values differ at, `,`-joined, at most eight.
fn llsd_differences(was: &Llsd, is: &Llsd) -> String {
    let mut before = BTreeMap::new();
    flatten_llsd("", was, &mut before);
    let mut after = BTreeMap::new();
    flatten_llsd("", is, &mut after);
    differing_paths(&before, &after)
}

/// Every leaf of `value` under its path.
fn flatten_llsd(path: &str, value: &Llsd, out: &mut BTreeMap<String, String>) {
    match value {
        Llsd::Map(map) => {
            for (key, child) in map {
                flatten_llsd(&format!("{path}/{key}"), child, out);
            }
        }
        Llsd::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                flatten_llsd(&format!("{path}/{index}"), child, out);
            }
        }
        leaf => {
            let _previous = out.insert(path.to_owned(), format!("{leaf:?}"));
        }
    }
}

/// The paths two JSON values differ at, `,`-joined, at most eight.
fn json_differences(was: &serde_json::Value, is: &serde_json::Value) -> String {
    let mut before = BTreeMap::new();
    flatten_json("", was, &mut before);
    let mut after = BTreeMap::new();
    flatten_json("", is, &mut after);
    differing_paths(&before, &after)
}

/// Every leaf of `value` under its path.
fn flatten_json(path: &str, value: &serde_json::Value, out: &mut BTreeMap<String, String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                flatten_json(&format!("{path}/{key}"), child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                flatten_json(&format!("{path}/{index}"), child, out);
            }
        }
        leaf => {
            let _previous = out.insert(path.to_owned(), leaf.to_string());
        }
    }
}

/// The paths of two flattened values that are not the same: changed, gone
/// (`-`) or new (`+`).
fn differing_paths(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> String {
    let mut paths: Vec<String> = Vec::new();
    for (path, value) in before {
        match after.get(path) {
            None => paths.push(format!("-{path}")),
            Some(other) if other != value => paths.push(path.clone()),
            Some(_same) => {}
        }
    }
    for path in after.keys() {
        if !before.contains_key(path) {
            paths.push(format!("+{path}"));
        }
    }
    let total = paths.len();
    paths.truncate(8);
    if total > paths.len() {
        paths.push(format!("and {} more", total.saturating_sub(8)));
    }
    paths.join(",")
}

/// One road's answer as a metric: its status and, where it read bytes, what
/// they are against `written`.
fn road_text(status: &str, bytes: Option<&[u8]>, written: &[u8]) -> String {
    match bytes {
        Some(bytes) => format!("{status}: {}", describe(bytes, written)),
        None => status.to_owned(),
    }
}

/// How an asset id stands to `saved`: the saved one, another, nil or none.
fn asset_role(asset: Option<Uuid>, saved: Option<Uuid>) -> String {
    match asset {
        None => "none".to_owned(),
        Some(asset) if asset.is_nil() => "nil".to_owned(),
        Some(asset) if Some(asset) == saved => "the saved asset".to_owned(),
        Some(_asset) => "another asset".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// A's own saves.
// ---------------------------------------------------------------------------

/// Everything A's legs share.
struct Own<'a> {
    /// The census handle.
    census: Census<'a>,
    /// The inventory root.
    root: Uuid,
    /// The Trash.
    trash: Uuid,
    /// The run folder `F`.
    folder: Uuid,
    /// The folders the run made, for the clean-up.
    made: Made,
    /// The fixture table.
    fixtures: Vec<SeededAsset>,
}

impl Own<'_> {
    /// Lets what an earlier step caused arrive and be dropped.
    async fn drain(&mut self) {
        let _drained = self.census.a.wait_for(DRAIN, |_event| None::<()>).await;
    }

    /// The fixture of `name`.
    fn fixture(&self, name: &str) -> Result<SeededAsset, TestFailure> {
        self.fixtures
            .iter()
            .find(|fixture| fixture.name == name)
            .cloned()
            .ok_or_else(|| TestFailure::State(format!("sl-test-assets has no {name}")))
    }

    /// The item fetch's statement of `item`.
    async fn item(&self, item: Uuid) -> Option<ItemState> {
        let raw = self.census.fetch_item(FI2, self.census.agent, item).await;
        raw.body
            .as_ref()
            .and_then(|body| body.get("items"))
            .and_then(Llsd::as_array)
            .and_then(<[Llsd]>::first)
            .map(item_state)
    }

    /// Records the asset the item fetch states for `item` under `leg`, against
    /// `saved`; and returns it.
    async fn record_asset(
        &self,
        metrics: &mut Metrics,
        leg: &str,
        item: Uuid,
        saved: Option<Uuid>,
    ) -> Option<Uuid> {
        let asset = self.item(item).await.and_then(|state| state.asset);
        tracing::debug!(
            leg,
            ?asset,
            ?saved,
            "the item's asset against the saved one"
        );
        metrics.set(&format!("{leg}_item_asset"), asset_role(asset, saved));
        asset
    }

    /// Reads `asset` of `kind` through `ViewerAsset`.
    async fn viewer_asset(&self, asset: Uuid, kind: AssetType) -> (String, Option<Vec<u8>>) {
        if asset.is_nil() {
            return ("no asset".to_owned(), None);
        }
        let (Some(url), Some(key)) = (self.census.a.cap(VIEWER_ASSET), kind.get_asset_query_key())
        else {
            return ("no capability".to_owned(), None);
        };
        let request = self
            .census
            .http
            .get(format!("{url}?{key}={asset}"))
            .header(ACCEPT, "*/*");
        match request.send().await {
            Ok(response) => {
                let status = response.status().as_u16();
                let bytes = response.bytes().await.map(|bytes| bytes.to_vec()).ok();
                if status == 200 {
                    ("200".to_owned(), bytes)
                } else {
                    (status.to_string(), None)
                }
            }
            Err(error) => (
                format!("no answer: {}", without_ids(&error.to_string())),
                None,
            ),
        }
    }

    /// Reads the asset of the inventory item `item` over the UDP
    /// `TransferRequest`, naming `asset` (nil where the grid hid it).
    async fn transfer(
        &mut self,
        item: Uuid,
        asset: Uuid,
        kind: AssetType,
    ) -> Result<(String, Option<Vec<u8>>), TestFailure> {
        self.drain().await;
        self.census
            .a
            .send(Command::FetchInventoryItemAsset {
                item_id: InventoryKey::from(item),
                asset_id: AssetKey::from(asset),
                asset_type: kind,
            })
            .await?;
        let wanted = InventoryKey::from(item);
        let outcome = self
            .census
            .a
            .wait_for(TRANSFER_TIMEOUT, |event| match event {
                Event::InventoryItemAssetReceived {
                    item: received,
                    data,
                    ..
                } if *received == wanted => Some(("received".to_owned(), Some(data.clone()))),
                Event::TransferFailed { status, .. } => Some((format!("failed: {status:?}"), None)),
                _ => None,
            })
            .await;
        match outcome {
            Ok(answer) => Ok(answer),
            Err(TestFailure::Timeout(_)) => Ok(("no answer".to_owned(), None)),
            Err(other) => Err(other),
        }
    }

    /// Reads `item`'s body both ways and records each under `leg`, described
    /// against `written`. `asset` is what the item names (or the save named).
    async fn read_back(
        &mut self,
        metrics: &mut Metrics,
        leg: &str,
        item: Uuid,
        asset: Option<Uuid>,
        kind: AssetType,
        written: &[u8],
    ) -> Result<(), TestFailure> {
        let asset = asset.unwrap_or_default();
        let (status, bytes) = self.viewer_asset(asset, kind).await;
        metrics.set(
            &format!("{leg}_viewer_asset"),
            road_text(&status, bytes.as_deref(), written),
        );
        let (status, bytes) = self.transfer(item, asset, kind).await?;
        metrics.set(
            &format!("{leg}_transfer"),
            road_text(&status, bytes.as_deref(), written),
        );
        Ok(())
    }

    /// Makes the run folder `F` under the root.
    async fn make_folder(&mut self) -> Result<Uuid, TestFailure> {
        let name = self.census.name("save");
        self.census
            .a
            .send(Command::CreateInventoryFolder {
                folder_id: InventoryFolderKey::from(Uuid::new_v4()),
                parent_id: InventoryFolderKey::from(self.root),
                folder_type: FolderType::None,
                name: name.clone(),
            })
            .await?;
        let _listed = self
            .census
            .settle(self.root, |children| {
                children.iter().any(|(listed, _id)| *listed == name)
            })
            .await;
        let id = self
            .census
            .children(self.root)
            .await
            .into_iter()
            .find(|(listed, _id)| *listed == name)
            .map(|(_name, id)| id)
            .ok_or_else(|| {
                TestFailure::Assertion("the grid never listed the run folder".to_owned())
            })?;
        self.made.folders.push(id);
        Ok(id)
    }

    /// Waits for the item named `name` to be announced; the item.
    async fn announced(&mut self, name: &str) -> Result<Option<InventoryItem>, TestFailure> {
        let wanted = name.to_owned();
        let outcome = self
            .census
            .a
            .wait_for(STEP_TIMEOUT, |event| match event {
                Event::InventoryItemCreated { item, .. } if item.name == wanted => {
                    Some(item.clone())
                }
                Event::InventoryBulkUpdate { items, .. } => {
                    items.iter().find(|item| item.name == wanted).cloned()
                }
                _ => None,
            })
            .await;
        match outcome {
            Ok(item) => Ok(Some(item)),
            Err(TestFailure::Timeout(_)) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// Makes an empty item of `fixture`'s class in `F`.
    async fn make_item(&mut self, fixture: &SeededAsset) -> Result<InventoryItem, TestFailure> {
        let name = self
            .census
            .name(&fixture.name.to_lowercase().replace(' ', "-"));
        self.drain().await;
        self.census
            .a
            .send(Command::CreateInventoryItem(NewInventoryItem {
                folder_id: InventoryFolderKey::from(self.folder),
                transaction_id: Uuid::nil(),
                next_owner_mask: Permissions::ALL,
                asset_type: fixture.asset_type,
                inv_type: fixture.inv_type,
                // A settings item carries its kind in the flags (a sky is 0).
                wearable_type: fixture.wearable_type.unwrap_or(WearableType::Shape),
                name: name.clone(),
                description: "sl-conformance asset-save".to_owned(),
            }))
            .await?;
        self.announced(&name).await?.ok_or_else(|| {
            TestFailure::Assertion(format!("the grid never made the {} item", fixture.name))
        })
    }

    /// Leg 1: the classes uploaded as new items.
    async fn uploads(&mut self, metrics: &mut Metrics) -> Result<(), TestFailure> {
        for (leg, name, class) in [
            (
                "texture",
                "Fixture Texture",
                UploadClass::Texture {
                    width: 32,
                    height: 32,
                },
            ),
            ("sound", "Fixture Sound", UploadClass::Sound),
            ("animation", "Fixture Animation", UploadClass::Animation),
        ] {
            let fixture = self.fixture(name)?;
            let benefits = self
                .census
                .a
                .login_account()
                .and_then(|account| account.benefits.clone());
            let cost = expected_upload_cost(class, benefits.as_ref(), None);
            self.drain().await;
            self.census
                .a
                .send(Command::UploadAsset {
                    folder_id: InventoryFolderKey::from(self.folder),
                    asset_type: fixture.asset_type,
                    inventory_type: fixture.inv_type,
                    name: self.census.name(leg),
                    description: "sl-conformance asset-save".to_owned(),
                    next_owner_mask: Permissions::ALL,
                    group_mask: Permissions::empty(),
                    everyone_mask: Permissions::empty(),
                    expected_upload_cost: i32::try_from(cost.0).unwrap_or(i32::MAX),
                    data: fixture.body.clone(),
                })
                .await?;
            let outcome = self
                .census
                .a
                .wait_for(SAVE_TIMEOUT, |event| match event {
                    Event::AssetUploaded {
                        new_asset,
                        new_inventory_item,
                        ..
                    } => Some(Ok((*new_asset, *new_inventory_item))),
                    Event::AssetUploadFailed { reason } => Some(Err(without_ids(reason))),
                    _ => None,
                })
                .await;
            let (asset, item) = match outcome {
                Ok(Ok((asset, Some(item)))) => (asset, item),
                Ok(Ok((_asset, None))) => {
                    metrics.set(&format!("{leg}_upload"), "uploaded, no item named");
                    continue;
                }
                Ok(Err(reason)) => {
                    metrics.set(&format!("{leg}_upload"), format!("failed: {reason}"));
                    continue;
                }
                Err(TestFailure::Timeout(_)) => {
                    metrics.set(&format!("{leg}_upload"), "no answer");
                    continue;
                }
                Err(other) => return Err(other),
            };
            metrics.set(&format!("{leg}_upload"), "uploaded");
            let named = self.record_asset(metrics, leg, item, Some(asset)).await;
            self.read_back(
                metrics,
                leg,
                item,
                named.or(Some(asset)),
                fixture.asset_type,
                &fixture.body,
            )
            .await?;
        }
        Ok(())
    }

    /// Leg 2: the classes saved over an update capability, and the script.
    async fn capability_saves(&mut self, metrics: &mut Metrics) -> Result<(), TestFailure> {
        for (leg, name) in [
            ("notecard", "Fixture Notecard"),
            ("gesture", "Fixture Gesture"),
            ("settings", "Fixture Settings"),
            ("material", "Fixture Material"),
        ] {
            let fixture = self.fixture(name)?;
            let sl_test_assets::inventory::SavePath::UpdateCap(kind) = fixture.save_path else {
                return Err(TestFailure::State(format!(
                    "{name} is not saved over a capability"
                )));
            };
            if self.census.a.cap(kind.cap()).is_none() {
                for key in ["save", "item_asset", "viewer_asset", "transfer"] {
                    metrics.set(&format!("{leg}_{key}"), "no capability");
                }
                continue;
            }
            let item = self.make_item(&fixture).await?;
            let item_id = item.item_id.uuid();
            let (answer, saved) = self
                .save_over_cap(item_id, kind, fixture.edited_body.clone())
                .await?;
            metrics.set(&format!("{leg}_save"), answer);
            let named = self.record_asset(metrics, leg, item_id, saved).await;
            self.read_back(
                metrics,
                leg,
                item_id,
                named.or(saved),
                fixture.asset_type,
                &fixture.edited_body,
            )
            .await?;
        }

        let fixture = self.fixture("Fixture Script")?;
        let item = self.make_item(&fixture).await?;
        let item_id = item.item_id.uuid();
        self.drain().await;
        self.census
            .a
            .send(Command::UploadScript {
                location: ScriptUploadLocation::AgentInventory {
                    item_id: item.item_id,
                },
                target: ScriptTarget::Mono,
                source: fixture.edited_body.clone(),
            })
            .await?;
        let outcome = self
            .census
            .a
            .wait_for(SAVE_TIMEOUT, |event| match event {
                Event::ScriptUploaded {
                    new_asset,
                    compiled,
                    ..
                } => Some(Ok((*new_asset, *compiled))),
                Event::AssetUploadFailed { reason } => Some(Err(without_ids(reason))),
                _ => None,
            })
            .await;
        let saved = match outcome {
            Ok(Ok((asset, compiled))) => {
                metrics.set(
                    "script_save",
                    if compiled {
                        "saved, compiled"
                    } else {
                        "saved, not compiled"
                    },
                );
                asset
            }
            Ok(Err(reason)) => {
                metrics.set("script_save", format!("failed: {reason}"));
                None
            }
            Err(TestFailure::Timeout(_)) => {
                metrics.set("script_save", "no answer");
                None
            }
            Err(other) => return Err(other),
        };
        let named = self.record_asset(metrics, "script", item_id, saved).await;
        self.read_back(
            metrics,
            "script",
            item_id,
            named,
            fixture.asset_type,
            &fixture.edited_body,
        )
        .await
    }

    /// Saves `body` into `item` over the update capability of `kind`: the
    /// answer and the asset it named.
    async fn save_over_cap(
        &mut self,
        item: Uuid,
        kind: UpdatableAssetType,
        body: Vec<u8>,
    ) -> Result<(String, Option<Uuid>), TestFailure> {
        self.drain().await;
        self.census
            .a
            .send(Command::UpdateInventoryAsset {
                location: AssetUpdateLocation::AgentInventory {
                    item_id: InventoryKey::from(item),
                },
                asset_type: kind,
                data: body,
            })
            .await?;
        let outcome = self
            .census
            .a
            .wait_for(SAVE_TIMEOUT, |event| match event {
                Event::AssetUploaded { new_asset, .. } => Some(if new_asset.is_nil() {
                    ("saved a nil asset".to_owned(), None)
                } else {
                    ("saved".to_owned(), Some(*new_asset))
                }),
                Event::AssetUploadFailed { reason } => {
                    Some((format!("failed: {}", without_ids(reason)), None))
                }
                _ => None,
            })
            .await;
        match outcome {
            Ok(answer) => Ok(answer),
            Err(TestFailure::Timeout(_)) => Ok(("no answer".to_owned(), None)),
            Err(other) => Err(other),
        }
    }

    /// Leg 3: the wearables, by each road.
    async fn wearables(&mut self, metrics: &mut Metrics) -> Result<(), TestFailure> {
        for (leg, name) in [("shirt", "Fixture Shirt"), ("shape", "Fixture Shape")] {
            let fixture = self.fixture(name)?;
            let wearable_type = fixture.wearable_type.unwrap_or(WearableType::Shape);

            // Made with its first body.
            let item_name = self.census.name(leg);
            let transaction = Uuid::new_v4();
            self.drain().await;
            self.census
                .a
                .send(Command::CreateInventoryItemWithAsset {
                    item: Box::new(NewInventoryItem {
                        folder_id: InventoryFolderKey::from(self.folder),
                        transaction_id: transaction,
                        next_owner_mask: Permissions::ALL,
                        asset_type: fixture.asset_type,
                        inv_type: fixture.inv_type,
                        wearable_type,
                        name: item_name.clone(),
                        description: "sl-conformance asset-save".to_owned(),
                    }),
                    data: fixture.body.clone(),
                })
                .await?;
            let Some(item) = self.announced(&item_name).await? else {
                metrics.set(&format!("{leg}_made"), "never announced");
                continue;
            };
            metrics.set(&format!("{leg}_made"), "announced");
            let item_id = item.item_id.uuid();
            let named = self
                .record_asset(
                    metrics,
                    &format!("{leg}_made"),
                    item_id,
                    Some(item.asset_id),
                )
                .await;
            self.read_back(
                metrics,
                &format!("{leg}_made"),
                item_id,
                named,
                fixture.asset_type,
                &fixture.body,
            )
            .await?;

            // The UDP road: a raw upload, a raw `UpdateInventoryItem`.
            let item = self.current(&item).await;
            let (answer, saved) = self
                .raw_save(&item, &fixture, &fixture.edited_body, Road::Udp)
                .await?;
            metrics.set(&format!("{leg}_udp_save"), answer);
            let named = self
                .record_asset(metrics, &format!("{leg}_udp"), item_id, saved)
                .await;
            self.read_back(
                metrics,
                &format!("{leg}_udp"),
                item_id,
                named,
                fixture.asset_type,
                &fixture.edited_body,
            )
            .await?;

            // The AIS3 road: a raw upload, an AIS3 `PATCH` with `hash_id`.
            let item = self.current(&item).await;
            if self.census.a.cap(AIS).is_none() {
                for key in [
                    "ais_save",
                    "ais_answer",
                    "ais_item_asset",
                    "ais_viewer_asset",
                    "ais_transfer",
                ] {
                    metrics.set(&format!("{leg}_{key}"), "no capability");
                }
            } else {
                let (answer, saved) = self
                    .raw_save(&item, &fixture, &fixture.body, Road::Ais(metrics, leg))
                    .await?;
                metrics.set(&format!("{leg}_ais_save"), answer);
                let named = self
                    .record_asset(metrics, &format!("{leg}_ais"), item_id, saved)
                    .await;
                self.read_back(
                    metrics,
                    &format!("{leg}_ais"),
                    item_id,
                    named,
                    fixture.asset_type,
                    &fixture.body,
                )
                .await?;
            }

            // The client's own save, by whichever road it takes on this grid.
            let item = self.current(&item).await;
            let transaction = TransactionId::from(Uuid::new_v4());
            self.drain().await;
            self.census
                .a
                .send(Command::SaveInventoryAsset {
                    item: Box::new(item.clone()),
                    asset_type: fixture.asset_type,
                    transaction_id: transaction,
                    data: fixture.edited_body.clone(),
                })
                .await?;
            let (answer, saved) = self.await_save(Some(transaction), item.item_id).await?;
            metrics.set(&format!("{leg}_client_save"), answer);
            let named = self
                .record_asset(metrics, &format!("{leg}_client"), item_id, saved)
                .await;
            self.read_back(
                metrics,
                &format!("{leg}_client"),
                item_id,
                named,
                fixture.asset_type,
                &fixture.edited_body,
            )
            .await?;
        }
        Ok(())
    }

    /// `item` as the grid states it now, its asset included; `item` itself
    /// where the fetch says nothing.
    async fn current(&self, item: &InventoryItem) -> InventoryItem {
        let mut current = item.clone();
        if let Some(asset) = self
            .item(item.item_id.uuid())
            .await
            .and_then(|state| state.asset)
        {
            current.asset_id = asset;
        }
        current
    }

    /// Uploads `body` over a raw `AssetUploadRequest` and binds it to `item`
    /// by `road`: what became of the upload, and the asset it stored.
    async fn raw_save(
        &mut self,
        item: &InventoryItem,
        fixture: &SeededAsset,
        body: &[u8],
        road: Road<'_>,
    ) -> Result<(String, Option<Uuid>), TestFailure> {
        let transaction = Uuid::new_v4();
        self.drain().await;
        self.census
            .send_raw(AnyMessage::AssetUploadRequest(AssetUploadRequest {
                asset_block: AssetUploadRequestAssetBlockBlock {
                    transaction_id: transaction,
                    r#type: i8::try_from(fixture.asset_type.to_code()).unwrap_or_default(),
                    tempfile: false,
                    store_local: false,
                    asset_data: body.to_vec(),
                },
            }))
            .await?;
        match road {
            Road::Udp => {
                let message = update_inventory_item_message(
                    self.census.a.require_agent_id()?,
                    self.census.session_id,
                    item,
                    transaction,
                    sl_client_tokio::InventoryCallbackId(0),
                )
                .map_err(|error| {
                    TestFailure::State(format!("the update does not encode: {error}"))
                })?;
                self.census.send_raw(message).await?;
            }
            Road::Ais(metrics, leg) => {
                let body = ais_item_update_body(item, TransactionId::from(transaction)).map_err(
                    |error| TestFailure::State(format!("the PATCH does not encode: {error}")),
                )?;
                let raw = self
                    .census
                    .send_llsd(
                        AIS,
                        reqwest::Method::PATCH,
                        &format!("/item/{}", item.item_id.uuid()),
                        &body,
                    )
                    .await;
                metrics.set(
                    &format!("{leg}_ais_answer"),
                    ais_answer(&raw, item.item_id.uuid()),
                );
            }
        }
        // The completion of an upload the session did not start names no
        // transaction; this run starts no other.
        self.await_save(None, item.item_id).await
    }

    /// Waits for a save's completion — the one naming `transaction`, `None`
    /// for an upload the session did not start — and for the item update
    /// that binds it to `item`, which may come after it: what became of the
    /// save (and whether the item was updated), and the asset it stored.
    async fn await_save(
        &mut self,
        transaction: Option<TransactionId>,
        item: InventoryKey,
    ) -> Result<(String, Option<Uuid>), TestFailure> {
        let started = Instant::now();
        let mut stored: Option<(Uuid, bool)> = None;
        let mut updated: Option<Uuid> = None;
        loop {
            // Once the upload is answered, its item update gets a window of
            // its own; until then the whole save timeout.
            let limit = if stored.is_some() {
                WINDOW
            } else {
                SAVE_TIMEOUT
            };
            let remaining = limit.saturating_sub(started.elapsed());
            if remaining.is_zero() || (stored.is_some() && updated.is_some()) {
                break;
            }
            let outcome = self
                .census
                .a
                .wait_for(remaining, |event| match event {
                    Event::InventoryAssetSaved {
                        transaction_id,
                        asset_id,
                        success,
                    } if *transaction_id == transaction => {
                        Some((Some((*asset_id, *success)), None))
                    }
                    Event::InventoryItemCreated { item: created, .. }
                        if created.item_id == item =>
                    {
                        Some((None, Some(created.asset_id)))
                    }
                    Event::InventoryBulkUpdate { items, .. } => items
                        .iter()
                        .find(|listed| listed.item_id == item)
                        .map(|listed| (None, Some(listed.asset_id))),
                    _ => None,
                })
                .await;
            match outcome {
                Ok((completion, update)) => {
                    stored = stored.or(completion);
                    updated = update.or(updated);
                }
                Err(TestFailure::Timeout(_)) => break,
                Err(other) => return Err(other),
            }
        }
        let update = match (updated, stored) {
            (None, _) => "the item not updated".to_owned(),
            (Some(asset), Some((saved, _))) if asset == saved => {
                "the item updated to it".to_owned()
            }
            (Some(asset), _) => format!("the item updated to {}", asset_role(Some(asset), None)),
        };
        Ok(match stored {
            Some((asset, true)) => (format!("stored, {update}"), Some(asset)),
            Some((_asset, false)) => (format!("refused, {update}"), None),
            None => (format!("no answer, {update}"), None),
        })
    }
}

/// Which road binds an upload to its item.
enum Road<'m> {
    /// The UDP `UpdateInventoryItem`.
    Udp,
    /// AIS3's `PATCH /item/<id>`; its answer is recorded under the leg.
    Ais(&'m mut Metrics, &'m str),
}

/// An AIS3 answer as a metric: the status, and for a map its keys and the
/// item's asset against nothing (ids are run-dependent).
fn ais_answer(raw: &crate::cases::inventory_fetch::Raw, item: Uuid) -> String {
    match (&raw.status, &raw.body) {
        (Err(reason), _) => without_ids(reason),
        (Ok(status), Some(body @ Llsd::Map(map))) => {
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            let updated = body
                .get("_updated_items")
                .and_then(Llsd::as_array)
                .is_some_and(|items| items.iter().filter_map(uuid_of).any(|id| id == item));
            format!(
                "{status}: {}{}",
                keys.join(","),
                if updated {
                    "; names the item updated"
                } else {
                    ""
                }
            )
        }
        (Ok(status), Some(Llsd::Undef)) => format!("{status}: undefined"),
        (Ok(status), Some(_other)) => format!("{status}: not a map"),
        (Ok(status), None) => format!("{status}: no LLSD"),
    }
}

/// A's own saves, in a run folder of their own.
async fn own_saves(a: &mut Session, metrics: &mut Metrics) -> Result<(), TestFailure> {
    // The region is there: `settle_both` waited for it.
    let started = Instant::now();
    while [FID2, FI2].iter().any(|name| a.cap(name).is_none()) && started.elapsed() < CAP_WAIT {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let agent = a.require_agent_id()?.uuid();
    let session_id = a.require_session_id()?;
    let login = a
        .login_success()
        .cloned()
        .ok_or_else(|| TestFailure::Assertion("no login answer kept".to_owned()))?;
    let root = login
        .inventory_root
        .ok_or_else(|| TestFailure::Assertion("login named no inventory root".to_owned()))?
        .uuid();
    let trash = login
        .inventory_skeleton
        .iter()
        .find(|folder| FolderType::from_code(folder.type_default) == FolderType::Trash)
        .map(|folder| folder.folder_id.uuid())
        .ok_or_else(|| TestFailure::Assertion("the skeleton named no Trash".to_owned()))?;
    let http = reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .pool_max_idle_per_host(0)
        .build()
        .map_err(|error| TestFailure::State(format!("building an HTTP client failed: {error}")))?;
    let tag: String = Uuid::new_v4()
        .simple()
        .to_string()
        .chars()
        .take(6)
        .collect();
    let fixtures = seeded_assets().map_err(|error| TestFailure::State(error.to_string()))?;
    let mut own = Own {
        census: Census {
            a,
            agent,
            session_id,
            http,
            tag,
        },
        root,
        trash,
        folder: Uuid::nil(),
        made: Made::default(),
        fixtures,
    };
    own.census
        .a
        .send(Command::ProbeCircuits(CircuitProbe::Observe))
        .await?;
    // Run folders an earlier run left behind go with this run's clean-up.
    for folder in [root, trash] {
        let leftovers: Vec<Uuid> = own
            .census
            .listing(folder, View::Fetch)
            .await
            .into_iter()
            .filter(|(name, _id)| name.starts_with("conf-inv-") && name.ends_with("-save"))
            .map(|(_name, id)| id)
            .collect();
        own.made.folders.extend(leftovers);
    }
    let outcome = async {
        own.folder = own.make_folder().await?;
        own.uploads(metrics).await?;
        own.capability_saves(metrics).await?;
        own.wearables(metrics).await
    }
    .await;
    let cleaned = clean_up_folders(&own.census, &own.made, own.root, own.trash, false).await;
    own.census
        .a
        .send(Command::ProbeCircuits(CircuitProbe::Off))
        .await?;
    outcome.and(cleaned)
}

// ---------------------------------------------------------------------------
// Two avatars, one prim.
// ---------------------------------------------------------------------------

/// What one session was sent during a window.
#[derive(Debug, Default)]
struct Window {
    /// The contents serials of the prim's records, in arrival order.
    records: Vec<i16>,
    /// How many unasked contents listings of the prim arrived.
    replies: usize,
    /// Whether the prim was sent again in a full update.
    full_update: bool,
    /// The running states pushed for the prim's script.
    running: Vec<bool>,
    /// The lines of chat heard.
    chats: Vec<String>,
    /// How each save of the session's ended.
    saves: Vec<Result<(), String>>,
    /// The alerts.
    alerts: Vec<String>,
}

impl Window {
    /// How the session was told of the write: by the prim's record (at a new
    /// serial or the old one), an unasked listing, the prim again, a
    /// `ScriptRunning` — or `nothing`.
    fn told(&self, before: i16) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.records.is_empty() {
            parts.push(if self.records.iter().any(|serial| *serial != before) {
                "properties".to_owned()
            } else {
                "properties at the old serial".to_owned()
            });
        }
        if self.replies > 0 {
            parts.push("listing".to_owned());
        }
        if self.full_update {
            parts.push("full update".to_owned());
        }
        if !self.running.is_empty() {
            let states: BTreeSet<&str> = self
                .running
                .iter()
                .map(|running| if *running { "running" } else { "not running" })
                .collect();
            parts.push(format!(
                "ScriptRunning {}",
                states.into_iter().collect::<Vec<_>>().join("/")
            ));
        }
        if parts.is_empty() {
            "nothing".to_owned()
        } else {
            parts.join("+")
        }
    }

    /// Which of the run's script lines were heard, by who said them: `A`,
    /// `B`, both, or `nothing`.
    fn started(&self) -> String {
        let mut who: Vec<&str> = Vec::new();
        for line in &self.chats {
            if let Some(rest) = line.strip_prefix(STARTED) {
                let speaker = rest.trim();
                for name in ["A", "B"] {
                    if speaker == name && !who.contains(&name) {
                        who.push(name);
                    }
                }
            }
        }
        who.sort_unstable();
        if who.is_empty() {
            "nothing".to_owned()
        } else {
            who.join(",")
        }
    }

    /// The save's outcome: `saved`, the refusal, or `no answer`.
    fn saved(&self) -> String {
        match self.saves.first() {
            Some(Ok(())) => "saved".to_owned(),
            Some(Err(reason)) => format!("failed: {}", without_ids(reason)),
            None => "no answer".to_owned(),
        }
    }
}

/// Listens on `session` for `window`, or until `until` says it has what it
/// came for and [`DRAIN`] more has passed.
async fn hear(
    session: &mut Session,
    task: ObjectKey,
    local_id: sl_client_tokio::RegionLocalObjectId,
    window: Duration,
    mut until: impl FnMut(&Window) -> bool,
) -> Result<Window, TestFailure> {
    let mut heard = Window::default();
    let started = Instant::now();
    let mut done_at: Option<Instant> = None;
    loop {
        if done_at.is_none() && until(&heard) {
            done_at = Some(Instant::now());
        }
        let remaining = done_at.map_or_else(
            || window.saturating_sub(started.elapsed()),
            |at| DRAIN.saturating_sub(at.elapsed()),
        );
        if remaining.is_zero() {
            return Ok(heard);
        }
        let outcome = session
            .wait_for(remaining, |event| {
                match event {
                    Event::ObjectProperties(properties) if properties.object_id == task => {
                        heard.records.push(properties.inventory_serial);
                    }
                    Event::TaskInventoryReply(reply) if reply.task == task => {
                        heard.replies = heard.replies.saturating_add(1);
                    }
                    Event::ObjectStreamBatch(batch)
                        if !batch.child
                            && batch.form == ObjectUpdateForm::Full
                            && batch
                                .entries
                                .iter()
                                .any(|entry| entry.known && entry.local_id == local_id) =>
                    {
                        heard.full_update = true;
                    }
                    Event::ScriptRunning {
                        object_id, running, ..
                    } if *object_id == task => heard.running.push(*running),
                    Event::ChatReceived(chat) if !chat.message.is_empty() => {
                        heard.chats.push(chat.message.clone());
                    }
                    Event::AssetUploaded { .. } => heard.saves.push(Ok(())),
                    Event::ScriptUploaded {
                        compiled, errors, ..
                    } => heard.saves.push(if *compiled {
                        Ok(())
                    } else {
                        Err(format!("not compiled: {errors:?}"))
                    }),
                    Event::AssetUploadFailed { reason } => heard.saves.push(Err(reason.clone())),
                    Event::AlertMessage { message, .. }
                    | Event::AgentAlertMessage { message, .. } => {
                        heard.alerts.push(without_ids(message));
                    }
                    _ => return None,
                }
                Some(())
            })
            .await;
        match outcome {
            Ok(()) => {}
            Err(TestFailure::Timeout(_)) => return Ok(heard),
            Err(other) => return Err(other),
        }
    }
}

/// Befriends A and B and grants B the right to modify A's objects; whether
/// the grant was echoed.
async fn befriend(ctx: &mut TestContext) -> Result<String, TestFailure> {
    let a_id = ctx.primary().require_agent_id()?;
    let b_id = ctx.secondary_or_fail()?.require_agent_id()?;
    let _ended = end_any_friendship(ctx.primary(), b_id).await?;
    ctx.primary()
        .send(Command::OfferFriendship {
            to_agent_id: b_id,
            message: "sl-conformance asset-save".to_owned(),
        })
        .await?;
    let offer = ctx
        .secondary_or_fail()?
        .wait_for(REPLY_TIMEOUT, |event| match event {
            Event::InstantMessageReceived(im)
                if im.from_agent_id == a_id && im.dialog == ImDialog::FriendshipOffered =>
            {
                Some((**im).clone())
            }
            _ => None,
        })
        .await?;
    ctx.secondary_or_fail()?
        .send(Command::AcceptFriendship {
            transaction_id: TransactionId::from(offer.id),
            friend_id: a_id.uuid().into(),
            calling_card_folder: InventoryFolderKey::from(Uuid::nil()),
            use_offline_cap: false,
        })
        .await?;
    ctx.primary()
        .wait_for(REPLY_TIMEOUT, |event| match event {
            Event::InstantMessageReceived(im)
                if im.from_agent_id == b_id && im.dialog == ImDialog::FriendshipAccepted =>
            {
                Some(())
            }
            _ => None,
        })
        .await?;
    let rights = FriendRights(
        FriendRights::CAN_SEE_ONLINE
            | FriendRights::CAN_SEE_ON_MAP
            | FriendRights::CAN_MODIFY_OBJECTS,
    );
    let first = Instant::now();
    loop {
        ctx.primary()
            .send(Command::GrantUserRights {
                target: b_id.uuid().into(),
                rights,
            })
            .await?;
        match ctx
            .primary()
            .wait_for(GRANT_ATTEMPT_WINDOW, |event| match event {
                Event::FriendRightsChanged {
                    friend_id,
                    granted_to_us,
                    ..
                } if friend_id.uuid() == b_id.uuid() && !*granted_to_us => Some(()),
                _ => None,
            })
            .await
        {
            Ok(()) => break,
            Err(TestFailure::Timeout(_)) if first.elapsed() < REPLY_TIMEOUT => {}
            Err(TestFailure::Timeout(_)) => return Ok("never echoed".to_owned()),
            Err(other) => return Err(other),
        }
    }
    // The friend's own notice of the grant, so its rights are in place.
    let notice = ctx
        .secondary_or_fail()?
        .wait_for(WINDOW, |event| match event {
            Event::FriendRightsChanged {
                friend_id,
                granted_to_us,
                ..
            } if friend_id.uuid() == a_id.uuid() && *granted_to_us => Some(()),
            _ => None,
        })
        .await;
    match notice {
        Ok(()) => Ok("echoed, the friend told".to_owned()),
        Err(TestFailure::Timeout(_)) => Ok("echoed, the friend not told".to_owned()),
        Err(other) => Err(other),
    }
}

/// A script body that shouts who saved it when it starts: a shout carries
/// 100 m, so B hears it wherever its login put it near the build spot.
fn started_script(who: &str) -> Vec<u8> {
    format!("default\n{{\n    state_entry()\n    {{\n        llShout(0, \"{STARTED} {who}\");\n    }}\n}}\n")
        .into_bytes()
}

/// Who wrote `bytes`, of the bodies in `bodies`: the writer's name, or
/// `neither` (described against the first).
fn whose(bytes: Option<&[u8]>, bodies: &[(&str, &[u8])]) -> String {
    let Some(bytes) = bytes else {
        return "not read".to_owned();
    };
    for (who, body) in bodies {
        if bytes == *body {
            return format!("{who}'s, whole");
        }
    }
    bodies.first().map_or_else(
        || "neither".to_owned(),
        |(_who, body)| format!("neither: {}", describe(bytes, body)),
    )
}

/// The prim the two avatars save into.
struct Prim {
    /// The cube.
    cube: Object,
    /// The cube as B knows it.
    theirs: sl_client_tokio::ScopedObjectId,
    /// The contents serial as A last read it.
    serial: i16,
}

/// Which avatar a leg's write comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    /// The owner.
    A,
    /// The friend.
    B,
}

/// Saves `body` into the prim's `item` as `who` (a notecard over the update
/// capability, or a script over `UpdateScriptTask`).
async fn send_save(
    ctx: &mut TestContext,
    who: Who,
    prim: &Prim,
    item: InventoryKey,
    script: bool,
    body: Vec<u8>,
) -> Result<(), TestFailure> {
    let task_id = prim.cube.full_id;
    let session = match who {
        Who::A => ctx.primary(),
        Who::B => ctx.secondary_or_fail()?,
    };
    let command = if script {
        Command::UploadScript {
            location: ScriptUploadLocation::TaskInventory {
                task_id,
                item_id: item,
                running: true,
                experience: None,
            },
            target: ScriptTarget::Mono,
            source: body,
        }
    } else {
        Command::UpdateInventoryAsset {
            location: AssetUpdateLocation::TaskInventory {
                task_id,
                item_id: item,
            },
            asset_type: UpdatableAssetType::Notecard,
            data: body,
        }
    };
    session.send(command).await
}

/// What both avatars heard after a save, the contents after it and the body
/// A reads back; recorded under `leg`.
#[expect(
    clippy::too_many_arguments,
    reason = "one leg's record: who wrote what into which item, read back against whose bodies"
)]
async fn after_save(
    ctx: &mut TestContext,
    metrics: &mut Metrics,
    prim: &mut Prim,
    leg: &str,
    writers: &[Who],
    item: InventoryKey,
    script: bool,
    bodies: &[(&str, &[u8])],
) -> Result<(), TestFailure> {
    let task = prim.cube.full_id;
    let before = prim.serial;
    let want_saves = |who: Who| writers.contains(&who);
    let a_heard = hear(ctx.primary(), task, prim.cube.local_id, WINDOW, |heard| {
        !want_saves(Who::A) || !heard.saves.is_empty()
    })
    .await?;
    let b_local = prim.theirs.id;
    let b_heard = hear(ctx.secondary_or_fail()?, task, b_local, WINDOW, |heard| {
        !want_saves(Who::B) || !heard.saves.is_empty()
    })
    .await?;
    for (who, heard) in [(Who::A, &a_heard), (Who::B, &b_heard)] {
        let name = if who == Who::A { "a" } else { "b" };
        if writers.contains(&who) {
            metrics.set(&format!("{leg}_{name}_save"), heard.saved());
        }
        metrics.set(&format!("{leg}_told_{name}"), heard.told(before));
        metrics.set(
            &format!("{leg}_alert_{name}"),
            if heard.alerts.is_empty() {
                "none".to_owned()
            } else {
                heard.alerts.join(" | ")
            },
        );
        if script {
            metrics.set(&format!("{leg}_{name}_heard_start"), heard.started());
        }
    }
    let after = listing(ctx.primary(), prim.cube.scoped_id(), task).await?;
    metrics.set(
        &format!("{leg}_serial_step"),
        i64::from(after.serial).saturating_sub(i64::from(before)),
    );
    metrics.set(
        &format!("{leg}_item"),
        if after.holds(item) {
            "the same item"
        } else {
            "gone"
        },
    );
    prim.serial = after.serial;
    if script {
        let running = script_running(ctx.primary(), task, item).await?;
        metrics.set(&format!("{leg}_running"), running);
    }
    let asset = after
        .items
        .iter()
        .find(|listed| listed.item_id == item)
        .and_then(|listed| listed.asset_id)
        .unwrap_or_else(|| AssetKey::from(Uuid::nil()));
    let read = match read_task_item(ctx.primary(), task, item, asset, script).await? {
        Ok(bytes) => whose(Some(&bytes), bodies),
        Err(reason) => reason,
    };
    metrics.set(&format!("{leg}_read"), read);
    Ok(())
}

/// Whether the script `item` in `task` runs, as its owner is answered.
async fn script_running(
    session: &mut Session,
    task: ObjectKey,
    item: InventoryKey,
) -> Result<&'static str, TestFailure> {
    session
        .send(Command::RequestScriptRunning {
            object_id: task,
            item_id: item,
        })
        .await?;
    let answer = session
        .wait_for(WINDOW, |event| match event {
            Event::ScriptRunning {
                object_id,
                item_id,
                running,
            } if *object_id == task && *item_id == item => Some(*running),
            _ => None,
        })
        .await;
    match answer {
        Ok(true) => Ok("running"),
        Ok(false) => Ok("not running"),
        Err(TestFailure::Timeout(_)) => Ok("no answer"),
        Err(other) => Err(other),
    }
}

/// Reads the body of the prim's `item` over the UDP transfer, naming the
/// `asset` its contents listing states: the bytes, or why there are none.
async fn read_task_item(
    session: &mut Session,
    task: ObjectKey,
    item: InventoryKey,
    asset: AssetKey,
    script: bool,
) -> Result<Result<Vec<u8>, String>, TestFailure> {
    session
        .send(Command::FetchTaskItemAsset {
            task,
            item_id: item,
            asset_id: asset,
            asset_type: if script {
                AssetType::ScriptText
            } else {
                AssetType::Notecard
            },
        })
        .await?;
    let outcome = session
        .wait_for(TRANSFER_TIMEOUT, |event| match event {
            Event::TaskItemAssetReceived {
                item: received,
                data,
                ..
            } if *received == item => Some(Ok(data.clone())),
            Event::TransferFailed { status, .. } => Some(Err(format!("refused: {status:?}"))),
            _ => None,
        })
        .await;
    match outcome {
        Ok(read) => Ok(read),
        Err(TestFailure::Timeout(_)) => Ok(Err("no answer".to_owned())),
        Err(other) => Err(other),
    }
}

/// What A's arrival streamed, read right after login.
struct Scene {
    /// The objects A saw arrive.
    seen: HashSet<sl_client_tokio::ScopedObjectId>,
    /// Where a cube is placed.
    anchor: Option<sl_client_tokio::Vector>,
}

/// Lets both avatars' arrivals settle; what A's streamed.
async fn settle_both(ctx: &mut TestContext) -> Result<Scene, TestFailure> {
    let grid = ctx.grid();
    let build_position = ctx.build_position();
    let pace = Pace::of(grid);
    let (primary, secondary) = ctx.primary_and_secondary_or_fail()?;
    primary.wait_for_region(REGION_TIMEOUT).await?;
    let (seen, anchor) = settle_scene(
        primary,
        grid,
        build_position.clone(),
        SETTLE_WINDOW,
        pace.settle_idle,
    )
    .await?;
    secondary.wait_for_region(REGION_TIMEOUT).await?;
    let _theirs = settle_scene(
        secondary,
        grid,
        build_position,
        SETTLE_WINDOW,
        pace.settle_idle,
    )
    .await?;
    Ok(Scene { seen, anchor })
}

/// The two avatars and the prim they both save into.
#[expect(
    clippy::too_many_lines,
    reason = "one linear flow: the setting up, then five saves each followed by its record"
)]
async fn shared_prim(
    ctx: &mut TestContext,
    folders: Folders,
    scene: Scene,
    residue: &mut Residue,
    metrics: &mut Metrics,
) -> Result<(), TestFailure> {
    let pace = Pace::of(ctx.grid());

    metrics.set("friend_rights", befriend(ctx).await?);

    let (primary, secondary) = ctx.primary_and_secondary_or_fail()?;
    let owner = primary.require_agent_id()?;
    let Scene { seen, anchor } = scene;
    let anchor = anchor.ok_or_else(|| {
        TestFailure::Assertion("the arrival streamed nothing to place a cube against".to_owned())
    })?;
    let mut run = Run {
        folders,
        owner,
        pace,
        position: sl_client_tokio::Vector {
            x: anchor.x,
            y: anchor.y,
            z: anchor.z + REZ_LIFT_M,
        },
        seen,
    };

    // The notecard A drops, saved once so it has a body.
    let mut note = create_item(
        primary,
        residue,
        &folders,
        AssetType::Notecard,
        InventoryType::Notecard,
        PRIM_NOTE,
    )
    .await?;
    primary
        .send(Command::UpdateInventoryAsset {
            location: AssetUpdateLocation::AgentInventory {
                item_id: note.item_id,
            },
            asset_type: UpdatableAssetType::Notecard,
            data: notecard_bytes("sl-conformance asset-save, dropped\n"),
        })
        .await?;
    note.asset_id = primary
        .wait_for(SAVE_TIMEOUT, |event| match event {
            Event::AssetUploaded { new_asset, .. } => Some(Ok(*new_asset)),
            Event::AssetUploadFailed { reason } => Some(Err(reason.clone())),
            _ => None,
        })
        .await?
        .map_err(|reason| {
            TestFailure::Assertion(format!("the dropped notecard was not saved: {reason}"))
        })?;

    let cube = rez_cube(primary, &mut run, residue, 0).await?;
    let task = cube.full_id;
    primary
        .send(Command::UpdateTaskInventory {
            target: cube.scoped_id(),
            key: TaskInventoryKey::Item,
            item: Box::new(drop_item(&note, task)?),
        })
        .await?;
    primary
        .send(Command::RezScript {
            target: cube.scoped_id(),
            params: Box::new(RezScriptParams {
                group_id: None,
                enabled: true,
                item: RestoreItem::new_script(owner, task, PRIM_SCRIPT, Uuid::new_v4()),
            }),
        })
        .await?;
    let _settled = hear(primary, task, cube.local_id, WINDOW, |_heard| false).await?;
    let held = listing(primary, cube.scoped_id(), task).await?;
    let find = |name: &str| {
        held.items
            .iter()
            .find(|item| item.name == name)
            .map(|item| item.item_id)
            .ok_or_else(|| TestFailure::Assertion(format!("the cube holds no {name}")))
    };
    let note_item = find(PRIM_NOTE)?;
    let script_item = find(PRIM_SCRIPT)?;

    // Both hold the cube selected, as two open editors would.
    let theirs = find_object(secondary, task).await?;
    primary
        .send(Command::RequestObjectProperties {
            local_ids: vec![cube.scoped_id()],
        })
        .await?;
    secondary
        .send(Command::RequestObjectProperties {
            local_ids: vec![theirs],
        })
        .await?;
    let local_id = cube.local_id;
    let _drained = hear(primary, task, local_id, DRAIN, |_heard| false).await?;
    let _drained = hear(secondary, task, theirs.id, DRAIN, |_heard| false).await?;
    let mut prim = Prim {
        cube,
        theirs,
        serial: held.serial,
    };

    // The notecard: A, then B, then both at once.
    let a_note = notecard_bytes("saved by A\n");
    let b_note = notecard_bytes("saved by B\n");
    send_save(ctx, Who::A, &prim, note_item, false, a_note.clone()).await?;
    after_save(
        ctx,
        metrics,
        &mut prim,
        "note_by_a",
        &[Who::A],
        note_item,
        false,
        &[("A", &a_note)],
    )
    .await?;
    send_save(ctx, Who::B, &prim, note_item, false, b_note.clone()).await?;
    after_save(
        ctx,
        metrics,
        &mut prim,
        "note_by_b",
        &[Who::B],
        note_item,
        false,
        &[("B", &b_note), ("A", &a_note)],
    )
    .await?;
    let a_race = notecard_bytes("raced by A\n");
    let b_race = notecard_bytes("raced by B\n");
    send_save(ctx, Who::A, &prim, note_item, false, a_race.clone()).await?;
    send_save(ctx, Who::B, &prim, note_item, false, b_race.clone()).await?;
    after_save(
        ctx,
        metrics,
        &mut prim,
        "note_race",
        &[Who::A, Who::B],
        note_item,
        false,
        &[("A", &a_race), ("B", &b_race)],
    )
    .await?;

    // The script: A, then B.
    let a_script = started_script("A");
    let b_script = started_script("B");
    send_save(ctx, Who::A, &prim, script_item, true, a_script.clone()).await?;
    after_save(
        ctx,
        metrics,
        &mut prim,
        "script_by_a",
        &[Who::A],
        script_item,
        true,
        &[("A", &a_script)],
    )
    .await?;
    send_save(ctx, Who::B, &prim, script_item, true, b_script.clone()).await?;
    after_save(
        ctx,
        metrics,
        &mut prim,
        "script_by_b",
        &[Who::B],
        script_item,
        true,
        &[("B", &b_script), ("A", &a_script)],
    )
    .await?;

    let (primary, secondary) = ctx.primary_and_secondary_or_fail()?;
    primary
        .send(Command::DeselectObjects {
            local_ids: vec![prim.cube.scoped_id()],
        })
        .await?;
    secondary
        .send(Command::DeselectObjects {
            local_ids: vec![prim.theirs],
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{describe, started_script, whose};
    use pretty_assertions::assert_eq;

    /// A body is described by the shape of how it differs from what was
    /// written.
    #[test]
    fn a_body_is_described_by_its_difference() {
        assert_eq!(describe(b"abc", b"abc"), "the bytes written");
        assert_eq!(describe(b"", b"abc"), "empty");
        assert_eq!(
            describe(b"version 1\nowner_id 1\n", b"version 1\nowner_id 2\n"),
            "text, 1 line(s) gone and 1 new: owner_id"
        );
        assert_eq!(
            describe(br#"{"a": 1, "b": 2}"#, br#"{"b":2,"a":1}"#),
            "the same JSON written again, 16 bytes for 13"
        );
        assert_eq!(
            describe(br#"{"a":1,"b":3}"#, br#"{"a":1,"b":2}"#),
            "other JSON: /b"
        );
        assert_eq!(describe(&[0, 1, 2], &[0xff, 0xfe]), "3 bytes for 2");
    }

    /// A read-back names whose body it is.
    #[test]
    fn a_read_back_names_its_writer() {
        let a = started_script("A");
        let b = started_script("B");
        assert_eq!(whose(Some(&b), &[("A", &a), ("B", &b)]), "B's, whole");
        assert_eq!(whose(None, &[("A", &a)]), "not read");
    }

    /// The script the prim runs compiles.
    #[test]
    fn the_started_script_compiles() -> Result<(), String> {
        let source = String::from_utf8(started_script("A")).map_err(|error| error.to_string())?;
        sl_lsl_runtime::compile(&source)
            .map(|_program| ())
            .map_err(|errors| format!("the script does not compile: {errors:?}\n{source}"))
    }
}
