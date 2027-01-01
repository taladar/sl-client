//! End-to-end tests for what two residents see of each other
//! ([[test-e2e-sweep-two-avatars]]).
//!
//! Two stage viewers share one fake-grid region: each sees the other's
//! avatar, and IMs, typing, offers and bakes are relayed between them. A
//! resident who never needs a viewer of their own is played by the grid: a
//! friend account that never logs in, a catalogue NPC, or a message the test
//! sends through the viewer's own session. Tests marked (live) still need a
//! real grid (`SL_E2E_GRID=opensim|aditi`) and skip here, each naming the
//! fake-grid task that lifts it:
//!
//! - a friend's edit-objects right asks before it is granted, Cancel sends
//!   nothing, and every toggle — and a right the friend grants — reaches the
//!   other side;
//! - an Unavailable reply is sent again once its conversation is closed, and
//!   a contact set's own reply is the one a member hears;
//! - the own typing is told to the grid, and another resident's typing shows;
//! - a resident who spoke nearby and one who sent an IM are listed in the
//!   Recent tab, the most recent first, and a double-click IMs them;
//! - the radar's row menu tracks, teleports to, offers friendship to, blocks
//!   and derenders a resident (with what they wear); its sort survives a
//!   relog; an arrival raises a toast and a sound; a neighbour region's
//!   resident is drawn as an approximate position;
//! - the estate's owner freezes and kicks a resident from the radar's row
//!   menu, each once its dialog is answered;
//! - the minimap draws a resident and a tracking beacon in different colours;
//! - an About Land window left open follows the owner's rename;
//! - the viewer's own bake reaches the grid, and (OpenSim) the other viewer;
//!   an outfit change uploads only the bakes it changes, the region's cache
//!   naming the rest;
//! - a teleport offer shows its destination's rating where the grid states
//!   one, and each answer to an offer or a request reaches the grid as that
//!   grid expects it;
//! - two residents befriend each other with a message and trade rights
//!   (live);
//! - a teleport offer is declined without a word to the offerer, and a second
//!   one is taken;
//! - two editors of one prim: what the loser is told (live);
//! - the world map knows the region it is opened in, draws its tiles and
//!   counts the other resident there, and its search finds the region as
//!   each grid matches names;
//! - the region states back the complexity the viewer reports, in the radar's
//!   Reported column and on the name tag, and on Second Life states the other
//!   resident's;
//! - a block is kept by the grid across a relog and the radar unblocks it
//!   (live);
//! - a profile shows its avatar online with its groups (live);
//! - a group tab draws a line recalled from the viewer's transcript, one
//!   fetched from the grid's history and a live one each in its own colour;
//!   a third viewer keeps the group session populated (live);
//! - a group notice posted from the group profile reaches the other member's
//!   card and both notice lists, and is read back from the grid;
//! - a click on a window — a radar row, its menu, a conversation's tab and
//!   field, a close button — never touches the world object behind it.

#[cfg(test)]
pub(crate) mod test {
    use core::time::Duration;
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::time::Instant;

    use pretty_assertions::assert_eq;
    use serde_json::json;
    use sl_automation_proto::{
        ConversationRef, HeldModifiers, Locator, LogStream, NodeValue, NodeVisibility, Probe, Role,
    };
    use sl_e2e::{BodyError, FIRST_NAME, Grid, Need, Stage, StageBuilder};
    use sl_fake_grid::fixtures::scenarios;
    use sl_fake_grid::scenario::{STOCK_PARCEL_LOCAL_ID, STOCK_PARCEL_NAME};
    use sl_fake_grid::{
        AccountConfig, AvatarIdentity, GroupConfig, ImitatedGrid, NpcFixture, RegionConfig,
    };
    use sl_proto::{
        AgentKey, ChatSource, ChatType, CoarseLocation, FreezeAction, FriendKey, FriendRights,
        GroupKey, ImDialog, InstantMessage, OwnerKey, RegionCoordinates, RegionLocalObjectId,
        ServerEvent, UserRightsEntry, Uuid, Vector,
    };
    use sl_viewer_driver::{UiLocator, Viewer};
    use tokio::sync::broadcast;

    use crate::objects::test as objects;
    use crate::sit::test as sit;

    /// A failed stage, or a test that could not set one up.
    type TestError = Box<dyn core::error::Error>;

    /// The viewer binary cargo built for this test.
    const VIEWER: &str = env!("CARGO_BIN_EXE_sl-client-bevy-viewer");

    /// How long something the grid has to answer may take.
    const WAIT: Duration = Duration::from_secs(60);

    /// A stage for `name` with the viewers `labels`.
    fn stage(name: &str, labels: &[&str]) -> StageBuilder {
        labels.iter().fold(
            StageBuilder::new(name).viewer_binary(VIEWER),
            |builder, label| builder.viewer(*label),
        )
    }

    /// The catalogue scene as the home region: the one with the NPCs.
    fn catalogue() -> Result<RegionConfig, TestError> {
        let scenario =
            scenarios::scenario("catalogue").ok_or("the catalogue scenario is not registered")?;
        Ok(scenario.dress(RegionConfig::default()))
    }

    /// Wait until the grid's session reports an event `wanted` accepts: the
    /// viewer's `what` reaching the grid. The event itself, for a closer look.
    pub(crate) async fn grid_hears(
        heard: &mut broadcast::Receiver<ServerEvent>,
        what: &str,
        wanted: impl Fn(&ServerEvent) -> bool + Send + Sync,
    ) -> Result<ServerEvent, BodyError> {
        let seen = tokio::time::timeout(WAIT, async {
            loop {
                match heard.recv().await {
                    Ok(event) if wanted(&event) => return Ok(event),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(error) => return Err(error),
                }
            }
        })
        .await;
        match seen {
            Ok(Ok(event)) => Ok(event),
            Ok(Err(error)) => Err(format!("the grid's event stream: {error}").into()),
            Err(_elapsed) => Err(format!("the grid never heard the {what}").into()),
        }
    }

    /// How many entries of `kind` the viewer's `stream` log holds.
    async fn logged(viewer: &Viewer, stream: LogStream, kind: &str) -> Result<usize, BodyError> {
        Ok(viewer
            .events_from_start()
            .read(&[stream])
            .await?
            .iter()
            .filter(|entry| entry.kind == kind)
            .count())
    }

    /// The `First Last` name of the stage account `last`.
    fn account(last: &str) -> String {
        format!("{FIRST_NAME} {last}")
    }

    /// The agent id of the stage account `last`.
    fn account_id(stage: &Stage, last: &str) -> Result<AgentKey, BodyError> {
        Ok(stage
            .grid()?
            .account_agent_id(FIRST_NAME, last)
            .ok_or_else(|| format!("no account {last}"))?)
    }

    /// The Conversations window, opened on its People tab's `tab`.
    async fn people_tab(viewer: &Viewer, tab: &str) -> Result<UiLocator, BodyError> {
        let window = viewer.open_floater("conversations").await?;
        let _people = window
            .get(Locator::role(Role::Tab).name_key("people-tab"))
            .click()
            .await?;
        let _tab = window
            .get(Locator::role(Role::Tab).name_key(tab))
            .click()
            .await?;
        Ok(window)
    }

    /// Send viewer `label` `im` from the grid.
    pub(crate) async fn deliver(
        stage: &Stage,
        label: &str,
        im: &InstantMessage,
    ) -> Result<(), BodyError> {
        let agent = stage.agent(label).await?;
        let now = agent.now();
        agent
            .with_sim(|sim| sim.send_instant_message(im, now))
            .await
            .map_err(|error| format!("delivering the IM: {error}"))?;
        Ok(())
    }

    /// A typed IM from `from` (called `from_name`) to viewer `label`.
    pub(crate) fn im_from(
        stage: &Stage,
        label: &str,
        from: AgentKey,
        from_name: &str,
        message: &str,
    ) -> Result<InstantMessage, BodyError> {
        let to = stage.agent_id(label)?;
        Ok(InstantMessage {
            from_agent_id: from,
            from_agent_name: from_name.to_owned(),
            to_agent_id: to,
            dialog: ImDialog::Message,
            from_group: false,
            region_id: None,
            position: RegionCoordinates::new(128.0, 128.0, 25.0),
            offline: false,
            timestamp: None,
            id: Uuid::from_u128(to.uuid().as_u128() ^ from.uuid().as_u128()),
            parent_estate_id: 1,
            message: message.to_owned(),
            binary_bucket: Vec::new(),
        })
    }

    /// The viewer's do-not-disturb reply to `to`, as the grid heard it.
    pub(crate) fn busy_reply_to(event: &ServerEvent, to: AgentKey) -> Option<String> {
        match event {
            ServerEvent::InstantMessage(im)
                if im.to_agent_id == to && im.dialog == ImDialog::DoNotDisturbAutoResponse =>
            {
                Some(im.message.clone())
            }
            _ => None,
        }
    }

    // ---- An object's inventory offer -----------------------------------------

    /// The template an inventory offer's card reports as.
    const INVENTORY_OFFER: &str = "UserGiveItem";

    /// An object's offer of a notecard to viewer `label`, as both grids send
    /// one (`book/src/gridspec/inventory.md` § Giving): from the object's
    /// owner, under the object's name, with the asset type alone in the
    /// bucket — nothing is in the recipient's inventory to name yet.
    fn object_offer(stage: &Stage, label: &str, id: Uuid) -> Result<InstantMessage, BodyError> {
        let owner = AgentKey::from(Uuid::from_u128(STRANGER));
        Ok(InstantMessage {
            dialog: ImDialog::TaskInventoryOffered,
            id,
            binary_bucket: vec![7],
            ..im_from(stage, label, owner, "Gift Box", "'A Notecard'")?
        })
    }

    /// **An object's offer**: its card shows, and Accept and Decline reach
    /// the grid as the task dialogs the reference answers an object with
    /// (`IM_TASK_INVENTORY_ACCEPTED` / `_DECLINED`), naming the offer's id.
    /// The client used to read an offer only with an id in its bucket, so an
    /// object's raised no card at all.
    #[sl_e2e::stage_test]
    fn an_objects_offer_raises_a_card_and_is_answered_as_an_objects() -> Result<(), TestError> {
        stage("object_offer_card", &["Alpha"])
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let owner = AgentKey::from(Uuid::from_u128(STRANGER));
                let mut heard = stage.agent("Alpha").await?.events();
                for (id, button, dialog) in [
                    (
                        Uuid::from_u128(0x0bec_7001),
                        "Accept",
                        ImDialog::TaskInventoryAccepted,
                    ),
                    (
                        Uuid::from_u128(0x0bec_7002),
                        "Decline",
                        ImDialog::TaskInventoryDeclined,
                    ),
                ] {
                    deliver(stage, "Alpha", &object_offer(stage, "Alpha", id)?).await?;
                    let _shown = alpha
                        .expect_notification()
                        .timeout(WAIT)
                        .to_show(INVENTORY_OFFER)
                        .await?;
                    answer_offer(alpha, button).await?;
                    let _answered =
                        grid_hears(&mut heard, "answer to the object's offer", |event| {
                            matches!(event, ServerEvent::InstantMessage(im)
                            if im.dialog == dialog && im.to_agent_id == owner && im.id == id)
                        })
                        .await?;
                }
                Ok(())
            })?;
        Ok(())
    }

    // ---- Teleport offers and requests --------------------------------------

    /// The template a teleport offer's card reports as.
    pub(crate) const TELEPORT_OFFER: &str = "TeleportOffered";

    /// The template a teleport request's card reports as.
    const TELEPORT_REQUEST: &str = "TeleportRequest";

    /// How the offer card's line about its destination's rating begins. (The
    /// rating itself follows inside the isolation marks a translated
    /// placeable is wrapped in, so the two are matched apart.)
    const RATING_LINE: &str = "Destination rating:";

    /// A teleport offer or request from the stranger to viewer `label`, with
    /// the lure id and binary bucket a grid would give it.
    pub(crate) fn lure_from_stranger(
        stage: &Stage,
        label: &str,
        dialog: ImDialog,
        id: Uuid,
        bucket: &[u8],
    ) -> Result<InstantMessage, BodyError> {
        let stranger = AgentKey::from(Uuid::from_u128(STRANGER));
        Ok(InstantMessage {
            dialog,
            id,
            binary_bucket: bucket.to_vec(),
            ..im_from(stage, label, stranger, STRANGER_NAME, "Join me")?
        })
    }

    /// The one offer card on screen.
    pub(crate) fn offer_card(viewer: &Viewer) -> UiLocator {
        viewer.ui().test_id("offer-invite-card")
    }

    /// Press `button` of the one offer card on screen and wait for it to go.
    pub(crate) async fn answer_offer(viewer: &Viewer, button: &str) -> Result<(), BodyError> {
        let card = offer_card(viewer);
        let _pressed = card
            .test_id(&format!("offer-invite-action:{button}"))
            .click()
            .await?;
        let _gone = viewer.expect(&card).timeout(WAIT).to_be_detached().await?;
        Ok(())
    }

    /// **Teleport offers and requests**, as each grid words them
    /// (`book/src/gridspec/teleport.md`). A Second Life offer carries an opaque
    /// lure id and names its destination's rating in the binary bucket, which
    /// the card shows; an OpenSim offer's id is the place and its bucket is
    /// empty, and the card says nothing of a rating. Either way Decline sends
    /// the `IM_LURE_DECLINED` naming the lure and Teleport sends the
    /// `TeleportLureRequest` for it. A teleport *request* raises a card of its
    /// own, whose Decline sends nothing — there is no message for it — and
    /// whose Offer Teleport answers with a `StartLure` to the requester.
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn a_teleport_offer_shows_its_rating_and_every_answer_reaches_the_grid(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("lure_cards", flavour);
        stage(name, &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let stranger = AgentKey::from(Uuid::from_u128(STRANGER));
                let home = stage
                    .grid()?
                    .region_handle(&RegionConfig::default().name)
                    .ok_or("the stage has no home region")?;
                // The offer as each grid sends it.
                let (lure, bucket): (Uuid, &[u8]) = match flavour {
                    ImitatedGrid::SecondLife => (
                        Uuid::from_u128(0x3b6b_7c62_8f8f_4e34_9c1a_79c2_e2ba_0fd1),
                        b"256000|256000|128|128|25|-1|0|-0|M \0",
                    ),
                    ImitatedGrid::OpenSim => (
                        sl_proto::FakeParcelId {
                            region_handle: home,
                            x: 100,
                            y: 100,
                            z: 30,
                        }
                        .to_uuid(),
                        b"",
                    ),
                };
                let mut heard = stage.agent("Alpha").await?.events();

                // An offer, declined.
                deliver(
                    stage,
                    "Alpha",
                    &lure_from_stranger(stage, "Alpha", ImDialog::LureUser, lure, bucket)?,
                )
                .await?;
                let _shown = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show(TELEPORT_OFFER)
                    .await?;
                let rating =
                    offer_card(alpha).get(Locator::role(Role::Text).name_containing(RATING_LINE));
                match flavour {
                    ImitatedGrid::SecondLife => {
                        let _rated = alpha
                            .expect(&rating)
                            .timeout(WAIT)
                            .to_contain_text("Moderate")
                            .await?;
                    }
                    ImitatedGrid::OpenSim => assert_eq!(
                        rating.count().await?,
                        0,
                        "an offer that states no rating shows none"
                    ),
                }
                answer_offer(alpha, "Decline").await?;
                let _declined = grid_hears(&mut heard, "lure decline", |event| {
                    matches!(event, ServerEvent::InstantMessage(im)
                            if im.dialog == ImDialog::LureDeclined
                                && im.to_agent_id == stranger
                                && im.id == lure)
                })
                .await?;

                // A request: Decline is silent, Offer Teleport is an offer.
                let request = lure_from_stranger(
                    stage,
                    "Alpha",
                    ImDialog::TeleportRequest,
                    Uuid::nil(),
                    b"",
                )?;
                deliver(stage, "Alpha", &request).await?;
                let _asked = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show(TELEPORT_REQUEST)
                    .await?;
                let sent_before = logged(alpha, LogStream::Command, "OfferTeleport").await?;
                answer_offer(alpha, "Decline").await?;
                assert_eq!(
                    logged(alpha, LogStream::Command, "OfferTeleport").await?,
                    sent_before,
                    "declining a teleport request sends nothing"
                );
                deliver(stage, "Alpha", &request).await?;
                let _asked_again = alpha
                    .expect(&offer_card(alpha))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                answer_offer(alpha, "Accept").await?;
                let _offered = grid_hears(&mut heard, "answering offer", |event| {
                    matches!(event, ServerEvent::LureOffered { targets, .. }
                            if targets.as_slice() == [stranger])
                })
                .await?;

                // An offer, accepted: the lure it named is the one asked
                // for. (Last: a Second-Life-flavoured grid holds no such
                // lure and answers with nothing, as aditi does.)
                deliver(
                    stage,
                    "Alpha",
                    &lure_from_stranger(stage, "Alpha", ImDialog::LureUser, lure, bucket)?,
                )
                .await?;
                let _offered_again = alpha
                    .expect(&offer_card(alpha))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                answer_offer(alpha, "Accept").await?;
                let _accepted = grid_hears(&mut heard, "lure acceptance", |event| {
                    matches!(event, ServerEvent::TeleportViaLure { lure_id, .. }
                            if lure_id.get() == lure)
                })
                .await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Friendship rights -------------------------------------------------

    /// The friend the rights test toggles.
    const FRIEND: &str = "Rights";

    /// A rights checkbox of the friend `last`'s row in `window`, by its key.
    fn right(window: &UiLocator, last: &str, key: &str) -> UiLocator {
        window
            .get(Locator::role(Role::ListItem).name_containing(account(last)))
            .get(Locator::role(Role::Checkbox).name_key(key))
    }

    /// A button of the edit-rights confirmation, by its caption's key.
    fn confirm_button(viewer: &Viewer, key: &str) -> UiLocator {
        viewer
            .ui()
            .locator(Locator::role(Role::Button).name_key(key))
    }

    /// Whether `event` grants `friend` exactly `rights`.
    fn grants(event: &ServerEvent, friend: AgentKey, rights: i32) -> bool {
        matches!(event, ServerEvent::UserRightsGranted { rights: entries }
            if entries.iter().any(|entry| entry.agent.uuid() == friend.uuid()
                && entry.rights.0 == rights))
    }

    /// **Friendship rights**: ticking a friend's edit-my-objects box asks
    /// first — Cancel sends nothing and leaves it empty, Grant sends the
    /// grant; the map box and the edit box are taken back without asking;
    /// and a right the friend grants ticks the read-only "You can" box,
    /// which cannot be clicked.
    #[sl_e2e::stage_test]
    fn granting_edit_rights_asks_first_and_every_toggle_reaches_the_grid() -> Result<(), TestError>
    {
        stage("friend_rights", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| {
                grid.account(AccountConfig::new(FIRST_NAME, FRIEND, "password"))
                    .friends((FIRST_NAME, "Alpha"), (FIRST_NAME, FRIEND))
            })
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let friend = account_id(stage, FRIEND)?;
                let mut heard = stage.agent("Alpha").await?.events();
                let window = people_tab(alpha, "people-friends-tab").await?;
                let edit = right(&window, FRIEND, "people-right-granted-edit");
                let map = right(&window, FRIEND, "people-right-granted-map");
                let _empty = alpha.expect(&edit).timeout(WAIT).to_be_unchecked().await?;
                let _shown = alpha.expect(&map).to_be_checked().await?;

                let _asked = edit.click().await?;
                let prompt = alpha.ui().test_id("people-grant-confirm-text");
                let _prompt = alpha
                    .expect(&prompt)
                    .to_contain_text(&account(FRIEND))
                    .await?;
                let _cancel = confirm_button(alpha, "people-grant-confirm-no")
                    .click()
                    .await?;
                let _gone = alpha.expect(&prompt).to_be_hidden().await?;
                let _still_empty = alpha.expect(&edit).to_be_unchecked().await?;
                assert_eq!(
                    logged(alpha, LogStream::Command, "GrantUserRights").await?,
                    0,
                    "Cancel sent a grant"
                );

                let _asked_again = edit.click().await?;
                let _grant = confirm_button(alpha, "people-grant-confirm-yes")
                    .click()
                    .await?;
                let all = FriendRights::CAN_SEE_ONLINE
                    | FriendRights::CAN_SEE_ON_MAP
                    | FriendRights::CAN_MODIFY_OBJECTS;
                let _granted =
                    grid_hears(&mut heard, "edit grant", |event| grants(event, friend, all))
                        .await?;
                let _ticked = alpha.expect(&edit).to_be_checked().await?;

                // Taking a right back needs no confirmation.
                let _unmapped = map.click().await?;
                let _map_off = grid_hears(&mut heard, "map revoke", |event| {
                    grants(
                        event,
                        friend,
                        FriendRights::CAN_SEE_ONLINE | FriendRights::CAN_MODIFY_OBJECTS,
                    )
                })
                .await?;
                let _revoked = edit.click().await?;
                let _edit_off = grid_hears(&mut heard, "edit revoke", |event| {
                    grants(event, friend, FriendRights::CAN_SEE_ONLINE)
                })
                .await?;
                let _empty_again = alpha.expect(&edit).to_be_unchecked().await?;
                assert!(
                    !alpha
                        .ui()
                        .test_id("people-grant-confirm-text")
                        .is_visible()
                        .await?,
                    "a revoke asked for a confirmation"
                );

                // The friend lets Alpha edit their objects.
                let received = right(&window, FRIEND, "people-right-received-edit");
                let _not_yet = alpha.expect(&received).to_be_unchecked().await?;
                let agent = stage.agent("Alpha").await?;
                let now = agent.now();
                let entry = UserRightsEntry {
                    agent: FriendKey::from(stage.agent_id("Alpha")?.uuid()),
                    rights: FriendRights(all),
                };
                agent
                    .with_sim(|sim| sim.send_change_user_rights(friend, &[entry], now))
                    .await
                    .map_err(|error| format!("pushing the friend's grant: {error}"))?;
                let _received = alpha
                    .expect(&received)
                    .timeout(WAIT)
                    .to_be_checked()
                    .await?;
                let _read_only = alpha.expect(&received).to_be_disabled().await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Busy replies ------------------------------------------------------

    /// The Comm menu's path to the Unavailable (do-not-disturb) mode.
    const UNAVAILABLE: [&str; 3] = [
        "menu-bar-comm",
        "menu-bar-online-status",
        "menu-bar-unavailable",
    ];

    /// The resident who IMs: nobody the grid knows.
    pub(crate) const STRANGER: u128 = 0x5752_0000_0000_0000_0000_0000_0000_0001;

    /// The stranger's name, as an IM carries it.
    pub(crate) const STRANGER_NAME: &str = "Stranger Resident";

    /// The friend filed in the contact set.
    const MEMBER: &str = "Member";

    /// The contact set the busy-reply test makes.
    const SET: &str = "Close Friends";

    /// The set's own Unavailable reply.
    const SET_REPLY: &str = "Busy, but not for you for long.";

    /// The stranger's conversation in the conversations probe.
    fn stranger_conversation() -> serde_json::Value {
        json!({ "kind": "direct", "id": Uuid::from_u128(STRANGER) })
    }

    /// **Busy replies**: while Unavailable, a stranger's IM is answered once;
    /// once the conversation is closed the next IM is answered again; and a
    /// friend filed in a contact set with its own reply hears that reply, not
    /// the general one.
    #[sl_e2e::stage_test]
    fn an_unavailable_reply_rearms_on_close_and_a_set_answers_with_its_own() -> Result<(), TestError>
    {
        stage("busy_replies", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| {
                grid.account(AccountConfig::new(FIRST_NAME, MEMBER, "password"))
                    .friends((FIRST_NAME, "Alpha"), (FIRST_NAME, MEMBER))
            })
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let stranger = AgentKey::from(Uuid::from_u128(STRANGER));
                let _on = alpha.menu_path(&UNAVAILABLE).await?;
                let mut heard = stage.agent("Alpha").await?.events();

                deliver(
                    stage,
                    "Alpha",
                    &im_from(stage, "Alpha", stranger, STRANGER_NAME, "Hello?")?,
                )
                .await?;
                let reply = grid_hears(&mut heard, "first busy reply", |event| {
                    busy_reply_to(event, stranger).is_some()
                })
                .await?;
                let general = busy_reply_to(&reply, stranger).unwrap_or_default();

                // The conversation is open now; close it, and the next IM is
                // a new conversation, answered again.
                let window = alpha.open_floater("conversations").await?;
                let tab = window.get(Locator::role(Role::Tab).name_containing(STRANGER_NAME));
                let _shown = tab.click().await?;
                let _closed = window
                    .get(Locator::role(Role::Button).name_key("conversations-pane-close-name"))
                    .click()
                    .await?;
                let _gone = alpha.expect(&tab).to_be_detached().await?;
                let replies_before = logged(alpha, LogStream::Command, "AutoResponse").await?;
                deliver(
                    stage,
                    "Alpha",
                    &im_from(stage, "Alpha", stranger, STRANGER_NAME, "Still there?")?,
                )
                .await?;
                let _again = grid_hears(&mut heard, "busy reply after the close", |event| {
                    busy_reply_to(event, stranger).is_some()
                })
                .await?;
                let _arrived = alpha
                    .expect_state(Probe::Conversations)
                    .timeout(WAIT)
                    .to_include(json!([{
                        "conversation": stranger_conversation(),
                        "lines": [{ "text": "Still there?" }],
                    }]))
                    .await?;
                assert_eq!(
                    logged(alpha, LogStream::Command, "AutoResponse").await?,
                    replies_before
                        .checked_add(1)
                        .ok_or("the reply count overflows")?,
                    "the closed conversation's next IM is answered once"
                );

                // A contact set with its own reply.
                let sets = people_tab(alpha, "people-contact-sets-tab").await?;
                let _asked = sets.button_key("contact-sets-action-new").click().await?;
                let _named = alpha.ui().test_id("toast-input:field").fill(SET).await?;
                let _created = alpha.ui().test_id("toast-button:Create").click().await?;
                file_friend(alpha, stage, MEMBER).await?;
                let sets = people_tab(alpha, "people-contact-sets-tab").await?;
                let chooser = sets.test_id("contact-sets-chooser:combo");
                let _picked = chooser
                    .select_option(Locator::role(Role::ListItem).named(SET))
                    .await?;
                let _configure = sets
                    .button_key("contact-sets-action-configure")
                    .click()
                    .await?;
                let config = alpha.ui().window("contact-set-config");
                config
                    .get(Locator::role(Role::Checkbox).name_key("contact-set-config-reply-busy"))
                    .check()
                    .await?;
                let _typed = config
                    .test_id("contact-set-config-reply-busy-field:field")
                    .fill(SET_REPLY)
                    .await?;
                // The reply commits when the field loses the focus.
                alpha.press("Tab").await?;

                let member = account_id(stage, MEMBER)?;
                deliver(
                    stage,
                    "Alpha",
                    &im_from(stage, "Alpha", member, &account(MEMBER), "Got a minute?")?,
                )
                .await?;
                let reply = grid_hears(&mut heard, "the set's busy reply", |event| {
                    busy_reply_to(event, member).is_some()
                })
                .await?;
                assert_eq!(
                    busy_reply_to(&reply, member).as_deref(),
                    Some(SET_REPLY),
                    "a set member hears the set's reply (the general one is {general:?})"
                );
                Ok(())
            })?;
        Ok(())
    }

    // ---- Calling-card offers -----------------------------------------------

    /// The template a calling-card offer's card reports as.
    const CALLING_CARD_OFFER: &str = "OfferCallingCard";

    /// The account that offers its calling card: one the grid knows, so its
    /// name resolves, and that never logs in.
    const CARDER: &str = "Carder";

    /// Offer viewer `label` the calling card of `from`, under `transaction`,
    /// from the grid.
    async fn offer_calling_card(
        stage: &Stage,
        label: &str,
        from: AgentKey,
        transaction: sl_proto::TransactionId,
    ) -> Result<(), BodyError> {
        let agent = stage.agent(label).await?;
        let now = agent.now();
        agent
            .with_sim(|sim| sim.send_offer_calling_card(from, transaction, now))
            .await
            .map_err(|error| format!("offering the calling card: {error}"))?;
        Ok(())
    }

    /// **Calling-card offers** (`viewer-calling-card-offer-unanswered`): an
    /// offer raises a card naming its sender once the name resolves; Accept
    /// files the card in a folder and Decline turns it down, each reaching
    /// the grid under the offer's transaction. While Unavailable, an offer
    /// raises no card: it is declined at once and the sender hears the busy
    /// reply, as the reference does.
    #[sl_e2e::stage_test]
    fn a_calling_card_offer_is_asked_about_and_declined_while_unavailable() -> Result<(), TestError>
    {
        stage("calling_card_offers", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| grid.account(AccountConfig::new(FIRST_NAME, CARDER, "password")))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let carder = account_id(stage, CARDER)?;
                let mut heard = stage.agent("Alpha").await?.events();
                let transaction = |n: u128| sl_proto::TransactionId::from(Uuid::from_u128(n));

                // Accepted: filed in a folder of the viewer's inventory.
                offer_calling_card(stage, "Alpha", carder, transaction(0xca_0001)).await?;
                let _shown = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show(CALLING_CARD_OFFER)
                    .await?;
                let lead = offer_card(alpha)
                    .get(Locator::role(Role::Text).name_containing("offering their calling card"));
                let _named = alpha
                    .expect(&lead)
                    .timeout(WAIT)
                    .to_contain_text(CARDER)
                    .await?;
                answer_offer(alpha, "Accept").await?;
                let accepted = grid_hears(&mut heard, "calling-card accept", |event| {
                    matches!(event, ServerEvent::CallingCardAccepted { transaction: t, .. }
                        if *t == transaction(0xca_0001))
                })
                .await?;
                assert!(
                    matches!(accepted, ServerEvent::CallingCardAccepted { folder, .. }
                        if !folder.uuid().is_nil()),
                    "the card is filed in a real folder: {accepted:?}"
                );

                // Declined from the card.
                offer_calling_card(stage, "Alpha", carder, transaction(0xca_0002)).await?;
                let _asked = alpha
                    .expect(&offer_card(alpha))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                answer_offer(alpha, "Decline").await?;
                let _declined = grid_hears(&mut heard, "calling-card decline", |event| {
                    matches!(event, ServerEvent::CallingCardDeclined { transaction: t }
                        if *t == transaction(0xca_0002))
                })
                .await?;

                // Unavailable: declined at once, with the busy reply, and no
                // card.
                let _on = alpha.menu_path(&UNAVAILABLE).await?;
                offer_calling_card(stage, "Alpha", carder, transaction(0xca_0003)).await?;
                let _declined =
                    grid_hears(&mut heard, "calling-card decline while busy", |event| {
                        matches!(event, ServerEvent::CallingCardDeclined { transaction: t }
                        if *t == transaction(0xca_0003))
                    })
                    .await?;
                let _replied = grid_hears(&mut heard, "busy reply to the offerer", |event| {
                    busy_reply_to(event, carder).is_some()
                })
                .await?;
                assert_eq!(
                    offer_card(alpha).count().await?,
                    0,
                    "an offer declined for Do Not Disturb raises no card"
                );
                Ok(())
            })?;
        Ok(())
    }

    // ---- Chat-session invitations ------------------------------------------

    /// The account that invites the viewer into a conference; it never logs in.
    const HOST: &str = "Host";

    /// The conference the host invites the viewer into.
    const CONFERENCE: u128 = 0xC0F5_E55E;

    /// **A text invitation is joined at once**
    /// (`viewer-session-invitation-accepted-at-once`): an ad-hoc conference's
    /// invitation shows the line it carries in the tab it opens, and the
    /// viewer accepts it with no button pressed, so the grid's roster holds it
    /// — as the reference does, and as Second Life needs before it sends the
    /// session's roster and further lines as lines.
    #[sl_e2e::stage_test]
    fn a_conference_invitation_is_joined_without_a_click() -> Result<(), TestError> {
        stage("conference_invitation", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| grid.account(AccountConfig::new(FIRST_NAME, HOST, "password")))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let host = account_id(stage, HOST)?;
                let own = account_id(stage, "Alpha")?;
                let session = sl_proto::ImSessionId::from(Uuid::from_u128(CONFERENCE));
                let agent = stage.agent("Alpha").await?;
                // The grid keeps the conference; the invitation is sent by
                // hand, as the host's first line would bring it.
                let grid = stage.grid()?;
                grid.open_conference(session, "Planning", host, &[own]);
                agent
                    .with_sim(|sim| {
                        sim.enqueue_chatterbox_invitation(&sl_proto::Event::ConferenceInvited {
                            session_id: session.get(),
                            from_agent_id: host,
                            from_name: account(HOST),
                            dialog: ImDialog::SessionConferenceStart,
                            session: sl_proto::ChatSessionKind::Conference { id: session },
                            session_name: "Planning".to_owned(),
                            message: "Join us?".to_owned(),
                            channel: sl_proto::InviteChannel::Text,
                            region_id: Uuid::nil(),
                            position: RegionCoordinates::new(0.0, 0.0, 0.0),
                            parent_estate_id: 1,
                            timestamp: None,
                            binary_bucket: Vec::new(),
                        });
                    })
                    .await;
                let _shown = alpha
                    .expect_state(Probe::Conversations)
                    .timeout(WAIT)
                    .to_include(json!([{
                        "conversation": { "kind": "conference", "id": session.get() },
                        "lines": [{ "text": "Join us?" }],
                    }]))
                    .await?;
                let joined = tokio::time::timeout(WAIT, async {
                    loop {
                        if grid.has_joined_chat_session(session, own) {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                })
                .await;
                assert!(
                    joined.is_ok(),
                    "the grid's roster never held the invited viewer"
                );
                assert_eq!(
                    logged(alpha, LogStream::Command, "AcceptChatInvite").await?,
                    1,
                    "the invitation is accepted once"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// File the friend `last` under the one contact set there is, from their
    /// profile: Friends ▸ the row ▸ Profile ▸ Add to Set… ▸ Add.
    async fn file_friend(viewer: &Viewer, stage: &Stage, last: &str) -> Result<(), BodyError> {
        let window = people_tab(viewer, "people-friends-tab").await?;
        let _row = window
            .get(Locator::role(Role::ListItem).name_containing(account(last)))
            .timeout(WAIT)
            .click()
            .await?;
        let _profile = window.button_key("people-action-profile").click().await?;
        let friend = account_id(stage, last)?;
        let profile = viewer
            .ui()
            .window(&format!("avatar-profile#{}", friend.uuid()));
        let _add = profile
            .button_key("profile-add-to-contact-set")
            .click()
            .await?;
        let _filed = viewer
            .ui()
            .window("add-to-contact-set")
            .button_key("add-to-contact-set-add")
            .click()
            .await?;
        let _closed = profile.test_id("floater-button:close").click().await?;
        Ok(())
    }

    // ---- Typing -----------------------------------------------------------

    /// The catalogue NPC standing nearer the login point, by the name the
    /// viewer shows: "Catalogue Resident"'s display name, which a grid
    /// imitating Second Life makes the first name alone.
    const NEAR_NPC: &str = "Catalogue";

    /// The catalogue NPC sitting farther away ("Seated Resident"), likewise.
    const FAR_NPC: &str = "Seated";

    /// The built-in typing animation (`ANIM_AGENT_TYPE`).
    const TYPE_ANIMATION: Uuid = Uuid::from_u128(0xc541_c47f_e0c0_058b_ad1a_d6ae_3a45_84d9);

    /// Whether `event` is the viewer telling the grid it started typing.
    fn is_typing_start(event: &ServerEvent) -> bool {
        matches!(
            event,
            ServerEvent::Chat {
                chat_type: ChatType::StartTyping,
                ..
            }
        )
    }

    /// Whether `event` is the viewer starting the typing animation.
    fn is_typing_animation(event: &ServerEvent) -> bool {
        matches!(event, ServerEvent::AgentAnimation { animations, .. }
            if animations.iter().any(|(anim_id, start)|
                anim_id.uuid() == TYPE_ANIMATION && *start))
    }

    /// The radar's floater id.
    const RADAR: &str = "radar";

    /// The radar row cell of an avatar's status glyphs: `T` while it types.
    /// The row as a whole will not do, since its name cell may hold a `T` of
    /// its own.
    const STATUS_CELL: &str = "radar:table-cell:2";

    /// The text of `row`'s status cell (with the ellipsis node a clipped
    /// text keeps beside it, which holds no `T`).
    fn status_text(row: &UiLocator) -> UiLocator {
        row.test_id(STATUS_CELL).get(Locator::role(Role::Text))
    }

    /// The radar row of the resident `name`.
    fn radar_row(viewer: &Viewer, name: &str) -> UiLocator {
        viewer
            .ui()
            .window(RADAR)
            .get(Locator::role(Role::ListItem).name_containing(name))
    }

    /// Open the radar, or leave it open: a relogged viewer reopens the
    /// windows it had open, so the World menu's toggle could close it.
    async fn open_radar(viewer: &Viewer) -> Result<(), BodyError> {
        let _shown = viewer.open_floater(RADAR).await?;
        Ok(())
    }

    /// **Typing**: a draft in the chat bar tells the grid the agent is typing
    /// — the indicator and the typing animation — and chirps; clearing it
    /// tells the grid it stopped. A resident the grid says is typing shows a
    /// `T` on the radar and plays the typing animation.
    #[sl_e2e::stage_test]
    fn the_own_typing_reaches_the_grid_and_a_neighbours_shows() -> Result<(), TestError> {
        stage("typing", &["Alpha"])
            .region(catalogue()?)
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let mut heard = stage.agent("Alpha").await?.events();
                let bar = alpha.ui().test_id("nearby-chat-bar").role(Role::Textbox);
                let _typed = bar.fill("half a thought").await?;
                // The animation request goes out first, in the same frame.
                // One deadline for both: a repeated animation event would
                // start each single wait afresh.
                tokio::time::timeout(WAIT, async {
                    let (mut started, mut animated) = (false, false);
                    while !(started && animated) {
                        let event = grid_hears(&mut heard, "typing start and animation", |event| {
                            is_typing_start(event) || is_typing_animation(event)
                        })
                        .await?;
                        started |= is_typing_start(&event);
                        animated |= is_typing_animation(&event);
                    }
                    Ok::<_, BodyError>(())
                })
                .await
                .map_err(|_elapsed| "the grid never heard both the typing start and animation")??;
                assert_eq!(
                    logged(alpha, LogStream::Sound, "typing").await?,
                    1,
                    "the typing chirp, once on the rising edge"
                );
                let _cleared = bar.fill("").await?;
                let _stopped = grid_hears(&mut heard, "typing stop", |event| {
                    matches!(
                        event,
                        ServerEvent::Chat {
                            chat_type: ChatType::StopTyping,
                            ..
                        }
                    )
                })
                .await?;
                alpha.press("Escape").await?;

                // The NPC starts typing.
                open_radar(alpha).await?;
                let row = radar_row(alpha, NEAR_NPC);
                let _listed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                let npc = alpha.world().avatar(NEAR_NPC).node().await?;
                let agent = stage.agent("Alpha").await?;
                let now = agent.now();
                let position = npc.position.unwrap_or_default();
                agent
                    .with_sim(|sim| {
                        sim.send_chat_from_simulator(
                            NEAR_NPC,
                            ChatSource::Agent(AgentKey::from(npc.full_id)),
                            npc.full_id,
                            ChatType::StartTyping,
                            1,
                            Vector {
                                x: position[0],
                                y: position[1],
                                z: position[2],
                            },
                            "",
                            now,
                        )?;
                        sim.send_avatar_animation(
                            AgentKey::from(npc.full_id),
                            &[sl_proto::PlayingAnimation {
                                anim_id: TYPE_ANIMATION,
                                sequence_id: 7,
                                source_id: None,
                            }],
                            now,
                        )
                    })
                    .await
                    .map_err(|error| format!("the NPC's typing: {error}"))?;
                let _typing = alpha
                    .expect(&status_text(&row))
                    .timeout(WAIT)
                    .to_contain_text("T")
                    .await?;
                let npc_id = npc.full_id.to_string();
                let animated = alpha
                    .events_from_start()
                    .read(&[LogStream::Event])
                    .await?
                    .iter()
                    .any(|entry| {
                        entry.kind == "AvatarAnimation"
                            && entry.detail.contains(&npc_id)
                            && entry.detail.contains(&TYPE_ANIMATION.to_string())
                    });
                assert!(animated, "the viewer heard the NPC's typing animation");
                Ok(())
            })?;
        Ok(())
    }

    /// The NPC `npc` says `text` at `chat_type` loudness, as the grid relays a
    /// resident's nearby chat.
    async fn npc_says(
        stage: &Stage,
        npc: &sl_automation_proto::WorldNode,
        chat_type: ChatType,
        text: &str,
    ) -> Result<(), BodyError> {
        let agent = stage.agent("Alpha").await?;
        let now = agent.now();
        let position = npc.position.unwrap_or_default();
        let (id, text) = (npc.full_id, text.to_owned());
        agent
            .with_sim(move |sim| {
                sim.send_chat_from_simulator(
                    NEAR_NPC,
                    ChatSource::Agent(AgentKey::from(id)),
                    id,
                    chat_type,
                    1,
                    Vector {
                        x: position[0],
                        y: position[1],
                        z: position[2],
                    },
                    &text,
                    now,
                )
            })
            .await
            .map_err(|error| format!("the NPC's chat: {error}"))?;
        Ok(())
    }

    /// **Chat bubbles**: with `UseChatBubbles` on, what a resident says shows
    /// in their name tag (a shout with the reference's `shouts: ` prefix, an
    /// emote under their name), and with `UseTypingBubbles` on too, their
    /// typing shows as dots after it; with chat bubbles off the tag is the
    /// plain one again. The frame is kept as an artifact for a look at the
    /// bubble.
    #[sl_e2e::stage_test]
    fn what_a_resident_says_shows_in_their_name_tag() -> Result<(), TestError> {
        stage("chat_bubbles", &["Alpha"])
            .region(catalogue()?)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _chat = alpha.set_setting("UseChatBubbles", json!(true)).await?;
                let _typing = alpha.set_setting("UseTypingBubbles", json!(true)).await?;
                let npc = alpha.world().avatar(NEAR_NPC).timeout(WAIT).node().await?;

                npc_says(stage, &npc, ChatType::Normal, "hello from the bubble").await?;
                npc_says(stage, &npc, ChatType::Shout, "over here").await?;
                npc_says(stage, &npc, ChatType::Normal, "/me waves").await?;
                let tag = tag_with(alpha, NEAR_NPC, "waves").await?;
                let lines: Vec<&str> = tag.lines().collect();
                let said = |line: &str| lines.iter().position(|shown| *shown == line);
                let (Some(hello), Some(shout), Some(_)) = (
                    said("hello from the bubble"),
                    said("shouts: over here"),
                    lines.iter().position(|shown| shown.ends_with(" waves")),
                ) else {
                    return Err(format!("the bubble holds what was said: {tag:?}").into());
                };
                assert!(hello < shout, "oldest first: {tag:?}");

                let agent = stage.agent("Alpha").await?;
                let now = agent.now();
                let id = npc.full_id;
                let position = npc.position.unwrap_or_default();
                agent
                    .with_sim(move |sim| {
                        sim.send_chat_from_simulator(
                            NEAR_NPC,
                            ChatSource::Agent(AgentKey::from(id)),
                            id,
                            ChatType::StartTyping,
                            1,
                            Vector {
                                x: position[0],
                                y: position[1],
                                z: position[2],
                            },
                            "",
                            now,
                        )
                    })
                    .await
                    .map_err(|error| format!("the NPC's typing: {error}"))?;
                let started = Instant::now();
                let typing = loop {
                    let tag = alpha.world().avatar(NEAR_NPC).node().await?.name_tag;
                    let tag = tag.unwrap_or_default();
                    let dots = tag
                        .lines()
                        .last()
                        .is_some_and(|line| !line.is_empty() && line.chars().all(|c| c == '.'));
                    if dots || started.elapsed() >= WAIT {
                        break tag;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                };
                assert!(
                    typing
                        .lines()
                        .last()
                        .is_some_and(|line| line.starts_with('.')),
                    "the typing dots follow what was said: {typing:?}"
                );
                // Frame the NPC, so the frame shows its bubble over it rather
                // than pinned to the screen's edge.
                let _framed = alpha.world().avatar(NEAR_NPC).hover().await?;
                let artifacts = stage.artifacts("Alpha")?.to_path_buf();
                let _shot = alpha
                    .screenshot(&artifacts.join("chat-bubble.png"), None)
                    .await?;

                let _off = alpha.set_setting("UseChatBubbles", json!(false)).await?;
                let _off = alpha.set_setting("UseTypingBubbles", json!(false)).await?;
                let started = Instant::now();
                loop {
                    let tag = alpha.world().avatar(NEAR_NPC).node().await?.name_tag;
                    let tag = tag.unwrap_or_default();
                    if !tag.contains("over here") {
                        break;
                    }
                    if started.elapsed() >= WAIT {
                        return Err(format!("the plain tag came back: {tag:?}").into());
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Ok(())
            })?;
        Ok(())
    }

    /// **Recent People**: a resident speaking in nearby chat and a stranger's
    /// IM each file them in the People pane's Recent tab, the most recent
    /// first, each with how long ago; the own avatar is never listed; and a
    /// double-click on a row opens an IM with them, as the reference's
    /// `onAvatarListDoubleClicked` does.
    #[sl_e2e::stage_test]
    fn who_the_agent_just_dealt_with_is_listed_as_recent() -> Result<(), TestError> {
        stage("recent_people", &["Alpha"])
            .region(catalogue()?)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let npc = alpha.world().avatar(NEAR_NPC).timeout(WAIT).node().await?;
                npc_says(stage, &npc, ChatType::Normal, "remember me").await?;
                let window = people_tab(alpha, "people-recent-tab").await?;
                let row =
                    |name: &str| window.get(Locator::role(Role::ListItem).name_containing(name));
                let _speaker = alpha
                    .expect(&row(NEAR_NPC))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;

                let stranger = AgentKey::from(Uuid::from_u128(STRANGER));
                deliver(
                    stage,
                    "Alpha",
                    &im_from(stage, "Alpha", stranger, STRANGER_NAME, "Hi there")?,
                )
                .await?;
                // The IM opened its conversation; come back to the list.
                let window = people_tab(alpha, "people-recent-tab").await?;
                let _writer = alpha
                    .expect(&row(STRANGER_NAME))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;

                let named: Vec<String> = window
                    .get(Locator::role(Role::ListItem))
                    .nodes()
                    .await?
                    .into_iter()
                    .filter_map(|node| node.name)
                    .filter(|name| !name.trim().is_empty())
                    .collect();
                let [newest, older] = named.as_slice() else {
                    return Err(
                        format!("two residents, no more (not the own avatar): {named:?}").into(),
                    );
                };
                assert!(
                    newest.contains(STRANGER_NAME) && older.contains(NEAR_NPC),
                    "the most recent first: {named:?}"
                );
                // Fluent wraps the count in isolation marks.
                let says_seconds = |name: &String| {
                    name.replace(['\u{2068}', '\u{2069}'], "")
                        .split_whitespace()
                        .any(|word| {
                            word.ends_with('s') && word.trim_end_matches('s').parse::<u64>().is_ok()
                        })
                };
                assert!(
                    named.iter().all(says_seconds),
                    "each row says how many seconds ago: {named:?}"
                );

                let _opened = row(NEAR_NPC).double_click().await?;
                let conversations = alpha.open_floater("conversations").await?;
                let _im = alpha
                    .expect(&conversations.get(Locator::role(Role::Tab).name_containing(NEAR_NPC)))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The viewer's own `AvatarAnimation`s in its event log, oldest first:
    /// whether each lists the typing animation, and its
    /// `PhysicalAvatarEventList` as the log writes it.
    async fn own_typing_statements(
        viewer: &Viewer,
        own: &str,
    ) -> Result<Vec<(bool, String)>, BodyError> {
        let typing = TYPE_ANIMATION.to_string();
        Ok(viewer
            .events_from_start()
            .read(&[LogStream::Event])
            .await?
            .iter()
            .filter(|entry| {
                entry.kind == "AvatarAnimation"
                    && entry
                        .detail
                        .split("animations:")
                        .next()
                        .is_some_and(|head| head.contains(own))
            })
            .map(|entry| {
                let physical = entry
                    .detail
                    .split("physical_events: ")
                    .nth(1)
                    .map_or_else(String::new, |rest| {
                        rest.trim_end_matches(['}', ' ']).to_owned()
                    });
                (entry.detail.contains(&typing), physical)
            })
            .collect())
    }

    /// **The own set, as each grid states it**: typing starts the typing
    /// animation, which the grid states back in the agent's own set, and its
    /// stop drops it out of a later statement — on a grid imitating Second
    /// Life, whose every statement carries one empty `PhysicalAvatarEventList`
    /// block and names a source for every entry, as on one imitating OpenSim,
    /// whose carry neither (`book/src/gridspec/avatars.md` § Animations).
    #[sl_e2e::stage_test(each_fake_flavour)]
    fn the_own_animations_are_stated_back_as_each_grid_states_them(
        flavour: ImitatedGrid,
    ) -> Result<(), TestError> {
        let name = &sl_e2e::flavoured("own_animations", flavour);
        let physical = match flavour {
            ImitatedGrid::SecondLife => "[[]]",
            ImitatedGrid::OpenSim => "[]",
        };
        stage(name, &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(move |grid| grid.imitates(flavour))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let own = stage.agent_id("Alpha")?.uuid().to_string();
                let bar = alpha.ui().test_id("nearby-chat-bar").role(Role::Textbox);
                let _typed = bar.fill("half a thought").await?;
                let started = Instant::now();
                let stated = loop {
                    let statements = own_typing_statements(alpha, &own).await?;
                    if statements.iter().any(|(typing, _physical)| *typing) {
                        break statements;
                    }
                    if started.elapsed() > WAIT {
                        return Err("the grid never stated the typing animation back".into());
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                };
                for (_typing, carried) in &stated {
                    assert_eq!(carried, physical, "each statement's physical events");
                }
                let _cleared = bar.fill("").await?;
                let started = Instant::now();
                loop {
                    let statements = own_typing_statements(alpha, &own).await?;
                    let after_start = statements
                        .iter()
                        .skip_while(|(typing, _physical)| !*typing)
                        .skip_while(|(typing, _physical)| *typing);
                    if after_start.count() > 0 {
                        break;
                    }
                    if started.elapsed() > WAIT {
                        return Err("the typing animation never dropped out of the set".into());
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                alpha.press("Escape").await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Radar ------------------------------------------------------------

    /// Open the radar row menu of the resident `name` and click its entry
    /// `key`.
    ///
    /// The right-click must open the row's menu and nothing else: once the
    /// viewer stands where the radar's rows cover the avatars' name tags (as
    /// after Teleport To), the tag test used to answer before the window did
    /// and an avatar pie opened behind the menu.
    async fn radar_menu(viewer: &Viewer, name: &str, key: &str) -> Result<(), BodyError> {
        let _menu = radar_row(viewer, name).right_click().await?;
        let _picked = viewer
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key(key))
            .click()
            .await?;
        assert_eq!(
            viewer.ui().test_id("pie-menu").count().await?,
            0,
            "a right-click on a radar row opened a pie behind the window"
        );
        Ok(())
    }

    /// Whether the radar row menu of `name` shows the entry `key`; the menu is
    /// closed again after.
    async fn radar_menu_offers(viewer: &Viewer, name: &str, key: &str) -> Result<bool, BodyError> {
        let _menu = radar_row(viewer, name).right_click().await?;
        let entry = viewer
            .ui()
            .locator(Locator::role(Role::MenuItem).name_key(key));
        let _open = viewer
            .expect(
                &viewer
                    .ui()
                    .locator(Locator::role(Role::MenuItem).name_key("menu-radar-view-profile")),
            )
            .to_be_visible()
            .await?;
        let offered = entry.nodes().await?.iter().any(|node| {
            matches!(
                node.visibility,
                NodeVisibility::Visible | NodeVisibility::Covered
            )
        });
        viewer.press("Escape").await?;
        Ok(offered)
    }

    /// What the friendship offer says.
    const OFFER_MESSAGE: &str = "We met at the catalogue.";

    /// **Radar row menu**: Track starts a beacon (the menu then offers to
    /// stop it); Teleport To asks the grid for the resident's spot; Add
    /// Friend asks for a message and offers it with the friendship; Block
    /// mutes them under their user name (the menu then offers Unblock, which
    /// removes the entry under the same name); Derender takes them out of the
    /// scene together with what they wear.
    #[sl_e2e::stage_test]
    fn the_radar_row_menu_tracks_teleports_befriends_blocks_and_derenders() -> Result<(), TestError>
    {
        stage("radar_menu", &["Alpha"])
            .region(catalogue()?)
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let mut heard = stage.agent("Alpha").await?.events();
                open_radar(alpha).await?;
                let _listed = alpha
                    .expect(&radar_row(alpha, NEAR_NPC))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let npc = alpha.world().avatar(NEAR_NPC).node().await?;

                assert!(
                    !radar_menu_offers(alpha, NEAR_NPC, "menu-radar-stop-tracking").await?,
                    "Stop Tracking before anything is tracked"
                );
                assert!(
                    !radar_menu_offers(alpha, NEAR_NPC, "menu-moderate-estate-kick").await?,
                    "Estate Kick to a resident with no say in the estate"
                );
                radar_menu(alpha, NEAR_NPC, "menu-radar-start-tracking").await?;
                assert!(
                    radar_menu_offers(alpha, NEAR_NPC, "menu-radar-stop-tracking").await?,
                    "Stop Tracking once the resident is tracked"
                );

                radar_menu(alpha, NEAR_NPC, "menu-radar-teleport-to").await?;
                let position = npc.position.unwrap_or_default();
                let _asked = grid_hears(&mut heard, "teleport to the resident", |event| {
                    matches!(event, ServerEvent::TeleportRequested { position: to, .. }
                        if (to.x() - position[0]).abs() < 4.0
                            && (to.y() - position[1]).abs() < 4.0)
                })
                .await?;
                let _arrived = alpha
                    .expect_state(Probe::Agent)
                    .at("/teleport/state")
                    .timeout(WAIT)
                    .to_equal(json!("idle"))
                    .await?;

                radar_menu(alpha, NEAR_NPC, "menu-radar-add-friend").await?;
                let _message = alpha
                    .ui()
                    .test_id("toast-input:field")
                    .fill(OFFER_MESSAGE)
                    .await?;
                let _offered = alpha.ui().test_id("toast-button:Offer").click().await?;
                let _offer = grid_hears(&mut heard, "friendship offer", |event| {
                    matches!(event, ServerEvent::InstantMessage(im)
                        if im.dialog == ImDialog::FriendshipOffered
                            && im.to_agent_id.uuid() == npc.full_id
                            && im.message == OFFER_MESSAGE)
                })
                .await?;
                radar_menu(alpha, NEAR_NPC, "menu-radar-block").await?;
                // Under the user name, as the reference mutes a resident: a
                // Resident's first name alone.
                let _muted = grid_hears(&mut heard, "mute", |event| {
                    matches!(event, ServerEvent::UpdateMuteListEntry(entry)
                        if entry.id == npc.full_id && entry.name == "Catalogue")
                })
                .await?;
                assert!(
                    radar_menu_offers(alpha, NEAR_NPC, "menu-radar-unblock").await?,
                    "Unblock once the resident is blocked"
                );
                // The removal names the entry as it was filed.
                radar_menu(alpha, NEAR_NPC, "menu-radar-unblock").await?;
                let _unmuted = grid_hears(&mut heard, "unmute", |event| {
                    matches!(event, ServerEvent::RemoveMuteListEntry { id, name }
                        if *id == npc.full_id && name == "Catalogue")
                })
                .await?;

                let worn: Vec<u32> = npc.children.clone();
                assert!(!worn.is_empty(), "the catalogue NPC wears an attachment");
                radar_menu(alpha, NEAR_NPC, "menu-radar-derender").await?;
                // The body goes; who it was stays known to the radar and the
                // minimap, as an avatar with no object behind it.
                let unrendered = tokio::time::timeout(WAIT, async {
                    loop {
                        let avatar = alpha.world().avatar(NEAR_NPC).node().await?;
                        if avatar.local_id.is_none() && avatar.children.is_empty() {
                            return Ok::<_, BodyError>(());
                        }
                    }
                })
                .await;
                unrendered.map_err(|_elapsed| "the derendered avatar's body stayed")??;
                for local_id in worn {
                    let _attachment_gone = alpha
                        .expect_world(
                            &alpha.world().locator(
                                sl_automation_proto::WorldLocator::kind(
                                    sl_automation_proto::WorldKind::Object,
                                )
                                .local_id(local_id),
                            ),
                        )
                        .to_be_detached()
                        .await?;
                }
                Ok(())
            })?;
        Ok(())
    }

    /// Answer the notification `template` with its `button`.
    async fn answer_dialog(viewer: &Viewer, template: &str, button: &str) -> Result<(), BodyError> {
        let _shown = viewer
            .expect_notification()
            .timeout(WAIT)
            .to_show(template)
            .await?;
        let _answered = viewer
            .ui()
            .test_id(&format!("toast-button:{button}"))
            .click()
            .await?;
        Ok(())
    }

    /// **Moderation from the radar**: the estate's owner freezes and kicks a
    /// resident from the row menu, each only once the dialog is answered.
    #[sl_e2e::stage_test]
    fn the_estate_owner_freezes_and_kicks_from_the_radar() -> Result<(), TestError> {
        stage("radar_moderation", &["Alpha"])
            // The first estate manager is the grid's estate owner.
            .estate_manager("Alpha")
            .region(catalogue()?)
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let mut heard = stage.agent("Alpha").await?.events();
                open_radar(alpha).await?;
                let _listed = alpha
                    .expect(&radar_row(alpha, NEAR_NPC))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let npc = alpha.world().avatar(NEAR_NPC).node().await?.full_id;

                radar_menu(alpha, NEAR_NPC, "menu-moderate-freeze").await?;
                answer_dialog(alpha, "FreezeAvatarFullname", "Yes").await?;
                let _frozen = grid_hears(&mut heard, "freeze", |event| {
                    matches!(event, ServerEvent::FreezeUser { target, action }
                        if target.uuid() == npc && *action == FreezeAction::Freeze)
                })
                .await?;

                radar_menu(alpha, NEAR_NPC, "menu-moderate-estate-kick").await?;
                answer_dialog(alpha, "EstateKickUser", "OK").await?;
                let _kicked = grid_hears(&mut heard, "estate kick", |event| {
                    matches!(event, ServerEvent::EstateOwnerRequest { method, params, .. }
                        if method == "kickestate"
                            && params.first() == Some(&npc.to_string()))
                })
                .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The Range column's header cell.
    const RANGE_HEADER: &str = "radar:table-header-cell:7";

    /// The region east of the radar test's home.
    const NEIGHBOUR: &str = "Neighbour";

    /// The account who arrives while the radar watches.
    const ARRIVAL: &str = "Arrival";

    /// The account standing in the neighbour region.
    const FARAWAY: &str = "Faraway";

    /// The region-local id the arriving avatar is streamed under.
    const ARRIVAL_LOCAL_ID: u32 = 0x00A2_0001;

    /// A radar alert row of the Alerts tab, by its key.
    fn preference(viewer: &Viewer, key: &str) -> UiLocator {
        viewer
            .ui()
            .window("preferences")
            .test_id(&format!("preferences:row:{key}"))
            .role(Role::Checkbox)
    }

    /// **Radar alerts and sorting**: the radar's sort survives a relog; with
    /// the region-entry report on and its output set to toasts, an avatar
    /// arriving raises a `RadarAlert` toast and the radar sound; and a
    /// resident a neighbour region reports only coarsely is listed with an
    /// approximate position, beside a streamed one's exact position.
    #[sl_e2e::stage_test]
    fn the_radar_keeps_its_sort_and_reports_arrivals_and_coarse_neighbours() -> Result<(), TestError>
    {
        let home = catalogue()?;
        let neighbour = RegionConfig {
            name: NEIGHBOUR.to_owned(),
            grid_x: home.grid_x.saturating_add(1),
            ..RegionConfig::default()
        };
        stage("radar_alerts", &["Alpha"])
            .region(home)
            .region(neighbour)
            .needs(Need::GridControl)
            .configure_grid(|grid| {
                grid.account(AccountConfig::new(FIRST_NAME, ARRIVAL, "password"))
                    .account(AccountConfig::new(FIRST_NAME, FARAWAY, "password"))
            })
            .run(async |stage: &Stage| {
                let alpha = stage.viewer("Alpha")?;
                open_radar(&alpha).await?;
                let top = alpha
                    .ui()
                    .window(RADAR)
                    .get(Locator::role(Role::ListItem))
                    .nth(0);
                let _listed = alpha
                    .expect(&radar_row(&alpha, FAR_NPC))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _nearest_first = alpha.expect(&top).to_contain_text(NEAR_NPC).await?;
                let _sorted = alpha
                    .ui()
                    .window(RADAR)
                    .test_id(RANGE_HEADER)
                    .click()
                    .await?;
                let _farthest_first = alpha.expect(&top).to_contain_text(FAR_NPC).await?;

                let alpha = stage.relog("Alpha").await?;
                open_radar(&alpha).await?;
                let top = alpha
                    .ui()
                    .window(RADAR)
                    .get(Locator::role(Role::ListItem))
                    .nth(0);
                let _relisted = alpha
                    .expect(&radar_row(&alpha, NEAR_NPC))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _kept = alpha.expect(&top).to_contain_text(FAR_NPC).await?;
                let _exact = alpha
                    .expect(
                        &radar_row(&alpha, NEAR_NPC)
                            .get(Locator::role(Role::Image).name_key("radar-position-exact")),
                    )
                    .to_be_visible()
                    .await?;

                // Toasts for a region arrival.
                let window = alpha.open_floater("preferences").await?;
                let _tab = window
                    .get(Locator::role(Role::Tab).name_key("preferences-tab-alerts"))
                    .click()
                    .await?;
                preference(&alpha, "preferences-row-radar-sim-enter")
                    .check()
                    .await?;
                let _toasts = window
                    .test_id("preferences-row-radar-output:combo")
                    .select_option(
                        Locator::role(Role::ListItem).name_key("preferences-radar-output-toast"),
                    )
                    .await?;
                let _ok = window
                    .test_id("preferences:button:preferences-ok")
                    .click()
                    .await?;
                let _closed = alpha.expect(&window).to_be_hidden().await?;
                let alerts_before = logged(&alpha, LogStream::Sound, "radar_alert").await?;
                let arrival = account_id(stage, ARRIVAL)?;
                let npc = alpha.world().avatar(NEAR_NPC).node().await?;
                let position = npc.position.unwrap_or_default();
                stage
                    .agent("Alpha")
                    .await?
                    .receive_crossing(
                        Vec::new(),
                        vec![NpcFixture::new(
                            RegionLocalObjectId(ARRIVAL_LOCAL_ID),
                            AvatarIdentity::new(arrival, FIRST_NAME, ARRIVAL),
                            Vector {
                                x: position[0] + 2.0,
                                y: position[1],
                                z: position[2],
                            },
                        )],
                    )
                    .await;
                let _toast = alpha
                    .expect_notification()
                    .timeout(WAIT)
                    .to_show("RadarAlert")
                    .await?;
                assert!(
                    logged(&alpha, LogStream::Sound, "radar_alert").await? > alerts_before,
                    "the arrival raised the radar sound"
                );

                // A resident the neighbour region knows only coarsely: its
                // periodic coarse feed lists them from now on, the first
                // update sent at once.
                let faraway = account_id(stage, FARAWAY)?;
                let own = stage.agent_id("Alpha")?;
                let child = stage
                    .grid()?
                    .sessions_in(NEIGHBOUR)
                    .await
                    .into_iter()
                    .find(|session| session.agent_id() == own)
                    .ok_or("Alpha has no child circuit to the neighbour")?;
                let now = child.now();
                child
                    .with_sim(|sim| {
                        let listed = vec![CoarseLocation {
                            agent_id: faraway,
                            x: 20,
                            y: 128,
                            z: 24,
                        }];
                        sim.set_coarse_others(listed.clone());
                        sim.send_coarse_location_update(&listed, None, None, now)
                    })
                    .await
                    .map_err(|error| format!("the neighbour's coarse update: {error}"))?;
                let _approximate = alpha
                    .expect(
                        &radar_row(&alpha, &account(FARAWAY))
                            .get(Locator::role(Role::Image).name_key("radar-position-approximate")),
                    )
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// **Out of sight and back**: a resident whose avatar the region stops
    /// streaming — Second Life sends a `KillObject` for one past its range
    /// and goes on listing it in the coarse feed — stays on the radar with an
    /// approximate position, and is exact again once the region sends its
    /// avatar anew.
    #[sl_e2e::stage_test]
    fn a_resident_out_of_sight_stays_listed_coarsely_and_returns() -> Result<(), TestError> {
        stage("radar_out_of_sight", &["Alpha"])
            .region(catalogue()?)
            .needs(Need::GridControl)
            .configure_grid(|grid| {
                grid.account(AccountConfig::new(FIRST_NAME, ARRIVAL, "password"))
            })
            .run(async |stage: &Stage| {
                let alpha = stage.viewer("Alpha")?;
                open_radar(&alpha).await?;
                let arrival = account_id(stage, ARRIVAL)?;
                let npc = alpha.world().avatar(NEAR_NPC).node().await?;
                let position = npc.position.unwrap_or_default();
                let resident = NpcFixture::new(
                    RegionLocalObjectId(ARRIVAL_LOCAL_ID),
                    AvatarIdentity::new(arrival, FIRST_NAME, ARRIVAL),
                    Vector {
                        x: position[0] + 2.0,
                        y: position[1],
                        z: position[2],
                    },
                );
                let body = resident.avatar_prim();
                let agent = stage.agent("Alpha").await?;
                agent.receive_crossing(Vec::new(), vec![resident]).await;
                let row = radar_row(&alpha, &account(ARRIVAL));
                let exact = row.get(Locator::role(Role::Image).name_key("radar-position-exact"));
                let approximate =
                    row.get(Locator::role(Role::Image).name_key("radar-position-approximate"));
                let _streamed = alpha.expect(&exact).timeout(WAIT).to_be_visible().await?;

                // Out of range: the avatar goes, the coarse feed keeps it.
                let now = agent.now();
                agent
                    .with_sim(|sim| {
                        sim.send_kill_object(&[RegionLocalObjectId(ARRIVAL_LOCAL_ID)], now)
                    })
                    .await
                    .map_err(|error| format!("the resident's removal: {error}"))?;
                let _coarse = alpha
                    .expect(&approximate)
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;

                // Back in range: the region sends the avatar again.
                let now = agent.now();
                agent
                    .with_sim(|sim| sim.send_object_update(&[body], u16::MAX, now))
                    .await
                    .map_err(|error| format!("the resident's return: {error}"))?;
                let _again = alpha.expect(&exact).timeout(WAIT).to_be_visible().await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Minimap ----------------------------------------------------------

    /// A pixel of the minimap's resident dot (`MapAvatarColor`, pure green),
    /// as drawn: an unfocused window is translucent, so the dot is the green
    /// over whatever the map shows, not `#00ff00` itself.
    fn avatar_dot(pixel: [u8; 3]) -> bool {
        let [red, green, blue] = pixel;
        green > 150 && green.saturating_sub(red) > 120 && green.saturating_sub(blue) > 120
    }

    /// A pixel of the tracking beacon (`MapTrackColor`, crimson `#ba001f`).
    fn track_mark(pixel: [u8; 3]) -> bool {
        let [red, green, blue] = pixel;
        red > 120 && red.saturating_sub(green) > 100 && red.saturating_sub(blue) > 70
    }

    /// A logical coordinate as a pixel column or row of a scale-1 frame.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a coordinate on a 1280x720 frame, clamped at zero and rounded"
    )]
    fn to_px(value: f32) -> u32 {
        value.max(0.0).round() as u32
    }

    /// How many pixels `class` accepts the screenshot at `path` has inside
    /// `bounds`.
    fn pixels_of(
        path: &Path,
        bounds: sl_automation_proto::Bounds,
        class: fn([u8; 3]) -> bool,
    ) -> Result<usize, BodyError> {
        let image = image::open(path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?
            .to_rgb8();
        let (left, top) = (to_px(bounds.x), to_px(bounds.y));
        let (right, bottom) = (
            to_px(bounds.x + bounds.width).min(image.width()),
            to_px(bounds.y + bounds.height).min(image.height()),
        );
        Ok((top..bottom)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .filter(|&(x, y)| class(image.get_pixel(x, y).0))
            .count())
    }

    /// **Minimap colours**: a nearby resident is a green dot, and tracking
    /// them adds the crimson beacon — two different marks, where they used to
    /// be one colour.
    #[sl_e2e::stage_test]
    fn the_minimap_draws_a_resident_and_a_beacon_in_different_colours() -> Result<(), TestError> {
        stage("minimap_colours", &["Alpha"])
            .region(catalogue()?)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let minimap = alpha.open_floater("minimap").await?;
                open_radar(alpha).await?;
                let _listed = alpha
                    .expect(&radar_row(alpha, NEAR_NPC))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let artifacts = stage.artifacts("Alpha")?;
                let before = artifacts.join("minimap-untracked.png");
                // The radar lists the resident a redraw or more before the
                // minimap draws their dot.
                let (shot, bounds) = tokio::time::timeout(WAIT, async {
                    loop {
                        let shot = alpha.screenshot(&before, None).await?;
                        let bounds = minimap.node().await?.bounds;
                        if pixels_of(&shot.path, bounds, avatar_dot)? > 0 {
                            return Ok::<_, BodyError>((shot, bounds));
                        }
                    }
                })
                .await
                .map_err(|_elapsed| "the resident's green dot never showed on the minimap")??;
                assert_eq!(
                    pixels_of(&shot.path, bounds, track_mark)?,
                    0,
                    "no beacon before anything is tracked"
                );
                radar_menu(alpha, FAR_NPC, "menu-radar-start-tracking").await?;
                let after = artifacts.join("minimap-tracked.png");
                // The beacon is drawn by the next minimap redraw.
                let tracked = tokio::time::timeout(WAIT, async {
                    loop {
                        let shot = alpha.screenshot(&after, None).await?;
                        let bounds = minimap.node().await?.bounds;
                        if pixels_of(&shot.path, bounds, track_mark)? > 0 {
                            return Ok::<_, BodyError>(shot);
                        }
                    }
                })
                .await
                .map_err(|_elapsed| "the tracking beacon never showed on the minimap")??;
                assert!(
                    pixels_of(&tracked.path, minimap.node().await?.bounds, avatar_dot)? > 0,
                    "the resident's dot stays green beside the beacon"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// **The world map fills its window**: the spot clicked in the middle of
    /// the map wears the crimson mark there, and a drag that takes it to just
    /// under the map's top edge has it drawn exactly that much higher. The
    /// window is taller than the largest image the map is composited at, and
    /// used to show that image unscaled between two bars, where this spot was
    /// not drawn at all.
    #[sl_e2e::stage_test]
    fn the_world_map_is_drawn_up_to_its_edge_and_follows_a_drag() -> Result<(), TestError> {
        /// How far under the top edge the drag leaves the mark, in pixels.
        const UNDER_EDGE: f32 = 20.0;
        /// Half the side of the box a mark is looked for in: its radius and a
        /// few pixels to spare.
        const MARK_REACH: f32 = 12.0;

        /// Wait until the map's only crimson is a mark `below_top` pixels
        /// under its top edge, in the middle of its width.
        async fn mark_is_at(
            alpha: &Viewer,
            surface: &UiLocator,
            path: &Path,
            below_top: f32,
        ) -> Result<(), BodyError> {
            let mut last = (0, 0);
            tokio::time::timeout(WAIT, async {
                loop {
                    let shot = alpha.screenshot(path, None).await?;
                    let map = surface.node().await?.bounds;
                    let around = sl_automation_proto::Bounds {
                        x: map.x + map.width / 2.0 - MARK_REACH,
                        y: map.y + below_top - MARK_REACH,
                        width: 2.0 * MARK_REACH,
                        height: 2.0 * MARK_REACH,
                    };
                    last = (
                        pixels_of(&shot.path, around, track_mark)?,
                        pixels_of(&shot.path, map, track_mark)?,
                    );
                    if last.0 > 0 && last.0 == last.1 {
                        return Ok::<_, BodyError>(());
                    }
                }
            })
            .await
            .map_err(|_elapsed| {
                format!(
                    "the mark never showed {below_top} px under the map's top edge: {} crimson \
                     pixels there, {} on the whole map",
                    last.0, last.1
                )
            })?
        }

        stage("world_map_fills_its_window", &["Alpha"])
            .region(catalogue()?)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _opened = alpha
                    .menu_path(&["menu-bar-world", "menu-bar-world-map"])
                    .await?;
                let surface = alpha.ui().window("worldmap").test_id("worldmap-surface");
                let artifacts = stage.artifacts("Alpha")?;
                let _clicked = surface.click().await?;
                let height = surface.node().await?.bounds.height;
                assert!(
                    height > 512.0,
                    "a map {height} px high does not reach the cap this is about"
                );
                mark_is_at(
                    alpha,
                    &surface,
                    &artifacts.join("world-map-clicked.png"),
                    height / 2.0,
                )
                .await?;
                let _dragged = surface.drag_by(0.0, UNDER_EDGE - height / 2.0).await?;
                mark_is_at(
                    alpha,
                    &surface,
                    &artifacts.join("world-map-dragged.png"),
                    UNDER_EDGE,
                )
                .await
            })?;
        Ok(())
    }

    // ---- About Land -------------------------------------------------------

    /// The parcel's name after the owner renames it.
    const RENAMED: &str = "Renamed While You Watched";

    /// Open About Land on the parcel the viewer stands on — the stock
    /// parcel — from the World menu, on its General tab. A window is keyed
    /// by its parcel, so it is found by its title (the parcel's name) and
    /// addressed by its test id from then on.
    async fn about_land(viewer: &Viewer) -> Result<UiLocator, BodyError> {
        Ok(about_land_on(viewer, "about-land-tab-general").await?.0)
    }

    /// [`about_land`], on the tab `tab_key`, with the window's instance key
    /// (what the floaters it opens are keyed under).
    async fn about_land_on(
        viewer: &Viewer,
        tab_key: &str,
    ) -> Result<(UiLocator, String), BodyError> {
        let _opened = viewer
            .menu_path(&["menu-bar-world", "menu-bar-about-land"])
            .await?;
        let titled = viewer
            .ui()
            .locator(Locator::role(Role::Window).named(STOCK_PARCEL_NAME))
            .timeout(WAIT)
            .node()
            .await?;
        let test_id = titled
            .test_id
            .ok_or("an About Land window with no test id")?;
        let instance = test_id
            .strip_prefix("floater:about-land#")
            .ok_or_else(|| format!("an About Land window keyed oddly: {test_id}"))?
            .to_owned();
        let window = viewer.ui().test_id(&test_id);
        let _tab = window
            .get(Locator::role(Role::Tab).name_key(tab_key))
            .click()
            .await?;
        Ok((window, instance))
    }

    /// **An open window follows a push**: Alpha watches the parcel's About
    /// Land while Beta, who owns it, renames it; Alpha's window shows the new
    /// name without being reopened.
    #[sl_e2e::stage_test]
    fn an_open_about_land_follows_the_owners_rename() -> Result<(), TestError> {
        stage("about_land_push", &["Alpha", "Beta"])
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                let owner = stage.agent_id("Beta")?;
                // Beta comes to own the parcel, and is told so (the grid
                // record is what a later read returns; the push is what the
                // viewer already holds).
                let agent = stage.agent("Beta").await?;
                let now = agent.now();
                agent
                    .with_world(|world, sim| {
                        let parcel = world
                            .parcel_mut(STOCK_PARCEL_LOCAL_ID)
                            .ok_or_else(|| "the stock parcel is missing".to_owned())?;
                        parcel.owner = OwnerKey::Agent(owner);
                        let record = parcel.clone();
                        sim.send_parcel_properties(&record, now)
                            .map_err(|error| format!("telling Beta it owns the parcel: {error}"))
                    })
                    .await?;
                let watching = about_land(alpha).await?;
                let alpha_name = watching.test_id("about-land-name-field:field");
                let _read_only = alpha.expect(&alpha_name).to_be_disabled().await?;

                let editing = about_land(beta).await?;
                let beta_name = editing.test_id("about-land-name-field:field");
                let _editable = beta
                    .expect(&beta_name)
                    .timeout(WAIT)
                    .to_be_enabled()
                    .await?;
                let _renamed = beta_name.fill(RENAMED).await?;
                // Every editable tab has an Apply; the General tab's is first.
                let _applied = editing
                    .button_key("about-land-apply")
                    .nth(0)
                    .click()
                    .await?;
                let _followed = alpha
                    .expect(&alpha_name)
                    .timeout(WAIT)
                    .to_have_text(RENAMED)
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    /// **A list save re-reads the parcel's flags**: on OpenSim, saving an
    /// allow list with somebody on it closes the parcel by itself (the
    /// `USE_ACCESS_LIST` flag goes on), and emptying it opens it again —
    /// with no push to say so. Beta, who owns the parcel, adds Alpha to the
    /// allowed list and the Access tab's "anyone can visit" box clears;
    /// removing Alpha ticks it again.
    #[sl_e2e::stage_test]
    fn an_allow_list_save_moves_the_anyone_can_visit_box() -> Result<(), TestError> {
        stage("about_land_list_flags", &["Alpha", "Beta"])
            .needs(Need::GridControl)
            .needs(Need::OpenSim(
                "saving an access list switches the parcel's list flag",
            ))
            .run(async |stage: &Stage| {
                let beta = &stage.viewer("Beta")?;
                let owner = stage.agent_id("Beta")?;
                let allowed = stage.agent_id("Alpha")?;
                let agent = stage.agent("Beta").await?;
                let now = agent.now();
                agent
                    .with_world(|world, sim| {
                        let parcel = world
                            .parcel_mut(STOCK_PARCEL_LOCAL_ID)
                            .ok_or_else(|| "the stock parcel is missing".to_owned())?;
                        parcel.owner = OwnerKey::Agent(owner);
                        let record = parcel.clone();
                        sim.send_parcel_properties(&record, now)
                            .map_err(|error| format!("telling Beta it owns the parcel: {error}"))
                    })
                    .await?;
                let (access, instance) = about_land_on(beta, "about-land-tab-access").await?;
                let public = access.test_id("about-land-access-public:checkbox");
                let _open = beta.expect(&public).timeout(WAIT).to_be_checked().await?;
                let _editable = beta.expect(&public).timeout(WAIT).to_be_enabled().await?;

                // The allowed list's Add comes first; the banned list's second.
                let _add = access
                    .test_id("about-land-button:about-land-add")
                    .nth(0)
                    .click()
                    .await?;
                let picker = beta.ui().window(&format!(
                    "avatar-picker#about-land/{instance}/about-land-allow"
                ));
                // A pasted key is looked up by id, which the grid answers
                // without a name search.
                let _typed = picker
                    .test_id("avatar-picker-search:field")
                    .fill(&allowed.uuid().to_string())
                    .await?;
                let _go = picker
                    .test_id("avatar-picker:avatar-picker-go")
                    .click()
                    .await?;
                let _row = picker
                    .test_id("avatar-picker-row")
                    .timeout(WAIT)
                    .click()
                    .await?;
                let _ok = picker
                    .test_id("avatar-picker:avatar-picker-ok")
                    .click()
                    .await?;
                let _closed = beta.expect(&public).timeout(WAIT).to_be_unchecked().await?;

                let _removed = access
                    .test_id("about-land-button:remove-access")
                    .timeout(WAIT)
                    .click()
                    .await?;
                let _reopened = beta.expect(&public).timeout(WAIT).to_be_checked().await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- A fresh read after a lost write ---------------------------------

    /// The name the test gives its prim, and the one the grid keeps instead.
    const WRITTEN: &str = "Written Here";

    /// The name another editor's write left on the grid.
    const KEPT: &str = "Kept By The Grid";

    /// **A fresh selection reads what the grid holds**: a prim renamed here
    /// and then renamed again by somebody the grid does not tell this viewer
    /// about (OpenSim tells nobody of a rename) shows the grid's name once it
    /// is selected afresh — not the name this viewer wrote last.
    #[sl_e2e::stage_test]
    fn a_fresh_selection_shows_the_name_the_grid_kept() -> Result<(), TestError> {
        stage("reselect_rereads", &["Alpha"])
            .needs(Need::Content("the stock scene's unnamed box, to rez on"))
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                alpha.press("Ctrl+B").await?;
                let build = alpha.ui().window("build-tools");
                let _create = build
                    .get(Locator::role(Role::Radio).name_key("build-tool-create"))
                    .click()
                    .await?;
                let _placed = alpha.world().object_named("Object").place().await?;
                let _general = build
                    .get(Locator::role(Role::Tab).name_key("build-tab-general"))
                    .click()
                    .await?;
                let field = build.test_id("build-name:field");
                let mut heard = stage.agent("Alpha").await?.events();
                let _named = field.fill(WRITTEN).await?;
                field.press("Enter").await?;
                let _written = grid_hears(&mut heard, "rename", |event| {
                    matches!(event, ServerEvent::ObjectNameSet { .. })
                })
                .await?;
                let selected = alpha.selection().await?;
                let [prim] = selected.as_slice() else {
                    return Err(format!("the rez left {selected:?} selected").into());
                };
                let (prim_id, local_id) = (prim.full_id, prim.local_id);

                // Somebody else's rename, which nobody tells this viewer of.
                stage
                    .agent("Alpha")
                    .await?
                    .with_world(|world, _sim| {
                        let local = RegionLocalObjectId(local_id);
                        let mut properties = world
                            .properties_of(local)
                            .ok_or_else(|| "the prim is not on the grid".to_owned())?;
                        properties.name = KEPT.to_owned();
                        world
                            .object_mut(local)
                            .ok_or_else(|| "the prim is not on the grid".to_owned())?
                            .properties = Some(properties);
                        Ok::<_, String>(())
                    })
                    .await?;

                // Escape takes the focus out of the field, a second Escape the
                // selection; then the prim is selected afresh.
                alpha.press("Escape").await?;
                alpha.press("Escape").await?;
                let _cleared = alpha
                    .expect_state(Probe::Selection)
                    .to_equal(json!([]))
                    .await?;
                let _reselected = alpha
                    .world()
                    .locator(sl_automation_proto::WorldLocator::full_id(prim_id))
                    .select()
                    .await?;
                let _reread = alpha
                    .expect(&field)
                    .timeout(WAIT)
                    .to_have_text(KEPT)
                    .await?;
                Ok(())
            })?;
        Ok(())
    }

    // ---- Bakes ------------------------------------------------------------

    /// **The own bake is published**: on a grid that leaves baking to the
    /// viewer, the viewer uploads its baked textures and names them in its
    /// appearance, and the grid stores each one.
    #[sl_e2e::stage_test]
    fn the_own_bake_reaches_the_grid() -> Result<(), TestError> {
        stage("bake_publish", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| grid.imitates(ImitatedGrid::OpenSim))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _published = alpha
                    .expect_state(Probe::Agent)
                    .at("/published_bakes")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;
                let bakes = alpha.agent().await?.published_bakes;
                let agent = stage.agent("Alpha").await?;
                for bake in &bakes {
                    assert!(
                        agent
                            .stored_asset(sl_proto::AssetKey::from(*bake))
                            .await
                            .is_some(),
                        "the grid stores the published bake {bake}"
                    );
                }
                Ok(())
            })?;
        Ok(())
    }

    /// **An outfit change re-uploads only what it changed**: on a grid that
    /// leaves baking to the viewer, wearing a shirt republishes the outfit,
    /// and the region's cache — asked under each slot's wearables hash —
    /// names the bakes the shirt leaves alone, so only the upper body is
    /// uploaded again (a re-upload would be named by a fresh id).
    #[sl_e2e::stage_test]
    fn an_outfit_change_uploads_only_the_bake_it_changes() -> Result<(), TestError> {
        /// The stock shirt the agent's Clothing folder holds.
        const SHIRT: &str = "Fixture Shirt";
        stage("bake_cache", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| grid.imitates(ImitatedGrid::OpenSim))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let _published = alpha
                    .expect_state(Probe::Agent)
                    .at("/published_bakes")
                    .timeout(WAIT)
                    .to_be_present()
                    .await?;
                let before = alpha.agent().await?.published_bakes;
                assert!(!before.is_empty(), "the first publish names no bake");

                let inventory = alpha.ui().window("inventory");
                alpha.press("Ctrl+I").await?;
                let _shown = alpha.expect(&inventory).to_be_visible().await?;
                // The list narrows to a search a moment after it is typed,
                // and a row found before that is not where a click lands. So
                // the shirt is searched away first: it can only show again
                // once the list has narrowed to its name.
                let search = inventory.test_id("inventory:search").role(Role::Textbox);
                let row = inventory
                    .get(Locator::role(Role::TreeItem).named(SHIRT))
                    .timeout(WAIT);
                let _searched = search.fill("no item is called this").await?;
                let _narrowed = alpha.expect(&row).timeout(WAIT).to_be_hidden().await?;
                let _searched = search.fill(SHIRT).await?;
                let _filed = alpha.expect(&row).timeout(WAIT).to_be_visible().await?;
                let _menu = row.right_click().await?;
                let _worn = alpha
                    .ui()
                    .locator(Locator::role(Role::MenuItem).name_key("menu-inv-wear"))
                    .timeout(WAIT)
                    .click()
                    .await?;

                let started = Instant::now();
                let after = loop {
                    let published = alpha.agent().await?.published_bakes;
                    if !published.is_empty() && published != before {
                        break published;
                    }
                    if started.elapsed() > WAIT {
                        return Err(format!(
                            "the outfit change was never republished: {published:?}"
                        )
                        .into());
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                };
                let kept = after.iter().filter(|bake| before.contains(bake)).count();
                assert_eq!(
                    (after.len(), kept),
                    (before.len(), before.len().saturating_sub(1)),
                    "every bake but the upper body's is the cached one: \
                     {before:?} -> {after:?}"
                );
                Ok(())
            })?;
        Ok(())
    }

    /// **The grid's bake reaches the viewer**: on a grid that bakes, the
    /// viewer fetches every bake its own appearance names from the grid's
    /// appearance service — which composites each one from the outfit on that
    /// first fetch, so a bake the grid holds is one the viewer asked for — and
    /// a slot nothing feeds is the default placeholder, never fetched.
    #[sl_e2e::stage_test]
    fn the_grids_bake_reaches_the_viewer() -> Result<(), TestError> {
        stage("bake_fetch", &["Alpha"])
            .needs(Need::GridControl)
            .configure_grid(|grid| grid.imitates(ImitatedGrid::SecondLife))
            .run(async |stage: &Stage| {
                let _alpha = &stage.viewer("Alpha")?;
                let agent = stage.agent("Alpha").await?;
                let outfit = agent
                    .baked_outfit()
                    .await
                    .ok_or("the grid baked no outfit for Alpha")?;
                let bakes: Vec<sl_proto::Uuid> = outfit
                    .slots
                    .iter()
                    .map(|slot| slot.hash_id)
                    .filter(|id| *id != sl_proto::avatar_texture::IMG_DEFAULT_AVATAR)
                    .collect();
                assert!(!bakes.is_empty(), "the outfit names no bake");
                let started = Instant::now();
                for bake in bakes {
                    while agent
                        .stored_asset(sl_proto::AssetKey::from(bake))
                        .await
                        .is_none()
                    {
                        if started.elapsed() > WAIT {
                            return Err(format!("the viewer never fetched the bake {bake}").into());
                        }
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
                Ok(())
            })?;
        Ok(())
    }

    // ---- Render info -------------------------------------------------------

    /// The radar row cell of our own measurement of an avatar's complexity.
    const COST_CELL: &str = "radar:table-cell:8";

    /// The radar row cell of the complexity the region states for it.
    const REPORTED_CELL: &str = "radar:table-cell:9";

    /// The name-tag setting that keeps the complexity line to avatars the
    /// viewer is limiting; off, every scored avatar's tag carries it.
    const COMPLEXITY_WHEN_LIMITED_ONLY: &str = "ShowComplexityWhenLimitedOnly";

    /// How long the region's statement of a report may take to show: the
    /// first report goes five seconds after arrival, and the statement is read
    /// every fifteen.
    const RENDER_INFO_WAIT: Duration = Duration::from_secs(120);

    /// What the cell `cell` of `row` shows: its text node's, empty while it
    /// has none. The ellipsis a clipped text ends in is a text node of its
    /// own, told apart by its test id, and is all an empty cell holds.
    async fn cell_text(row: &UiLocator, cell: &str) -> Result<String, BodyError> {
        Ok(row
            .test_id(cell)
            .get(Locator::role(Role::Text))
            .nodes()
            .await?
            .into_iter()
            .find(|node| node.test_id.is_none())
            .and_then(|node| node.name)
            .unwrap_or_default())
    }

    /// The Cost and Reported cells of `name`'s radar row once `settled`
    /// accepts them, or the last pair seen when `wait` runs out.
    async fn radar_complexity(
        viewer: &Viewer,
        name: &str,
        wait: Duration,
        settled: impl Fn(&str, &str) -> bool,
    ) -> Result<(String, String), BodyError> {
        open_radar(viewer).await?;
        let row = radar_row(viewer, name);
        let _listed = viewer.expect(&row).timeout(wait).to_be_visible().await?;
        let started = Instant::now();
        loop {
            let cost = cell_text(&row, COST_CELL).await?;
            let reported = cell_text(&row, REPORTED_CELL).await?;
            if settled(&cost, &reported) || started.elapsed() >= wait {
                return Ok((cost, reported));
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// The name tag `viewer` draws over the avatar it calls `name`, once it
    /// carries `part` (or the last one seen when the wait runs out).
    async fn tag_with(viewer: &Viewer, name: &str, part: &str) -> Result<String, BodyError> {
        let avatar = viewer.world().avatar(name);
        let started = Instant::now();
        loop {
            let tag = avatar.node().await?.name_tag.unwrap_or_default();
            if tag.contains(part) || started.elapsed() >= RENDER_INFO_WAIT {
                return Ok(tag);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// **Render info**: the viewer reports the complexity it measures for the
    /// catalogue NPC to the region (`AvatarRenderInfo`), and the region's
    /// statement of it comes back. The only report is ours, so what the
    /// region states is our own measurement, in the radar's Reported column
    /// beside the Cost one and on the name tag's complexity line.
    #[sl_e2e::stage_test]
    fn the_region_states_back_the_complexity_the_viewer_reports() -> Result<(), TestError> {
        stage("render_info", &["Alpha"])
            .region(catalogue()?)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let (cost, reported) =
                    radar_complexity(alpha, NEAR_NPC, RENDER_INFO_WAIT, |cost, reported| {
                        !cost.is_empty() && reported == cost
                    })
                    .await?;
                assert!(!cost.is_empty(), "the viewer never measured {NEAR_NPC}");
                assert_eq!(
                    reported, cost,
                    "the region states the viewer's own report of {NEAR_NPC}"
                );
                let _all = alpha
                    .set_setting(COMPLEXITY_WHEN_LIMITED_ONLY, json!(false))
                    .await?;
                let line = format!("(reported {reported})");
                let tag = tag_with(alpha, NEAR_NPC, &line).await?;
                assert!(
                    tag.contains(&line),
                    "the name tag states the region's figure: {tag:?}"
                );
                Ok(())
            })?;
        Ok(())
    }

    // ---- Two viewers ------------------------------------------------------

    /// Whether the grid the stage runs on behaves as Second Life: aditi, and
    /// the fake grid, which imitates Second Life unless a stage says
    /// otherwise.
    fn second_life() -> bool {
        matches!(
            std::env::var("SL_E2E_GRID").as_deref(),
            Ok("aditi" | "fake") | Err(_)
        )
    }

    /// How long a live grid may take to tell one viewer what another did.
    const LIVE_WAIT: Duration = Duration::from_secs(120);

    /// The name `viewer` shows for viewer `label`'s avatar, once it has
    /// resolved: a live account's display name need not be its legacy name.
    async fn shown_name(stage: &Stage, viewer: &Viewer, label: &str) -> Result<String, BodyError> {
        let agent = stage.agent_id(label)?;
        let avatar = viewer
            .world()
            .locator(sl_automation_proto::WorldLocator::full_id(agent.uuid()));
        let named = tokio::time::timeout(LIVE_WAIT, async {
            loop {
                if let Some(name) = avatar.clone().timeout(LIVE_WAIT).node().await?.name {
                    return Ok::<_, BodyError>(name);
                }
            }
        })
        .await
        .map_err(|_elapsed| format!("{label}'s name never resolved"))??;
        Ok(named)
    }

    /// Bring Beta to Alpha when the grid started them apart (aditi logs each
    /// in where it last was): Alpha offers Beta a teleport from the radar, and
    /// Beta takes it. Two viewers within chat range of each other are left as
    /// they are.
    pub(crate) async fn gather(
        stage: &Stage,
        alpha: &Viewer,
        beta: &Viewer,
    ) -> Result<(), BodyError> {
        gather_one(stage, alpha, beta, "Beta").await
    }

    /// Bring viewer `label` (`other`) to Alpha, as [`gather`] brings Beta.
    async fn gather_one(
        stage: &Stage,
        alpha: &Viewer,
        other: &Viewer,
        label: &str,
    ) -> Result<(), BodyError> {
        let (here, there) = (alpha.agent().await?, other.agent().await?);
        let region = |readout: &sl_automation_proto::AgentReadout| {
            readout
                .region
                .as_ref()
                .and_then(|region| region.name.clone())
        };
        let near = match (here.position, there.position) {
            (Some(a), Some(b)) => (a[0] - b[0]).hypot(a[1] - b[1]) < 10.0,
            _ => false,
        };
        if region(&here) == region(&there) && near {
            return Ok(());
        }
        let name = shown_name(stage, alpha, label).await?;
        offer_teleport_from_radar(alpha, other, &name).await?;
        take_offered_teleport(other, region(&here)).await
    }

    /// Alpha offers the avatar its radar lists as `name` a teleport, and the
    /// offer's card reaches `target`.
    async fn offer_teleport_from_radar(
        alpha: &Viewer,
        target: &Viewer,
        name: &str,
    ) -> Result<(), BodyError> {
        open_radar(alpha).await?;
        let _listed = alpha
            .expect(&radar_row(alpha, name))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        radar_menu(alpha, name, "menu-radar-offer-teleport").await?;
        let _closed = alpha
            .ui()
            .window(RADAR)
            .test_id("floater-button:close")
            .click()
            .await?;
        let _offered = target
            .expect(&target.ui().test_id("offer-invite-action:Accept"))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        Ok(())
    }

    /// `viewer` presses Teleport on the offer it is showing and arrives in
    /// the region named `region`, its teleport over.
    async fn take_offered_teleport(
        viewer: &Viewer,
        region: Option<String>,
    ) -> Result<(), BodyError> {
        let _taken = viewer
            .ui()
            .test_id("offer-invite-action:Accept")
            .click()
            .await?;
        let _arrived = viewer
            .expect_state(Probe::Agent)
            .at("/region/name")
            .timeout(LIVE_WAIT)
            .to_equal(json!(region))
            .await?;
        let _settled = viewer
            .expect_state(Probe::Agent)
            .at("/teleport/state")
            .timeout(LIVE_WAIT)
            .to_equal(json!("idle"))
            .await?;
        Ok(())
    }

    /// The by-name entry the live block stage keeps across its relogs: its
    /// row says the grid's list was read back, and on Second Life it is the
    /// line written with an empty flags field (`book/src/gridspec/friends.md`,
    /// § Mute list).
    const BLOCK_SENTINEL: &str = "SL-E2E Block Sentinel";

    /// The row of `name` in the Blocked tab of `window`.
    fn blocked_row(window: &UiLocator, name: &str) -> UiLocator {
        window.get(Locator::role(Role::ListItem).name_containing(name))
    }

    /// Close `viewer`'s radar, which would cover the People floater.
    async fn close_radar(viewer: &Viewer) -> Result<(), BodyError> {
        let _closed = viewer
            .ui()
            .window(RADAR)
            .test_id("floater-button:close")
            .click()
            .await?;
        Ok(())
    }

    /// The Blocked tab of `viewer`'s People floater.
    async fn blocked_tab(viewer: &Viewer) -> Result<UiLocator, BodyError> {
        people_tab(viewer, "people-blocked-tab").await
    }

    /// Unblock `name` from the Blocked tab if it is listed: a leftover of a
    /// run that failed before it cleaned up.
    async fn unblock_listed(viewer: &Viewer, name: &str) -> Result<(), BodyError> {
        let window = blocked_tab(viewer).await?;
        let row = blocked_row(&window, name);
        if row.count().await? == 0 {
            return Ok(());
        }
        let _selected = row.click().await?;
        let _unblocked = window.button_key("blocked-action-unblock").click().await?;
        let _gone = viewer
            .expect(&row)
            .timeout(LIVE_WAIT)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// The reference's user name for the account `First Last`: the first name
    /// alone for a Resident.
    fn user_name(account: &str) -> &str {
        match account.split_once(' ') {
            Some((first, "Resident")) => first,
            _ => account,
        }
    }

    /// **Blocking kept by the grid** (either live grid, or the fake grid,
    /// which keeps the list as each flavour does): Alpha blocks Beta from the radar and a
    /// name from the Blocked tab; a relog reads both back from the grid (the
    /// resident under the user name), the radar's Unblock removes Beta, and a
    /// second relog shows the grid let go of Beta and kept the name. OpenSim
    /// removes an entry only under the exact name it was filed under, and
    /// Second Life writes a by-name entry with an empty flags field.
    #[sl_e2e::stage_test]
    fn a_live_block_is_kept_by_the_grid_and_the_radar_unblocks_it() -> Result<(), TestError> {
        stage("live_block", &["Alpha", "Beta"]).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let beta = &stage.viewer("Beta")?;
            gather(stage, alpha, beta).await?;
            let beta_name = shown_name(stage, alpha, "Beta").await?;
            let beta_user = user_name(stage.account_name("Beta")?).to_owned();
            unblock_listed(alpha, &beta_user).await?;
            unblock_listed(alpha, BLOCK_SENTINEL).await?;
            undoing_on_failure(
                block_and_unblock(stage, alpha, &beta_name, &beta_user),
                async || {
                    let alpha = stage.viewer("Alpha")?;
                    unblock_listed(&alpha, &beta_user).await?;
                    unblock_listed(&alpha, BLOCK_SENTINEL).await
                },
            )
            .await?;
            Ok(())
        })?;
        Ok(())
    }

    /// Run `body`, and when it fails run `undo` as well, so that a failed run
    /// leaves the grid as it found it: block lists and friendships stay on
    /// the grid, and another test pairing the same avatars later would
    /// inherit them. The failure is `body`'s, with `undo`'s added when that
    /// fails too.
    async fn undoing_on_failure<T>(
        body: impl Future<Output = Result<T, BodyError>>,
        undo: impl AsyncFnOnce() -> Result<(), BodyError>,
    ) -> Result<T, BodyError> {
        match body.await {
            Ok(done) => Ok(done),
            Err(failure) => match undo().await {
                Ok(()) => Err(failure),
                Err(undo_failure) => {
                    Err(format!("{failure} (and undoing it failed: {undo_failure})").into())
                }
            },
        }
    }

    /// The block test's grid changes, from a clean list: Alpha blocks
    /// `beta_name` (account `beta_user`) and the sentinel, relogs, unblocks
    /// Beta from the radar, relogs again and unblocks the sentinel.
    async fn block_and_unblock(
        stage: &Stage,
        alpha: &Viewer,
        beta_name: &str,
        beta_user: &str,
    ) -> Result<(), BodyError> {
        let window = blocked_tab(alpha).await?;
        let _asked = window
            .button_key("blocked-action-block-object")
            .click()
            .await?;
        let _named = alpha
            .ui()
            .test_id("block-by-name-field:field")
            .fill(BLOCK_SENTINEL)
            .await?;
        let _ok = alpha
            .ui()
            .test_id("block-by-name-button:ok")
            .click()
            .await?;
        let _listed = alpha
            .expect(&blocked_row(&window, BLOCK_SENTINEL))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;

        open_radar(alpha).await?;
        let _seen = alpha
            .expect(&radar_row(alpha, beta_name))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        radar_menu(alpha, beta_name, "menu-radar-block").await?;
        close_radar(alpha).await?;
        let window = blocked_tab(alpha).await?;
        let _blocked = alpha
            .expect(&blocked_row(&window, beta_user))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;

        // The grid's list, read back at login.
        let alpha = stage.relog("Alpha").await?;
        let window = blocked_tab(&alpha).await?;
        for name in [beta_user, BLOCK_SENTINEL] {
            let _kept = alpha
                .expect(&blocked_row(&window, name))
                .timeout(LIVE_WAIT)
                .to_be_visible()
                .await?;
        }

        open_radar(&alpha).await?;
        let _seen = alpha
            .expect(&radar_row(&alpha, beta_name))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        radar_menu(&alpha, beta_name, "menu-radar-unblock").await?;
        close_radar(&alpha).await?;
        let window = blocked_tab(&alpha).await?;
        let _unblocked = alpha
            .expect(&blocked_row(&window, beta_user))
            .timeout(LIVE_WAIT)
            .to_be_detached()
            .await?;

        // The grid let go of Beta: once the sentinel says the list
        // was read, Beta is not on it.
        let alpha = stage.relog("Alpha").await?;
        let window = blocked_tab(&alpha).await?;
        let _read = alpha
            .expect(&blocked_row(&window, BLOCK_SENTINEL))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        // An error rather than an assertion, so the undo runs.
        if blocked_row(&window, beta_user).count().await? != 0 {
            return Err("the grid still lists Beta after the radar's Unblock".into());
        }
        unblock_listed(&alpha, BLOCK_SENTINEL).await?;
        Ok(())
    }

    /// The friend row of `name` in viewer's Friends tab.
    fn friend_row(window: &UiLocator, name: &str) -> UiLocator {
        window.get(Locator::role(Role::ListItem).name_containing(name))
    }

    /// End a friendship `viewer` holds with `name`, if it holds one: left over
    /// from a run that failed before it parted them.
    async fn unfriend(viewer: &Viewer, name: &str) -> Result<(), BodyError> {
        let window = people_tab(viewer, "people-friends-tab").await?;
        let row = friend_row(&window, name);
        if row.count().await? == 0 {
            return Ok(());
        }
        let _selected = row.click().await?;
        let _removed = window.button_key("people-action-remove").click().await?;
        let _gone = viewer
            .expect(&row)
            .timeout(LIVE_WAIT)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// Accept every offer card `viewer` shows that names `from` (the
    /// sender's account name, as the card has it), one at a
    /// time, all within [`LIVE_WAIT`]: offers that keep coming do not hold it
    /// for good. A card naming anyone else is left alone: the avatar may have
    /// been another test's before, and that test's offer is none of this
    /// one's business.
    async fn accept_every_offer(viewer: &Viewer, from: &str) -> Result<(), BodyError> {
        tokio::time::timeout(LIVE_WAIT, accept_offers_until_none(viewer, from))
            .await
            .map_err(|_elapsed| {
                format!(
                    "offer cards from {from} were still showing two minutes into accepting them"
                )
            })?
    }

    /// Accept every offer card `viewer` shows that names `from` until it
    /// shows none.
    async fn accept_offers_until_none(viewer: &Viewer, from: &str) -> Result<(), BodyError> {
        let cards = viewer.ui().test_id("offer-invite-card");
        loop {
            let shown = cards.count().await?;
            let mut theirs = None;
            for index in 0..u32::try_from(shown).unwrap_or(u32::MAX) {
                let card = cards.nth(index);
                if card
                    .get(Locator::role(Role::Text).name_containing(from))
                    .count()
                    .await?
                    > 0
                {
                    theirs = Some(card);
                    break;
                }
            }
            let Some(card) = theirs else {
                return Ok(());
            };
            let _accepted = card.test_id("offer-invite-action:Accept").click().await?;
            while cards.count().await? >= shown {}
        }
    }

    /// How long the offerer is watched on a live grid for word of an offer
    /// its target declined. Neither grid sends any; the conformance cases
    /// watched as long.
    const DECLINE_WATCH: Duration = Duration::from_secs(10);

    /// How many notifications `viewer` has raised that say anything of a
    /// teleport.
    async fn teleport_notices(viewer: &Viewer) -> Result<usize, BodyError> {
        Ok(viewer
            .notifications()
            .await?
            .iter()
            .filter(|notification| notification.template.contains("Teleport"))
            .count())
    }

    /// **A teleport offer, live**: Alpha offers Beta a teleport from the
    /// radar. Beta's card says how the destination is rated when the grid's
    /// offers do (Second Life's; OpenSim's state no rating). Beta declines,
    /// and Alpha is told nothing — neither grid passes a decline on. Alpha
    /// offers again, Beta presses Teleport, and arrives beside Alpha.
    #[sl_e2e::stage_test]
    fn a_live_teleport_offer_is_declined_in_silence_and_then_taken() -> Result<(), TestError> {
        stage("live_lure", &["Alpha", "Beta"]).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let beta = &stage.viewer("Beta")?;
            gather(stage, alpha, beta).await?;
            let beta_name = shown_name(stage, alpha, "Beta").await?;
            let home = alpha.agent().await?.region.and_then(|region| region.name);

            offer_teleport_from_radar(alpha, beta, &beta_name).await?;
            let rated = offer_card(beta)
                .get(Locator::role(Role::Text).name_containing(RATING_LINE))
                .count()
                .await?;
            let states_a_rating = second_life();
            assert_eq!(
                rated,
                usize::from(states_a_rating),
                "the card shows a rating exactly when the grid's offers state one"
            );
            let told_before = teleport_notices(alpha).await?;
            if stage.on_grid() == Grid::Fake {
                // The fake grid passes a decline on to nobody, as it hears
                // it: once it has, there is nothing on its way to Alpha.
                let mut heard = stage.agent("Beta").await?.events();
                answer_offer(beta, "Decline").await?;
                let _declined = grid_hears(&mut heard, "lure decline", |event| {
                    matches!(event, ServerEvent::InstantMessage(im)
                        if im.dialog == ImDialog::LureDeclined)
                })
                .await?;
            } else {
                answer_offer(beta, "Decline").await?;
                tokio::time::sleep(DECLINE_WATCH).await;
            }
            assert_eq!(
                teleport_notices(alpha).await?,
                told_before,
                "the offerer is told nothing of a declined offer"
            );

            offer_teleport_from_radar(alpha, beta, &beta_name).await?;
            take_offered_teleport(beta, home).await?;
            Ok(())
        })?;
        Ok(())
    }

    /// What the world map's location line says while the grid is asked about
    /// a clicked cell, and once it names no region there.
    const MAP_LOADING: &str = "Loading…";

    /// See [`MAP_LOADING`].
    const MAP_INVALID: &str = "Invalid location";

    /// Pan `map` (the world-map window) east a region or so at a time and
    /// click its centre, until a click lands on a cell the grid names no
    /// region in — the line saying "Loading…" while it asks, then "Invalid
    /// location". Answers how many pans it took; each read waits up to
    /// `wait`.
    async fn click_open_water(map: &UiLocator, wait: Duration) -> Result<usize, BodyError> {
        let surface = map.test_id("worldmap-surface");
        let location = map.test_id("worldmap-location");
        for pans in 1..=60 {
            let before = location.text().await?.unwrap_or_default();
            let _dragged = surface.drag_by(-150.0, 0.0).await?;
            let _clicked = surface.click().await?;
            let after = tokio::time::timeout(wait, async {
                loop {
                    let text = location.text().await?.unwrap_or_default();
                    if text != before && text != MAP_LOADING {
                        return Ok::<_, BodyError>(text);
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(|_elapsed| {
                format!("after pan {pans} the location line stayed {before:?} or {MAP_LOADING:?}")
            })??;
            if after == MAP_INVALID {
                return Ok(pans);
            }
        }
        Err("no cell without a region within 60 pans east".into())
    }

    /// **The world map, live**: with Beta beside it, Alpha opens its world
    /// map. The map learns the region Alpha stands in by name, draws tiles
    /// from the grid's tile server, and holds an agent location that counts
    /// somebody for that region — Beta, whom both grids report and neither
    /// reports to itself. A search for the start of the region's name lists
    /// it; on OpenSim, which matches anywhere in a name, so does a search
    /// for its end (`book/src/gridspec/world-map.md`). A click on the map
    /// selects Alpha's region, one on a cell without a region reads as no
    /// place, and a search for a name no region has says "None found.".
    #[sl_e2e::stage_test]
    fn the_live_world_map_knows_the_region_and_who_is_in_it() -> Result<(), TestError> {
        /// A search text no region's name begins with or contains.
        const NO_REGION: &str = "Qzxqv";
        /// The item type of agent locations.
        const AGENT_LOCATIONS: u32 = 6;
        stage("live_world_map", &["Alpha", "Beta"]).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let beta = &stage.viewer("Beta")?;
            gather(stage, alpha, beta).await?;
            let here = alpha.agent().await?.region.ok_or("Alpha is in no region")?;
            let name = here.name.clone().ok_or("Alpha's region has no name")?;
            let cell = [
                u32::try_from(here.handle >> 32)? / 256,
                u32::try_from(here.handle & 0xFFFF_FFFF)? / 256,
            ];
            let _opened = alpha
                .menu_path(&["menu-bar-world", "menu-bar-world-map"])
                .await?;
            let last = std::sync::Mutex::new((false, false, 0_usize));
            let known = tokio::time::timeout(LIVE_WAIT, async {
                loop {
                    let map = alpha.world_map().await?;
                    let named = map
                        .regions
                        .iter()
                        .any(|region| region.grid == cell && region.name == name);
                    let somebody = map.items.iter().any(|layer| {
                        layer.grid == cell
                            && layer.kind == AGENT_LOCATIONS
                            && layer.items.iter().any(|item| item.drawn && item.extra >= 1)
                    });
                    if let Ok(mut last) = last.lock() {
                        *last = (named, somebody, map.tiles_ready);
                    }
                    if named && somebody && map.tiles_ready > 0 {
                        return Ok::<_, BodyError>(map);
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            })
            .await
            .map_err(|_elapsed| {
                format!(
                    "the world map never came to know its own region, a tile and Beta: \
                         (named, somebody, tiles ready) last read {:?}",
                    last.lock().map(|last| *last).ok()
                )
            })??;
            assert!(
                known.tile_server.is_some(),
                "tiles are drawn from a tile server the grid named"
            );

            let map = alpha.ui().window("worldmap");
            let start: String = name.chars().take(4).collect();
            let mut searches = vec![start];
            if std::env::var("SL_E2E_GRID").as_deref() == Ok("opensim") {
                let skipped = name.chars().count().saturating_sub(4);
                searches.push(name.chars().skip(skipped).collect());
            }
            for text in searches {
                let _typed = map
                    .test_id("worldmap:search")
                    .role(Role::Textbox)
                    .fill(&text)
                    .await?;
                // The map searches on Enter, never as it is typed in.
                map.test_id("worldmap:search")
                    .role(Role::Textbox)
                    .press("Enter")
                    .await?;
                let _listed = alpha
                    .expect(&map.get(Locator::role(Role::ListItem).named(&name)))
                    .timeout(LIVE_WAIT)
                    .to_be_visible()
                    .await?;
            }

            // A click on the map's centre selects Alpha's region; panned
            // east until the grid names no region under the centre, a click
            // there reads as no place.
            let _clicked = map.test_id("worldmap-surface").click().await?;
            let _here = alpha
                .expect(&map.test_id("worldmap-location"))
                .timeout(LIVE_WAIT)
                .to_contain_text(&name)
                .await?;
            let _pans = click_open_water(&map, LIVE_WAIT).await?;

            // A search no region matches says so once the grid ends it. Last,
            // since OpenSim answers it with a modal alert as well.
            let _typed = map
                .test_id("worldmap:search")
                .role(Role::Textbox)
                .fill(NO_REGION)
                .await?;
            map.test_id("worldmap:search")
                .role(Role::Textbox)
                .press("Enter")
                .await?;
            let _said = alpha
                .expect(&map.test_id("worldmap-results-none-found"))
                .timeout(LIVE_WAIT)
                .to_have_text("None found.")
                .await?;
            let rows = map.get(Locator::role(Role::ListItem)).count().await?;
            assert_eq!(rows, 0, "the rows of a search that matched nothing");
            Ok(())
        })?;
        Ok(())
    }

    /// **A profile**: Alpha opens Beta's profile from the radar. It shows
    /// Beta online and, on aditi, lists Beta's groups (the test avatars belong
    /// to some there) — on Second Life the profile is read over
    /// `AgentProfile`, which says neither, so the viewer reads both over UDP
    /// after it, as the reference does (`book/src/gridspec/profiles.md`). The
    /// fake grid serves each flavour's profile as its grid does.
    #[sl_e2e::stage_test]
    fn a_live_profile_shows_its_avatar_online_with_its_groups() -> Result<(), TestError> {
        stage("live_profile", &["Alpha", "Beta"]).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let beta = &stage.viewer("Beta")?;
            gather(stage, alpha, beta).await?;
            let beta_name = shown_name(stage, alpha, "Beta").await?;
            open_radar(alpha).await?;
            radar_menu(alpha, &beta_name, "menu-radar-view-profile").await?;
            let profile = alpha.ui().window(&format!(
                "avatar-profile#{}",
                stage.agent_id("Beta")?.uuid()
            ));
            let _born = alpha
                .expect(&profile.key("profile-birthdate"))
                .timeout(LIVE_WAIT)
                .to_be_visible()
                .await?;
            let _online = alpha
                .expect(&profile.key("profile-online"))
                .timeout(LIVE_WAIT)
                .to_be_visible()
                .await?;
            if std::env::var("SL_E2E_GRID").as_deref() == Ok("aditi") {
                let _groups = alpha
                    .expect(&profile.test_id("profile-group-row").nth(0))
                    .timeout(LIVE_WAIT)
                    .to_be_visible()
                    .await?;
            }
            Ok(())
        })?;
        Ok(())
    }

    /// The grey a group line recalled from the viewer's own transcript is
    /// drawn in (the skins' `--chat-recall`).
    const RECALL_INK: &str = "#808080";

    /// The muted green of a group line only the grid's history holds (the
    /// skins' `--chat-server-history`).
    const SERVER_HISTORY_INK: &str = "#5e8261";

    /// The rows `viewer`'s Groups tab lists now, the "no group" row among
    /// them.
    async fn listed_groups(viewer: &Viewer) -> Result<BTreeSet<String>, BodyError> {
        let window = people_tab(viewer, "people-groups-tab").await?;
        Ok(window
            .test_id("groups-row-name")
            .nodes()
            .await?
            .into_iter()
            .filter_map(|node| node.name)
            .filter(|name| !name.is_empty())
            .collect())
    }

    /// What the groups census names the group it founds and measures in
    /// (`gs census <word>`), on every grid the test avatars log in to.
    const CENSUS_GROUP_PREFIX: &str = "gs census ";

    /// The census group, which every one of `viewers`' avatars is in, once
    /// each lists it: a list read before the memberships arrive holds only
    /// the "no group" row. The avatars share leftover groups of earlier runs
    /// too, so the stage picks the census group by name, and refuses when
    /// there is not exactly one, so it never speaks in a group nobody chose
    /// for it.
    async fn shared_group(viewers: &[&Viewer]) -> Result<String, BodyError> {
        let deadline = Instant::now()
            .checked_add(LIVE_WAIT)
            .ok_or("the wait overflows the clock")?;
        loop {
            let mut shared: Option<BTreeSet<String>> = None;
            let mut each = Vec::new();
            for viewer in viewers {
                let listed = listed_groups(viewer).await?;
                each.push(listed.clone());
                shared = Some(match shared {
                    Some(so_far) => so_far.intersection(&listed).cloned().collect(),
                    None => listed,
                });
            }
            let shared: Vec<String> = shared
                .unwrap_or_default()
                .into_iter()
                .filter(|name| name.starts_with(CENSUS_GROUP_PREFIX))
                .collect();
            if let [one] = shared.as_slice() {
                return Ok(one.clone());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the avatars must share exactly one census group \
                     (\"{CENSUS_GROUP_PREFIX}…\"); they share {shared:?}, \
                     each listing {each:?}"
                )
                .into());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Of the nodes `locator` names, the one that is drawn: a conversation's
    /// pane is laid out away while another tab is shown, and keeps its nodes.
    /// The tab can be listed a frame before its pane is built, so this waits
    /// for one to be attached first.
    async fn drawn_one(viewer: &Viewer, locator: &UiLocator) -> Result<UiLocator, BodyError> {
        let nodes = viewer
            .expect(locator)
            .timeout(LIVE_WAIT)
            .to_be_attached()
            .await?;
        let index = nodes
            .iter()
            .position(|node| node.visibility == NodeVisibility::Visible)
            .ok_or_else(|| format!("none of {nodes:#?} is drawn"))?;
        Ok(locator.nth(u32::try_from(index)?))
    }

    /// Show the conversation tab of `group` in `viewer`'s Conversations
    /// window, once there is one; the window.
    async fn group_tab(viewer: &Viewer, group: &str) -> Result<UiLocator, BodyError> {
        let window = viewer.open_floater("conversations").await?;
        let tab = window.get(Locator::role(Role::Tab).name_containing(group));
        let _shown = tab.timeout(LIVE_WAIT).click().await?;
        Ok(window)
    }

    /// `viewer` opens `group`'s chat from its Groups tab, as a person does:
    /// the row, then IM.
    async fn open_group_chat(viewer: &Viewer, group: &str) -> Result<(), BodyError> {
        let window = people_tab(viewer, "people-groups-tab").await?;
        let _picked = window
            .get(Locator::test_id("groups-row-name").named(group))
            .click()
            .await?;
        let _im = window.button_key("groups-action-im").click().await?;
        Ok(())
    }

    /// `viewer` says `line` in `group`'s open chat.
    async fn say_in_group(viewer: &Viewer, group: &str, line: &str) -> Result<(), BodyError> {
        let window = group_tab(viewer, group).await?;
        let field = drawn_one(viewer, &window.test_id("conversations-im-input:field")).await?;
        let _typed = field.fill(line).await?;
        field.press("Enter").await?;
        Ok(())
    }

    /// The colour `viewer` draws the transcript text holding `line` in, on
    /// `group`'s tab, once `accept` takes it: the history bands land after
    /// the live line that opened the tab, whichever reply comes first.
    async fn group_line_ink(
        viewer: &Viewer,
        group: &str,
        line: &str,
        accept: impl Fn(&str) -> bool + Send + Sync,
    ) -> Result<String, BodyError> {
        let window = group_tab(viewer, group).await?;
        let text = window.get(Locator::role(Role::Text).name_containing(line));
        let mut last = None;
        let deadline = Instant::now()
            .checked_add(LIVE_WAIT)
            .ok_or("the wait overflows the clock")?;
        while Instant::now() < deadline {
            let shown = viewer
                .expect(&text)
                .timeout(LIVE_WAIT)
                .to_be_attached()
                .await?;
            if let [node] = shown.as_slice()
                && let Some(ink) = &node.color
                && accept(ink)
            {
                return Ok(ink.clone());
            }
            last = Some(
                shown
                    .iter()
                    .map(|node| (node.name.clone(), node.color.clone()))
                    .collect::<Vec<_>>(),
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(format!("{line:?} was never drawn as wanted: last {last:?}").into())
    }

    /// **Group chat history, live**: in the census group, Beta says a line
    /// Alpha hears, another while Alpha is logged out, and a third once Alpha
    /// is back, which opens Alpha's group tab. Gamma stays in the session
    /// throughout: Second Life neither broadcasts nor keeps a line said to a
    /// session with one participant left ("You are the only participant in
    /// this IM session"). The tab draws
    /// the first from Alpha's own transcript in grey and, on Second Life, the
    /// second from the grid's `fetch history` in muted green; the third is a
    /// live line, in neither. OpenSim has no history to fetch, so nothing on
    /// it is green (`book/src/gridspec/chat.md` § Server history).
    #[sl_e2e::stage_test]
    fn a_live_group_tab_draws_recalled_fetched_and_live_lines_apart() -> Result<(), TestError> {
        stage("live_group_history", &["Alpha", "Beta", "Gamma"])
            .needs(Need::LiveGrid(
                "a grid with group chat (server-fake-grid-group-chat)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                let gamma = &stage.viewer("Gamma")?;
                let group = shared_group(&[alpha, beta, gamma]).await?;
                // A run's own lines: an earlier run's are in both transcripts.
                let run = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs();
                let recalled = format!("recalled line {run}");
                let fetched = format!("fetched line {run}");
                let live = format!("live line {run}");

                open_group_chat(beta, &group).await?;
                say_in_group(beta, &group, &recalled).await?;
                let _heard = group_line_ink(alpha, &group, &recalled, |_ink| true).await?;
                let _joined = group_line_ink(gamma, &group, &recalled, |_ink| true).await?;

                stage.log_out_viewer("Alpha").await?;
                say_in_group(beta, &group, &fetched).await?;
                let alpha = &stage.log_in_again("Alpha").await?;
                say_in_group(beta, &group, &live).await?;

                let live_ink = group_line_ink(alpha, &group, &live, |_ink| true).await?;
                assert!(
                    live_ink != RECALL_INK && live_ink != SERVER_HISTORY_INK,
                    "the live line is in no history band: {live_ink}"
                );
                let _grey =
                    group_line_ink(alpha, &group, &recalled, |ink| ink == RECALL_INK).await?;
                if stage.on_grid() == Grid::Aditi {
                    let _green =
                        group_line_ink(alpha, &group, &fetched, |ink| ink == SERVER_HISTORY_INK)
                            .await?;
                } else {
                    let window = group_tab(alpha, &group).await?;
                    let green: Vec<_> = window
                        .role(Role::Text)
                        .nodes()
                        .await?
                        .into_iter()
                        .filter(|node| node.color.as_deref() == Some(SERVER_HISTORY_INK))
                        .collect();
                    assert!(
                        green.is_empty(),
                        "nothing is fetched on OpenSim: {green:#?}"
                    );
                }
                Ok(())
            })?;
        Ok(())
    }

    /// The template a group notice's card reports as.
    const GROUP_NOTICE: &str = "GroupNotice";

    /// `viewer` opens `group`'s profile from its Groups tab, as a person
    /// does (the row, then Info), and shows its Notices tab; the profile's
    /// window.
    async fn open_group_notices(viewer: &Viewer, group: &str) -> Result<UiLocator, BodyError> {
        let window = people_tab(viewer, "people-groups-tab").await?;
        let _picked = window
            .get(Locator::test_id("groups-row-name").named(group))
            .click()
            .await?;
        let _info = window.button_key("groups-action-info").click().await?;
        let floater = tokio::time::timeout(LIVE_WAIT, async {
            loop {
                let opened = viewer
                    .ui()
                    .role(Role::Window)
                    .nodes()
                    .await?
                    .into_iter()
                    .find_map(|node| {
                        node.test_id.and_then(|id| {
                            id.strip_prefix("floater:")
                                .filter(|floater| floater.starts_with("group-profile#"))
                                .map(str::to_owned)
                        })
                    });
                if let Some(floater) = opened {
                    return Ok::<_, BodyError>(floater);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .map_err(|_elapsed| format!("{group:?}'s profile never opened"))??;
        let profile = viewer.ui().window(&floater);
        let _shown = profile
            .get(Locator::role(Role::Tab).name_key("group-profile-tab-notices"))
            .timeout(LIVE_WAIT)
            .click()
            .await?;
        Ok(profile)
    }

    /// Whether `first`'s profile window, rather than `second`'s, offers to
    /// compose a notice, once either does: only a member with the power to
    /// send notices gets the subject field. Which of the two test avatars
    /// founded the census group depends on the units a run was given.
    async fn first_posts_notices(first: &UiLocator, second: &UiLocator) -> Result<bool, BodyError> {
        let field = |profile: &UiLocator| profile.test_id("group-notice-subject:field");
        tokio::time::timeout(LIVE_WAIT, async {
            loop {
                if field(first).count().await? > 0 {
                    return Ok::<_, BodyError>(true);
                }
                if field(second).count().await? > 0 {
                    return Ok(false);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await
        .map_err(|_elapsed| "neither avatar may send notices to the census group")?
    }

    /// The group notices `viewer` shows a card for.
    async fn shown_group_notices(viewer: &Viewer) -> Result<Vec<String>, BodyError> {
        Ok(viewer
            .notifications()
            .await?
            .into_iter()
            .filter(|notification| notification.live && notification.template == GROUP_NOTICE)
            .map(|notification| notification.text)
            .collect())
    }

    /// Answer every group notice card `viewer` shows, a run's leftovers
    /// among them, so the next card is the only one.
    async fn answer_group_notices(viewer: &Viewer) -> Result<(), BodyError> {
        let ok = viewer.ui().test_id("group-notice-button:OK");
        for _card in 0..20 {
            if shown_group_notices(viewer).await?.is_empty() {
                return Ok(());
            }
            let _answered = ok.nth(0).click().await?;
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err("the group notice cards kept coming".into())
    }

    /// **A group notice** ([[test-group-notice]]): in the census group,
    /// whichever of Alpha and Beta may send notices posts one from the group
    /// profile's Notices tab. The other gets its card, both notice lists name
    /// it, and the other reads its message by selecting it there, which asks
    /// the grid for the stored notice rather than the card it was shown. The
    /// compose fields are emptied once it is sent, as the reference empties
    /// them.
    async fn a_group_notice_goes_round(stage: &Stage) -> Result<(), BodyError> {
        let alpha = &stage.viewer("Alpha")?;
        let beta = &stage.viewer("Beta")?;
        let group = shared_group(&[alpha, beta]).await?;
        // A run's own notice: an earlier run's are in the lists.
        let run = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let subject = format!("notice {run}");
        let message = format!("Posted by the notice stage, run {run}.");

        let alpha_profile = open_group_notices(alpha, &group).await?;
        let beta_profile = open_group_notices(beta, &group).await?;
        let (poster, posted_from, member, member_profile) =
            if first_posts_notices(&alpha_profile, &beta_profile).await? {
                (alpha, &alpha_profile, beta, &beta_profile)
            } else {
                (beta, &beta_profile, alpha, &alpha_profile)
            };
        answer_group_notices(member).await?;

        let subject_field = posted_from.test_id("group-notice-subject:field");
        let message_field = posted_from.test_id("group-notice-message:field");
        let _typed = subject_field.fill(&subject).await?;
        let _written = message_field.fill(&message).await?;
        let _sent = posted_from.button_key("group-notice-send").click().await?;

        let card = tokio::time::timeout(LIVE_WAIT, async {
            loop {
                if let Some(text) = shown_group_notices(member)
                    .await?
                    .into_iter()
                    .find(|text| text.contains(&subject))
                {
                    return Ok::<_, BodyError>(text);
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await
        .map_err(|_elapsed| format!("the notice {subject:?} never reached the member"))??;
        let _shown = member
            .expect(
                &member
                    .ui()
                    .locator(Locator::role(Role::Text).name_containing(&message)),
            )
            .timeout(WAIT)
            .to_be_visible()
            .await
            .map_err(|error| format!("the card {card:?} does not show its message: {error}"))?;
        let ok = member.ui().test_id("group-notice-button:OK");
        let _answered = ok.click().await?;
        let _closed = member.expect(&ok).to_be_detached().await?;

        for field in [&subject_field, &message_field] {
            let emptied = tokio::time::timeout(WAIT, async {
                loop {
                    let values: Vec<_> = field
                        .nodes()
                        .await?
                        .into_iter()
                        .map(|node| node.value)
                        .collect();
                    if values.iter().all(|value| {
                        value
                            .as_ref()
                            .is_none_or(|value| *value == NodeValue::Text(String::new()))
                    }) {
                        return Ok::<_, BodyError>(());
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            })
            .await;
            emptied.map_err(|_elapsed| "a compose field kept the sent notice")??;
        }

        let listed = |profile: &UiLocator| {
            profile
                .test_id("group-notices:table")
                .get(Locator::role(Role::ListItem).name_containing(&subject))
        };
        let _posted = poster
            .expect(&listed(posted_from))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        let row = listed(member_profile);
        let _received = member
            .expect(&row)
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        let _selected = row.click().await?;
        let _read = member
            .expect(
                &member_profile
                    .test_id("group-notice-body")
                    .get(Locator::role(Role::Text).name_containing(&message)),
            )
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        // Reading a stored notice raises no card of its own.
        assert!(
            shown_group_notices(member).await?.is_empty(),
            "reading the stored notice raised a card"
        );
        Ok(())
    }

    /// The fake grid's stand-in for the census group, which Alpha founded and
    /// Beta is in.
    const FAKE_CENSUS_GROUP: u128 = 0x6E0_0000_0000_0000_0000_0000_0000_CE45;

    /// **A group notice, on the fake grid**, in a census group Alpha founded.
    #[sl_e2e::stage_test]
    fn a_group_notice_reaches_the_other_member_and_both_lists() -> Result<(), TestError> {
        stage("group_notice", &["Alpha", "Beta"])
            .configure_grid(|grid| {
                grid.group(GroupConfig {
                    group_id: GroupKey::from(Uuid::from_u128(FAKE_CENSUS_GROUP)),
                    name: format!("{CENSUS_GROUP_PREFIX}fake"),
                    charter: String::new(),
                    founder: (FIRST_NAME.to_owned(), "Alpha".to_owned()),
                    members: vec![(FIRST_NAME.to_owned(), "Beta".to_owned())],
                })
            })
            .run(a_group_notice_goes_round)?;
        Ok(())
    }

    /// **A group notice, live**, in the census group of the test avatars.
    #[sl_e2e::stage_test]
    fn a_live_group_notice_reaches_the_other_member_and_both_lists() -> Result<(), TestError> {
        stage("live_group_notice", &["Alpha", "Beta"])
            .needs(Need::LiveGrid(
                "a census group both avatars are in (the groups census founds it)",
            ))
            .run(a_group_notice_goes_round)?;
        Ok(())
    }

    /// The ad-hoc conference `viewer` holds, once it holds one: the id its
    /// tab and transcript are keyed by.
    async fn held_conference(viewer: &Viewer) -> Result<Uuid, BodyError> {
        let held = tokio::time::timeout(LIVE_WAIT, async {
            loop {
                let conferences: Vec<Uuid> = viewer
                    .conversations()
                    .await?
                    .into_iter()
                    .filter_map(|readout| match readout.conversation {
                        ConversationRef::Conference(id) => Some(id),
                        ConversationRef::Nearby
                        | ConversationRef::Direct(_)
                        | ConversationRef::Group(_) => None,
                    })
                    .collect();
                match conferences.as_slice() {
                    [] => tokio::time::sleep(Duration::from_millis(250)).await,
                    [one] => return Ok::<_, BodyError>(*one),
                    several => {
                        return Err(format!("several conferences: {several:?}").into());
                    }
                }
            }
        })
        .await
        .map_err(|_elapsed| "no conference was ever held")??;
        Ok(held)
    }

    /// `viewer` says `line` in the conference `id`, from its own tab.
    async fn say_in_conference(viewer: &Viewer, id: Uuid, line: &str) -> Result<(), BodyError> {
        let window = viewer.open_floater("conversations").await?;
        let _shown = window
            .test_id(&format!("conversations-tab:conference:{id}"))
            .timeout(LIVE_WAIT)
            .click()
            .await?;
        let field = drawn_one(viewer, &window.test_id("conversations-im-input:field")).await?;
        let _typed = field.fill(line).await?;
        field.press("Enter").await?;
        Ok(())
    }

    /// Wait until `viewer`'s transcript of the conference `id` holds `line`.
    async fn hears_in_conference(viewer: &Viewer, id: Uuid, line: &str) -> Result<(), BodyError> {
        let _heard = viewer
            .expect_state(Probe::Conversations)
            .timeout(LIVE_WAIT)
            .to_include(json!([{
                "conversation": { "kind": "conference", "id": id },
                "lines": [{ "text": line }],
            }]))
            .await?;
        Ok(())
    }

    /// **An ad-hoc conference, started from the radar**
    /// ([[viewer-conference-start-ui]]): Alpha `Ctrl`-clicks Beta's and
    /// Gamma's rows into one selection and picks IM, which starts one
    /// conference with both rather than two one-to-one sessions. The grid
    /// gives the session an id of its own and says so in its start reply,
    /// and Alpha's tab moves onto it; Alpha's first line invites both
    /// invitees into that one session, which each joins without a click, and
    /// Beta's answer from its own tab reaches Alpha and Gamma. OpenSim holds
    /// no ad-hoc conference.
    #[sl_e2e::stage_test]
    fn a_conference_started_from_the_radar_reaches_both_invitees() -> Result<(), TestError> {
        stage("radar_conference", &["Alpha", "Beta", "Gamma"])
            .needs(Need::SecondLifeLike(
                "an ad-hoc conference, which OpenSim's groups module does not hold",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                let gamma = &stage.viewer("Gamma")?;
                gather(stage, alpha, beta).await?;
                gather_one(stage, alpha, gamma, "Gamma").await?;
                let beta_name = shown_name(stage, alpha, "Beta").await?;
                let gamma_name = shown_name(stage, alpha, "Gamma").await?;
                // A run's own lines: an earlier run's are in the transcripts.
                let run = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs();
                let opening = format!("conference opening {run}");
                let answer = format!("conference answer {run}");

                open_radar(alpha).await?;
                for name in [&beta_name, &gamma_name] {
                    let _listed = alpha
                        .expect(&radar_row(alpha, name))
                        .timeout(LIVE_WAIT)
                        .to_be_visible()
                        .await?;
                }
                let _first = radar_row(alpha, &beta_name).click().await?;
                let _both = radar_row(alpha, &gamma_name)
                    .click_holding(HeldModifiers::Ctrl)
                    .await?;
                radar_menu(alpha, &gamma_name, "menu-radar-im").await?;
                let _closed = alpha
                    .ui()
                    .window(RADAR)
                    .test_id("floater-button:close")
                    .click()
                    .await?;

                // The grid's start reply re-keys the session; a line said
                // before it would go to an id the grid does not know.
                let started = tokio::time::timeout(LIVE_WAIT, async {
                    while logged(alpha, LogStream::Event, "ChatSessionStarted").await? == 0 {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    Ok::<_, BodyError>(())
                })
                .await;
                started.map_err(|_elapsed| "the grid never answered the conference's start")??;
                let session = held_conference(alpha).await?;
                let replied = alpha
                    .events_from_start()
                    .read(&[LogStream::Event])
                    .await?
                    .iter()
                    .any(|entry| {
                        entry.kind == "ChatSessionStarted"
                            && entry.detail.contains(&session.to_string())
                    });
                assert!(
                    replied,
                    "Alpha's conference {session} is the one the grid's start reply named"
                );
                assert_eq!(
                    logged(alpha, LogStream::Event, "ChatSessionStarted").await?,
                    1,
                    "one conference was started, not a session per invitee"
                );

                say_in_conference(alpha, session, &opening).await?;
                hears_in_conference(beta, session, &opening).await?;
                hears_in_conference(gamma, session, &opening).await?;
                assert_eq!(held_conference(beta).await?, session, "Beta's session");
                assert_eq!(held_conference(gamma).await?, session, "Gamma's session");

                say_in_conference(beta, session, &answer).await?;
                hears_in_conference(alpha, session, &answer).await?;
                hears_in_conference(gamma, session, &answer).await?;
                Ok(())
            })?;
        Ok(())
    }

    /// The touch-handling wall the window-click test stands behind Alpha's
    /// windows.
    const TOUCH_WALL: &str = "E2E Touch Wall";

    /// Its region-local id, clear of the stock scene's.
    const TOUCH_WALL_LOCAL_ID: u32 = 0x7E58;

    /// The wall's edge, in metres: the largest prim either grid builds.
    const TOUCH_WALL_SIZE: f32 = 64.0;

    /// How far ahead of the avatar the wall's near face stands.
    const TOUCH_WALL_AHEAD: f32 = 5.0;

    /// Stand a box of [`TOUCH_WALL_SIZE`] a side ahead of Alpha, on the axis
    /// its camera looks along, so the box fills Alpha's view: whatever a
    /// window covers, the box is behind it. Owned by somebody else and
    /// flagged as a prim whose script takes touches, so a click that reaches
    /// it is an `ObjectGrab` the grid hears.
    async fn stand_touch_wall(stage: &Stage, alpha: &Viewer) -> Result<(), BodyError> {
        let readout = alpha.agent().await?;
        let spot = readout.position.ok_or("Alpha has no position")?;
        let eye = readout.camera_eye.ok_or("Alpha has no camera")?;
        let (ahead_x, ahead_y) = (spot[0] - eye[0], spot[1] - eye[1]);
        // An axis-aligned box covers the view only when the camera looks
        // along one of its axes; the stage's camera does, looking along the
        // avatar's heading.
        let length = ahead_x.hypot(ahead_y);
        let (along, sign) = if ahead_x.abs() >= ahead_y.abs() {
            (0_usize, ahead_x.signum())
        } else {
            (1_usize, ahead_y.signum())
        };
        let dominant = ahead_x.abs().max(ahead_y.abs());
        if length < 0.5 || dominant < 0.9 * length {
            return Err(format!(
                "Alpha's camera at {eye:?} does not look along an axis at {spot:?}: \
                 the wall would not fill its view"
            )
            .into());
        }
        let mut centre = spot;
        let offset = sign * (TOUCH_WALL_AHEAD + TOUCH_WALL_SIZE * 0.5);
        if let Some(coordinate) = centre.get_mut(along) {
            *coordinate += offset;
        }
        let agent = stage.agent("Alpha").await?;
        let now = agent.now();
        let [x, y, z] = centre;
        let mut wall = sl_fake_grid::world::box_prim(
            RegionLocalObjectId(TOUCH_WALL_LOCAL_ID),
            sl_proto::ObjectKey::from(Uuid::from_u128(0x7E58_0B1E)),
            AgentKey::from(Uuid::from_u128(0x7E58_0A11)),
            Vector { x, y, z },
            Vector {
                x: TOUCH_WALL_SIZE,
                y: TOUCH_WALL_SIZE,
                z: TOUCH_WALL_SIZE,
            },
        );
        wall.update_flags = sl_proto::prim_flags::SCRIPTED | sl_proto::prim_flags::HANDLE_TOUCH;
        let mut properties = sl_fake_grid::world::default_object_properties(&wall);
        properties.name = TOUCH_WALL.to_owned();
        wall.properties = Some(properties);
        agent
            .with_world(|world, sim| {
                world.objects.push(wall.clone());
                sl_fake_grid::world::send_objects(sim, &[wall], now)
            })
            .await
            .map_err(|error| format!("standing the touch wall: {error}"))?;
        let _drawn = alpha
            .world()
            .object_named(TOUCH_WALL)
            .timeout(WAIT)
            .node()
            .await?;
        Ok(())
    }

    /// The grabs of the touch wall the grid has heard since `heard` was
    /// last drained.
    fn wall_grabs(heard: &mut broadcast::Receiver<ServerEvent>) -> Result<usize, BodyError> {
        let mut grabs = 0_usize;
        loop {
            match heard.try_recv() {
                Ok(ServerEvent::ObjectGrabbed(grab))
                    if grab.local_id == RegionLocalObjectId(TOUCH_WALL_LOCAL_ID) =>
                {
                    grabs = grabs.saturating_add(1);
                }
                Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(broadcast::error::TryRecvError::Empty) => return Ok(grabs),
                Err(error) => return Err(format!("the grid's event stream: {error}").into()),
            }
        }
    }

    /// **A click on a window is the window's alone**
    /// ([[viewer-ui-click-also-touches-the-world]]): with a touch-handling
    /// wall filling the view behind Alpha's windows, the clicks the radar
    /// conference test makes — a radar row, a `Ctrl`-click on it, the row
    /// menu's IM, the conversation's tab and its input field, a window's
    /// close button — each work their window and none of them touches the
    /// wall. A click on the wall itself, where no window covers it, does:
    /// the wall was there to be touched.
    #[sl_e2e::stage_test]
    fn a_click_on_a_window_never_touches_the_world_behind_it() -> Result<(), TestError> {
        stage("window_click_touch", &["Alpha", "Beta"])
            .needs(Need::GridControl)
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                gather(stage, alpha, beta).await?;
                let beta_name = shown_name(stage, alpha, "Beta").await?;
                stand_touch_wall(stage, alpha).await?;
                let mut heard = stage.agent("Alpha").await?.events();

                open_radar(alpha).await?;
                let _listed = alpha
                    .expect(&radar_row(alpha, &beta_name))
                    .timeout(WAIT)
                    .to_be_visible()
                    .await?;
                let _selected = radar_row(alpha, &beta_name).click().await?;
                let _toggled = radar_row(alpha, &beta_name)
                    .click_holding(HeldModifiers::Ctrl)
                    .await?;
                radar_menu(alpha, &beta_name, "menu-radar-im").await?;
                let _closed = alpha
                    .ui()
                    .window(RADAR)
                    .test_id("floater-button:close")
                    .click()
                    .await?;
                let window = alpha.open_floater("conversations").await?;
                let beta_id = stage.agent_id("Beta")?;
                let _shown = window
                    .test_id(&format!("conversations-tab:direct:{}", beta_id.uuid()))
                    .timeout(WAIT)
                    .click()
                    .await?;
                let field =
                    drawn_one(alpha, &window.test_id("conversations-im-input:field")).await?;
                let _focused = field.click().await?;
                let _conversations_closed = window.test_id("floater-button:close").click().await?;
                // A world pick answers a frame or two after its press: give
                // the last click's time to reach the grid.
                tokio::time::sleep(Duration::from_secs(2)).await;
                let leaked = wall_grabs(&mut heard)?;

                let _touched = alpha
                    .world()
                    .object_named(TOUCH_WALL)
                    .timeout(WAIT)
                    .touch()
                    .await?;
                let reached = grid_hears(&mut heard, "touch of the wall", |event| {
                    matches!(
                        event,
                        ServerEvent::ObjectGrabbed(grab)
                            if grab.local_id == RegionLocalObjectId(TOUCH_WALL_LOCAL_ID)
                    )
                })
                .await;
                assert_eq!(leaked, 0, "the window clicks touched the wall behind them");
                let _reached = reached?;
                Ok(())
            })?;
        Ok(())
    }

    /// The prim the two editors fight over.
    const CONTESTED: &str = "E2E Contested Prim";

    /// The event a selected prim's record arrives as.
    const PROPERTIES: &str = "ObjectProperties";

    /// How long after the two renames the contest stage counts the records
    /// each editor is sent unasked.
    const TOLD_WITHIN: Duration = Duration::from_secs(5);

    /// **Two residents, live**: Alpha offers Beta friendship with a message
    /// from the radar, Beta sees the message and accepts, and each lists the
    /// other. Alpha's edit-objects grant (confirmed) ticks Beta's "You can
    /// edit" box. With it, both rename one prim of Alpha's at once; nothing
    /// arbitrates and nobody is told (OpenSim), but a fresh read in either
    /// viewer returns the one name the grid kept — one of the two writes.
    /// Beta's toggling the map right turns Alpha's box with it; Alpha's
    /// revoke clears Beta's; and parting leaves neither list naming the
    /// other.
    ///
    /// On aditi Alpha first teleports to the Morris sandbox the seated
    /// crossing builds in, as aditi logs it in wherever the last stage left
    /// it, often on land where nobody may build, and Beta is brought to it.
    #[sl_e2e::stage_test]
    fn two_residents_befriend_trade_rights_and_contest_one_prim() -> Result<(), TestError> {
        stage("live_friendship", &["Alpha", "Beta"])
            .needs(Need::LiveGrid(
                "a friend's edit right letting it edit the granter's prim \
                 (server-fake-grid-friend-edit-rights)",
            ))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                if stage.on_grid() == Grid::Aditi {
                    objects::arrived(alpha).await?;
                    sit::teleport_to(alpha, sit::build_spot(stage)).await?;
                }
                gather(stage, alpha, beta).await?;
                let beta_name = shown_name(stage, alpha, "Beta").await?;
                let alpha_name = shown_name(stage, beta, "Alpha").await?;
                unfriend(alpha, &beta_name).await?;
                let _alpha_gone = beta
                    .expect(&friend_row(
                        &people_tab(beta, "people-friends-tab").await?,
                        &alpha_name,
                    ))
                    .timeout(LIVE_WAIT)
                    .to_be_detached()
                    .await?;
                undoing_on_failure(
                    befriend_trade_rights_and_part(stage, alpha, beta, &beta_name, &alpha_name),
                    async || unfriend(&stage.viewer("Alpha")?, &beta_name).await,
                )
                .await
            })?;
        Ok(())
    }

    /// The friendship test's grid changes, from no friendship: Alpha offers,
    /// Beta accepts, the two trade rights and contest a prim, and Alpha ends
    /// the friendship.
    async fn befriend_trade_rights_and_part(
        stage: &Stage,
        alpha: &Viewer,
        beta: &Viewer,
        beta_name: &str,
        alpha_name: &str,
    ) -> Result<(), BodyError> {
        open_radar(alpha).await?;
        let _seen = alpha
            .expect(&radar_row(alpha, beta_name))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        radar_menu(alpha, beta_name, "menu-radar-add-friend").await?;
        let _message = alpha
            .ui()
            .test_id("toast-input:field")
            .fill(OFFER_MESSAGE)
            .await?;
        let _offered = alpha.ui().test_id("toast-button:Offer").click().await?;
        // The radar sits over the Conversations window.
        let _radar_closed = alpha
            .ui()
            .window(RADAR)
            .test_id("floater-button:close")
            .click()
            .await?;
        // An offer a failed run left behind arrives too, stored
        // offline: every card of Alpha's is accepted.
        let _told = beta
            .expect(
                &beta
                    .ui()
                    .locator(Locator::role(Role::Text).name_containing(OFFER_MESSAGE))
                    .nth(0),
            )
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        // A card names its sender as the grid does: by account name.
        accept_every_offer(beta, &stage.login_details("Alpha")?.name).await?;

        let alpha_friends = people_tab(alpha, "people-friends-tab").await?;
        let _listed = alpha
            .expect(&friend_row(&alpha_friends, beta_name))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;
        let beta_friends = people_tab(beta, "people-friends-tab").await?;
        let _listed_back = beta
            .expect(&friend_row(&beta_friends, alpha_name))
            .timeout(LIVE_WAIT)
            .to_be_visible()
            .await?;

        let grant = |window: &UiLocator, name: &str, key: &str| {
            friend_row(window, name).get(Locator::role(Role::Checkbox).name_key(key))
        };
        let _asked = grant(&alpha_friends, beta_name, "people-right-granted-edit")
            .click()
            .await?;
        let _granted = confirm_button(alpha, "people-grant-confirm-yes")
            .click()
            .await?;
        let may_edit = grant(&beta_friends, alpha_name, "people-right-received-edit");
        let _may_edit = beta
            .expect(&may_edit)
            .timeout(LIVE_WAIT)
            .to_be_checked()
            .await?;

        contest_one_prim(stage, alpha, beta).await?;

        let alpha_friends = people_tab(alpha, "people-friends-tab").await?;
        let beta_friends = people_tab(beta, "people-friends-tab").await?;
        // A new friendship starts with "see online" alone on OpenSim
        // and with the map too on the fake grid: whichever Beta's box
        // says, Beta's click turns it round and Alpha's mirror follows.
        let beta_map = grant(&beta_friends, alpha_name, "people-right-granted-map");
        let mapped = beta_map.is_checked().await?;
        let _toggled = beta_map.click().await?;
        let alpha_map = alpha.expect(&grant(
            &alpha_friends,
            beta_name,
            "people-right-received-map",
        ));
        let _followed = if mapped {
            alpha_map.timeout(LIVE_WAIT).to_be_unchecked().await?
        } else {
            alpha_map.timeout(LIVE_WAIT).to_be_checked().await?
        };
        let _revoked = grant(&alpha_friends, beta_name, "people-right-granted-edit")
            .click()
            .await?;
        let _edit_gone = beta
            .expect(&grant(
                &beta_friends,
                alpha_name,
                "people-right-received-edit",
            ))
            .timeout(LIVE_WAIT)
            .to_be_unchecked()
            .await?;

        unfriend(alpha, beta_name).await?;
        let _parted = beta
            .expect(&friend_row(&beta_friends, alpha_name))
            .timeout(LIVE_WAIT)
            .to_be_detached()
            .await?;
        Ok(())
    }

    /// Alpha rezzes a prim beside itself and names it; Alpha and Beta select
    /// it and rename it at once; a fresh selection in each viewer then shows
    /// the same name, whichever write the grid kept, and Alpha deletes the
    /// prim.
    async fn contest_one_prim(
        stage: &Stage,
        alpha: &Viewer,
        beta: &Viewer,
    ) -> Result<(), BodyError> {
        // The Conversations windows would cover the world.
        for viewer in [alpha, beta] {
            let _closed = viewer
                .ui()
                .window("conversations")
                .test_id("floater-button:close")
                .click()
                .await?;
        }
        alpha.press("Escape").await?;
        alpha.press("Ctrl+B").await?;
        let build = alpha.ui().window("build-tools");
        // A name of this run's own: a run that failed half-way leaves its
        // prim on the grid.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("the clock: {error}"))?
            .as_secs();
        let contested = format!("{CONTESTED} {stamp}");
        // On the ground beside Alpha, in the region it stands in, which on
        // aditi is wherever the last run left it, by a border at times.
        let _spot = objects::place_a_prim(stage, alpha, &build, None).await?;
        let alpha_field = build.test_id("build-name:field");
        let _named = alpha_field.fill(&contested).await?;
        alpha_field.press("Enter").await?;
        // The rez leaves the new prim selected: that is how it is known, not
        // by a name a property reply has to bring.
        let selected = alpha.selection().await?;
        let [prim] = selected.as_slice() else {
            return Err(format!("the rez left {selected:?} selected").into());
        };
        let prim_id = prim.full_id;

        beta.press("Escape").await?;
        beta.press("Ctrl+B").await?;
        let beta_build = beta.ui().window("build-tools");
        // The window opens on Create with nothing selected; a click there
        // would rez rather than select.
        let _move = beta_build
            .get(Locator::role(Role::Radio).name_key("build-tool-move"))
            .click()
            .await?;
        let _picked = beta
            .world()
            .locator(sl_automation_proto::WorldLocator::full_id(prim_id))
            .timeout(LIVE_WAIT)
            .select()
            .await?;
        let _beta_general = beta_build
            .get(Locator::role(Role::Tab).name_key("build-tab-general"))
            .click()
            .await?;
        let beta_field = beta_build.test_id("build-name:field");
        let _beta_sees = beta
            .expect(&beta_field)
            .timeout(LIVE_WAIT)
            .to_have_text(&contested)
            .await?;

        let alpha_says = format!("{contested} (Alpha)");
        let beta_says = format!("{contested} (Beta)");
        let _typed = alpha_field.fill(&alpha_says).await?;
        let _beta_typed = beta_field.fill(&beta_says).await?;
        let told_before = (
            logged(alpha, LogStream::Event, PROPERTIES).await?,
            logged(beta, LogStream::Event, PROPERTIES).await?,
        );
        let (alpha_sent, beta_sent) =
            tokio::join!(alpha_field.press("Enter"), beta_field.press("Enter"));
        alpha_sent?;
        beta_sent?;
        // Who the grid tells of the renames, unasked: recorded, not checked,
        // as the grids differ (OpenSim tells nobody).
        tokio::time::sleep(TOLD_WITHIN).await;
        let told = (
            logged(alpha, LogStream::Event, PROPERTIES)
                .await?
                .saturating_sub(told_before.0),
            logged(beta, LogStream::Event, PROPERTIES)
                .await?
                .saturating_sub(told_before.1),
        );
        tracing::info!(
            alpha = told.0,
            beta = told.1,
            "object properties each editor was sent within {TOLD_WITHIN:?} of the renames"
        );

        // Nothing tells either window what the grid kept (OpenSim's rename
        // tells nobody, not even the writer): each re-reads by selecting the
        // prim afresh — Escape drops the field's focus, a second Escape the
        // selection — and both then show the one name the grid holds.
        for viewer in [alpha, beta] {
            viewer.press("Escape").await?;
            viewer.press("Escape").await?;
            let _reread = viewer
                .world()
                .locator(sl_automation_proto::WorldLocator::full_id(prim_id))
                .timeout(LIVE_WAIT)
                .select()
                .await?;
        }
        let last_seen = std::sync::Mutex::new((None, None));
        let settled = tokio::time::timeout(LIVE_WAIT, async {
            loop {
                let seen_by_alpha = alpha_field.value().await?;
                let seen_by_beta = beta_field.value().await?;
                if seen_by_alpha == seen_by_beta {
                    return Ok::<_, BodyError>(seen_by_alpha);
                }
                if let Ok(mut last) = last_seen.lock() {
                    *last = (seen_by_alpha, seen_by_beta);
                }
            }
        })
        .await
        .map_err(|_elapsed| {
            format!(
                "the two editors never agreed on the prim's name: (Alpha, Beta) show {:?}",
                last_seen.lock().map(|last| last.clone()).ok()
            )
        })??;
        let survivor = match settled {
            Some(sl_automation_proto::NodeValue::Text(name)) => name,
            other => return Err(format!("the name field reads {other:?}").into()),
        };
        assert!(
            survivor == alpha_says || survivor == beta_says,
            "the survivor is one of the two writes: {survivor:?}"
        );
        tracing::info!(survivor, "the grid kept one rename");

        beta.press("Ctrl+B").await?;
        // Alpha has the prim selected again, and the world the keyboard.
        alpha.press("Delete").await?;
        let _gone = alpha
            .expect_world(
                &alpha
                    .world()
                    .locator(sl_automation_proto::WorldLocator::full_id(prim_id)),
            )
            .timeout(LIVE_WAIT)
            .to_be_detached()
            .await?;
        alpha.press("Ctrl+B").await?;
        Ok(())
    }

    /// **Typing, live**: Alpha's draft shows on Beta's radar as a `T`, and
    /// Beta hears Alpha's typing animation.
    #[sl_e2e::stage_test]
    fn a_resident_sees_another_type() -> Result<(), TestError> {
        stage("live_typing", &["Alpha", "Beta"]).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let beta = &stage.viewer("Beta")?;
            gather(stage, alpha, beta).await?;
            let alpha_name = shown_name(stage, beta, "Alpha").await?;
            open_radar(beta).await?;
            let row = radar_row(beta, &alpha_name);
            let _seen = beta.expect(&row).timeout(LIVE_WAIT).to_be_visible().await?;
            let bar = alpha.ui().test_id("nearby-chat-bar").role(Role::Textbox);
            let _typed = bar.fill("a thought in progress").await?;
            let _typing = beta
                .expect(&status_text(&row))
                .timeout(LIVE_WAIT)
                .to_contain_text("T")
                .await?;
            let alpha_id = stage.agent_id("Alpha")?.uuid().to_string();
            let animated = tokio::time::timeout(LIVE_WAIT, async {
                loop {
                    let heard = beta
                        .events_from_start()
                        .read(&[LogStream::Event])
                        .await?
                        .iter()
                        .any(|entry| {
                            entry.kind == "AvatarAnimation"
                                && entry.detail.contains(&alpha_id)
                                && entry.detail.contains(&TYPE_ANIMATION.to_string())
                        });
                    if heard {
                        return Ok::<_, BodyError>(());
                    }
                }
            })
            .await;
            let _cleared = bar.fill("").await?;
            animated.map_err(|_elapsed| "Beta never heard Alpha's typing animation")??;
            Ok(())
        })?;
        Ok(())
    }

    /// **The published bake, seen**: on OpenSim, where each viewer bakes its
    /// own avatar, the bakes Alpha's own viewer drapes it in are the ones
    /// Beta is told about.
    #[sl_e2e::stage_test]
    fn another_viewer_sees_the_published_bake() -> Result<(), TestError> {
        stage("live_bake", &["Alpha", "Beta"])
            .needs(Need::OpenSim("the viewer bakes and uploads its own avatar"))
            .run(async |stage: &Stage| {
                let alpha = &stage.viewer("Alpha")?;
                let beta = &stage.viewer("Beta")?;
                let alpha_id = stage.agent_id("Alpha")?.uuid();
                let published = alpha
                    .expect_state(Probe::Agent)
                    .at("/published_bakes")
                    .timeout(LIVE_WAIT)
                    .to_be_present()
                    .await;
                published.map_err(|error| format!("Alpha never published a bake: {error}"))?;
                let published = alpha.agent().await?.published_bakes;
                let seen = beta
                    .world()
                    .locator(sl_automation_proto::WorldLocator::full_id(alpha_id));
                let agreed = tokio::time::timeout(LIVE_WAIT, async {
                    loop {
                        if seen.node().await?.bakes == published {
                            return Ok::<_, BodyError>(());
                        }
                    }
                })
                .await;
                let artifacts = stage.artifacts("Beta")?;
                let _shot = beta
                    .screenshot(&artifacts.join("alpha-as-beta-sees-it.png"), None)
                    .await?;
                agreed.map_err(|_elapsed| {
                    format!("Beta never saw Alpha's published bakes {published:?}")
                })??;
                Ok(())
            })?;
        Ok(())
    }

    /// **Render info, live**: on Second Life the region states Beta's
    /// complexity from every viewer's reports, and Alpha shows it in the
    /// radar's Reported column and on Beta's name tag. OpenSim grants no
    /// `AvatarRenderInfo`, so there the column stays empty.
    #[sl_e2e::stage_test]
    fn a_live_region_states_each_avatars_complexity_where_it_grants_render_info()
    -> Result<(), TestError> {
        stage("live_render_info", &["Alpha", "Beta"]).run(async |stage: &Stage| {
            let alpha = &stage.viewer("Alpha")?;
            let beta = &stage.viewer("Beta")?;
            gather(stage, alpha, beta).await?;
            let beta_name = shown_name(stage, alpha, "Beta").await?;
            let states = second_life();
            let (cost, reported) = radar_complexity(
                alpha,
                &beta_name,
                if states { RENDER_INFO_WAIT } else { WAIT },
                |cost, reported| !cost.is_empty() && !reported.is_empty(),
            )
            .await?;
            assert!(!cost.is_empty(), "Alpha never measured Beta");
            if !states {
                assert_eq!(reported, "", "a grid without render info states nothing");
                return Ok(());
            }
            assert!(
                reported.parse::<u32>().is_ok_and(|weight| weight > 0),
                "the region states Beta's complexity (ours {cost}, stated {reported:?})"
            );
            let _all = alpha
                .set_setting(COMPLEXITY_WHEN_LIMITED_ONLY, json!(false))
                .await?;
            let tag = tag_with(alpha, &beta_name, "(reported ").await?;
            assert!(
                tag.contains("(reported "),
                "Beta's name tag states the region's figure: {tag:?}"
            );
            Ok(())
        })?;
        Ok(())
    }
}
