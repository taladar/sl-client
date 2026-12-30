//! The **floater registry**: every window the viewer opens, named once, so a
//! sweep and the gallery can reach them.
//!
//! The floater half of [`crate::ui_elements`], and it lives here for the same
//! reason that one does: it names three dozen feature modules, and a crate
//! holding it would have to depend on all of them. The composition root already
//! does.
//!
//! **A new floater belongs in [`FLOATERS`].** Registering it costs one entry
//! and buys the window the whole layout matrix — every script, both directions,
//! three font sizes, three scale factors, three UI scales — plus a card in the
//! gallery a person can drag, resize, minimize and close by hand. Not
//! registering it means no check in this repository has ever seen the window,
//! and none ever will until somebody remembers to write one by hand.
//!
//! # Why every entry calls the viewer's own spec function
//!
//! An entry does not restate its window's geometry; it points at the
//! [`FloaterSpec`](crate::floater::FloaterSpec) constructor the module's own
//! `Startup` system calls. Two callers, one source — see
//! [`FloaterElement`] for the argument, and
//! `every_floater_spec_in_the_workspace_is_registered` below for the guard that
//! notices a constructor nobody registered.
//!
//! # Every window shows its real content
//!
//! A floater's chrome is always constructible; its *content* is usually a live
//! view of a session — an inventory tree, a profile, a parcel. Each entry's
//! `content` is that content built by the **module's own
//! content builder** — the one the live window's spawn calls — and filled with
//! fixed sample data through the same helpers the live window shows data with.
//! So the gallery shows a skin author the window as it ships, and the sweep
//! measures the real layout rather than a description of it.
//!
//! There is no stand-in to reach for: the registry once allowed a line of prose
//! in place of content, and 43 of 56 windows were left that way. A new floater
//! writes its specimen when it registers.
//!
//! # Every window names the reference window it ports
//!
//! An entry's `reference` is the reference viewer's XUI file for the same
//! window and that file's `can_minimize` (true when absent, `LLFloater`'s
//! default), or the panel the reference shows the content in when it has no
//! window for it. `a_registered_floater_minimizes_as_its_reference_does`
//! holds the window's [`FloaterCaps::minimizable`](crate::floater::FloaterCaps)
//! to it, so a new floater offers the minimize box unless its reference file
//! turns it off, and the next drift fails a test rather than waiting for
//! someone to open the gallery and notice.
//!
//! [`ELEMENTS`]: crate::ui_elements::ELEMENTS

use crate::floater::{FloaterElement, ReferenceFloater};

/// **The registry.** Every floater the viewer opens, swept by
/// the `ui_test` sweep and rendered by `sl-viewer-gallery`.
///
/// In id order, so a duplicate or a gap is visible by reading. See the [module
/// documentation](self).
pub const FLOATERS: &[FloaterElement] = &[
    FloaterElement {
        id: "about",
        summary: "About: viewer version, the connected grid and region, system information as one \
                  copyable support block, credits and the third-party licenses.",
        spec: crate::about_floater::about_floater_spec,
        content: crate::about_floater::spawn_about_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_about.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "about-land",
        summary: "About Land: the parcel's General / Covenant / Objects / Options / Media / Access \
                  tabs — the parcel the agent is standing in, or one picked on the map.",
        spec: crate::about_land::about_land_floater_spec,
        content: crate::about_land::spawn_about_land_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_about_land.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "about-landmark",
        summary: "About Landmark: a landmark item's name, its resolved region and position, and \
                  the Teleport / Show on Map actions.",
        spec: crate::about_landmark::about_landmark_floater_spec,
        content: crate::about_landmark::spawn_about_landmark_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_placedetails.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::places_floater::PLACES_FLOATER_ID,
        summary: "Places: the favorite landmarks, the Landmarks folder and the teleport history \
                  on three tabs, under one filter, with Teleport, Map and Profile.",
        spec: crate::places_floater::places_floater_spec,
        content: crate::places_floater::spawn_places_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_places.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::create_landmark::CREATE_LANDMARK_FLOATER_ID,
        summary: "Create Landmark: the name, notes and folder of a landmark just made, with \
                  Create new folder, OK and Cancel.",
        spec: crate::create_landmark::create_landmark_floater_spec,
        content: crate::create_landmark::spawn_create_landmark_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_create_landmark.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "about-region",
        summary: "Region / Estate: the region's Region / Debug / Terrain / Estate / Covenant tabs \
                  — the estate-owner surface behind the region the agent is in.",
        spec: crate::about_region::about_region_floater_spec,
        content: crate::about_region::spawn_about_region_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_region_info.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "add-to-contact-set",
        summary: "Add to Contact Set: the prompt, the set combo and the Add / New Set… / Cancel \
                  row — opened on a chosen resident.",
        spec: crate::contact_sets_panel::add_to_set_floater_spec,
        content: crate::contact_sets_panel::spawn_add_to_set_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_contact_add.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "animation-explorer",
        summary: "Animation Explorer: the table of animations started on the own avatar (who \
                  played each, whether it still plays, its priority) beside the Stop / Stop \
                  and Revoke / Blacklist actions and the No Owned Animations box.",
        spec: crate::animation_explorer::explorer_floater_spec,
        content: crate::animation_explorer::spawn_explorer_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_animation_explorer.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: crate::ao::floater::AO_FLOATER_ID,
        summary: "Animation Overrider: the small form (set, sits, previous / next, more) and \
                  the full one — the set with its options, the state, its animation list \
                  and tracks, cycle, randomize and cycle time, and Reload.",
        spec: crate::ao::floater::ao_floater_spec,
        content: crate::ao::floater::spawn_ao_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_ao.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "asset-blacklist",
        summary: "Asset Blacklist: the filter row over the sortable table of blacklisted assets, \
                  with its count line and the remove actions.",
        spec: crate::asset_blacklist::blacklist_floater_spec,
        content: crate::asset_blacklist::spawn_blacklist_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_asset_blacklist.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::avatar_align::compass::COMPASS_FLOATER_ID,
        summary: "Compass: the own avatar's heading on a compass rose that turns it when \
                  clicked, over the 1° / 10° / 45° / 90° steps, To nearest cardinal and \
                  Face nearest avatar.",
        spec: crate::avatar_align::compass::compass_floater_spec,
        content: crate::avatar_align::compass::spawn_compass_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_avatar_align.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::avatar_align::compass::COMPASS_MINI_FLOATER_ID,
        summary: "Compass, the small form: the rose with the 1° steps, the facing and the way \
                  back to the full form.",
        spec: crate::avatar_align::compass::compass_mini_floater_spec,
        content: crate::avatar_align::compass::spawn_compass_mini_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_avatar_align_mini.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "avatar-picker",
        summary: "Choose Resident: the name search field over its result list, and the OK / Cancel \
                  reply row every consumer is written against.",
        spec: crate::avatar_picker::avatar_picker_floater_spec,
        content: crate::avatar_picker::spawn_avatar_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_avatar_picker.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "avatar-profile",
        summary: "Profile: a resident's Second Life / Web / Interests / Picks / Classifieds / \
                  Notes tabs. One window per resident, so its geometry is not persisted.",
        spec: crate::avatar_profile::avatar_profile_floater_spec,
        content: crate::avatar_profile::spawn_avatar_profile_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_profile.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "avatar-render-settings",
        summary: "Avatar Render Settings: the filter row over the per-avatar render-override \
                  table, with its count line and the trailing actions.",
        spec: crate::avatar_render_floater::render_settings_floater_spec,
        content: crate::avatar_render_floater::spawn_render_settings_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_avatar_render_settings.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "avatar-textures",
        summary: "Avatar Textures: every texture slot of one avatar by body region, each a \
                  masked thumbnail captioned with its slot and short texture id.",
        spec: crate::avatar_debug::textures_floater::avatar_textures_floater_spec,
        content: crate::avatar_debug::textures_floater::spawn_avatar_textures_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_avatar_textures.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "block-by-name",
        summary: "Block Object by Name: the name field and the Block / Cancel row — the by-name \
                  half of the mute list, which has no picker to open.",
        spec: crate::blocked::block_by_name_floater_spec,
        content: crate::blocked::spawn_block_by_name_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_mute_object.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "build-tools",
        summary: "Build Tools: the tool-mode radio group, the toggle rows, the grid unit and \
                  selection summary over the General / Object / Features / Texture / Content \
                  tabs — the object-edit window with a sample prim selected.",
        spec: crate::edit_tool::build_tools_floater_spec,
        content: crate::edit_tool::spawn_build_tools_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_tools.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "buy-contents",
        summary: "Buy Contents: what an object whose contents are for sale hands over, the \
                  price and the seller, Wear clothing now and the Buy / Cancel row.",
        spec: sl_viewer_edit::buy_object::buy_contents_floater_spec,
        content: sl_viewer_edit::buy_object::spawn_buy_contents_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_buy_contents.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::buy_currency::BUY_CURRENCY_FLOATER_ID,
        summary: "Buy L$ (legacy): buying currency through the grid's economy helper — what \
                  the L$ are for and its price, the balance, the L$ required, the amount, \
                  the helper's estimate, the new balance and the Buy now / Cancel row.",
        spec: crate::buy_currency::buy_currency_floater_spec,
        content: crate::buy_currency::spawn_buy_currency_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_buy_currency.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: crate::buy_currency::BUY_CURRENCY_HTML_FLOATER_ID,
        summary: "Buy L$ (packs page): Second Life's currency packs page in an embedded \
                  browser, with the shortfall the purchase is for.",
        spec: crate::buy_currency::buy_currency_html_floater_spec,
        content: crate::buy_currency::spawn_buy_currency_html_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_buy_currency_html.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: crate::buy_land::BUY_LAND_FLOATER_ID,
        summary: "Buy Land: the region and its estate covenant with I Agree beside the \
                  parcel, its price and what buying it takes — the membership, the land \
                  use, the payment and the L$ to buy — and the Purchase / Cancel row.",
        spec: crate::buy_land::buy_land_floater_spec,
        content: crate::buy_land::spawn_buy_land_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_buy_land.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "buy-object",
        summary: "Buy: an object for sale, original or a copy, with what its next owner may \
                  not do, the contents that come with it, the price and the seller, and the \
                  Buy / Cancel row.",
        spec: sl_viewer_edit::buy_object::buy_object_floater_spec,
        content: sl_viewer_edit::buy_object::spawn_buy_object_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_buy_object.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "color-picker",
        summary: "Color Picker: the shared swatch-driven picker — the hue × saturation field and \
                  luminance strip, the R/G/B and H/S/L sliders, the hex field, the saved palette \
                  and the reply row. Subject-bound to whatever swatch opened it.",
        spec: crate::ui_color_picker::color_picker_floater_spec,
        content: crate::ui_color_picker::spawn_color_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_color_picker.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "contact-set-config",
        summary: "Contact Set Settings: the set's name field with its Rename button, the colour \
                  swatch, and Close.",
        spec: crate::contact_sets_panel::contact_set_config_floater_spec,
        content: crate::contact_sets_panel::spawn_contact_set_config_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_contact_set_configuration.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "conversations",
        summary: "Conversations: the conversation strip -- the pinned People tab (Friends / \
                  Groups / Blocked / Contact Sets) above the chat tabs -- beside the transcript \
                  pane, split by a draggable divider. Docks into its own host beside the \
                  nearby-chat bar.",
        spec: crate::conversations::conversations_floater_spec,
        content: crate::conversations::spawn_conversations_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_im_container.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "day-cycle-editor",
        summary: "Day Cycle: the track picker beside the keyframe timeline and its scrubber, over \
                  the knob tabs of the selected keyframe, with Save, Save As and Revert.",
        spec: crate::day_cycle_editor::day_cycle_editor_floater_spec,
        content: crate::day_cycle_editor::spawn_day_cycle_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_edit_ext_day_cycle.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "debug_settings",
        summary: "Debug settings: the raw settings editor — a search box over the changed-marker \
                  list beside the per-layer detail column.",
        spec: crate::debug_settings::debug_settings_floater_spec,
        content: crate::debug_settings::spawn_debug_settings_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_settings_debug.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "emoji-picker",
        summary: "Emoji: the search field and category strip over the grouped glyph grid, the \
                  skin-tone swatch row and the preview line, opened by `Ctrl+E` for the focused \
                  field.",
        spec: crate::emoji_picker::emoji_picker_floater_spec,
        content: crate::emoji_picker::spawn_emoji_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_emoji_picker.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "experience-profile",
        summary: "Experience Profile: one experience's name, description, rating, owner and home \
                  location, its allow / forget / block actions, and an administrator's editable \
                  fields. One window per experience, so its geometry is not persisted.",
        spec: crate::experience_profile::experience_profile_floater_spec,
        content: crate::experience_profile::spawn_experience_profile_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_experienceprofile.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "experience-picker",
        summary: "Choose Experience: the paged name search over its rating-filtered result \
                  table, and the Select / Cancel / View Profile reply row every estate \
                  experience list adds through.",
        spec: crate::experience_picker::experience_picker_floater_spec,
        content: crate::experience_picker::spawn_experience_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_experience_search.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "experiences",
        summary: "Experiences: the seven tabs -- search, the Allowed / Blocked / Admin / \
                  Contributor / Owned lists and the event log -- each a sortable, virtualized \
                  table over its capability's reply.",
        spec: crate::experiences_floater::experiences_floater_spec,
        content: crate::experiences_floater::spawn_experiences_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_experiences.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "find-replace",
        summary: "Search / Replace: the code editor's find window — the search and replace \
                  fields, Case Insensitive and Search Up, and Search, Replace and Replace All. \
                  Bound to the editor that opened it.",
        spec: crate::ui_code_editor::find_replace_floater_spec,
        content: crate::ui_code_editor::spawn_find_replace_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_search_replace.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::edit_gesture::GESTURE_EDITOR_FLOATER_ID,
        summary: "Gesture: the gesture editor — description, trigger, replacement and \
                  shortcut key, the step library and the step list with the selected \
                  step's options, Active, Preview and Save. One window per gesture.",
        spec: crate::edit_gesture::gesture_editor_floater_spec,
        content: crate::edit_gesture::spawn_gesture_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_preview_gesture.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::outfit_floater::APPEARANCE_FLOATER_ID,
        summary: "Appearance: the saved outfits, what is worn by category and what can be \
                  added, under one filter, with the outfit worn on top and Wear, Take Off, \
                  Save, Save As, Undo and Options.",
        spec: crate::outfit_floater::appearance_floater_spec,
        content: crate::outfit_floater::spawn_appearance_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_my_appearance.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::favorites_floater::FAVORITES_FLOATER_ID,
        summary: "Favorite Wearables: hand-picked clothing, body parts and objects to put on \
                  and take off by a double click, in folders of their own, with a filter and \
                  what is worn marked.",
        spec: crate::favorites_floater::favorites_floater_spec,
        content: crate::favorites_floater::spawn_favorites_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_wearable_favorites.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::gestures::floater::GESTURES_FLOATER_ID,
        summary: "Gestures: the active gestures and the rest of the Gestures folder — the \
                  active mark, name, chat trigger and key — under the filter, with Show \
                  active only, My gestures are enabled, and New, Activate, Play, Edit and \
                  Delete.",
        spec: crate::gestures::floater::gestures_floater_spec,
        content: crate::gestures::floater::spawn_gestures_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_gesture.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "go-to-line",
        summary: "Go to Line: the code editor's line-number prompt and its OK button.",
        spec: crate::ui_code_editor::go_to_line_floater_spec,
        content: crate::ui_code_editor::spawn_go_to_line_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_goto_line.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "group-picker",
        summary: "Choose Group: the agent's own groups over an optional \"none\" row, and the \
                  OK / Cancel reply row every set-group control is written against.",
        spec: crate::group_picker::group_picker_floater_spec,
        content: crate::group_picker::spawn_group_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_choose_group.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "group-profile",
        summary: "Group: a group's General / Roles / Members / Notices / Land tabs. \
                  One window per group, so its geometry is not persisted.",
        spec: crate::group_profile::group_profile_floater_spec,
        content: crate::group_profile::spawn_group_profile_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_group.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: sl_viewer_world_avatar::hover_floater::HOVER_HEIGHT_FLOATER_ID,
        summary: "Set Hover Height: the slider that raises or sinks the own avatar, its step \
                  and reset buttons, and whether the camera goes along.",
        spec: sl_viewer_world_avatar::hover_floater::hover_height_floater_spec,
        content: sl_viewer_world_avatar::hover_floater::spawn_hover_height_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_edit_hover_height.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "inventory",
        summary: "Inventory: the tab / expand / collapse toolbar, the search field and the \
                  virtualized folder tree — the viewer's largest window.",
        spec: crate::inventory::inventory_floater_spec,
        content: crate::inventory::spawn_inventory_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_my_inventory.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "inventory-filters",
        summary: "Inventory Filters: the type checkboxes, the date-range and permission filters, \
                  and the reset row that drives the inventory window's view.",
        spec: crate::inventory_filters::inventory_filters_floater_spec,
        content: crate::inventory_filters::spawn_inventory_filters_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_inventory_view_finder.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "inventory-gallery",
        summary: "Inventory Gallery: the thumbnail grid view of a folder, the alternative to the \
                  tree.",
        spec: crate::inventory_gallery::inventory_gallery_floater_spec,
        content: crate::inventory_gallery::spawn_inventory_gallery_specimen,
        reference: ReferenceFloater::Panel {
            shown_in: "the inventory window's gallery view (`panel_inventory_gallery.xml`)",
        },
    },
    FloaterElement {
        id: "item-properties",
        summary: "Item Properties: an inventory item's name, description and sale fields with its \
                  permission checkboxes. One window per item, so its geometry is not persisted.",
        spec: crate::inventory_properties::item_properties_floater_spec,
        content: crate::inventory_properties::spawn_item_properties_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_item_properties.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "login-critical",
        summary: "Critical message: the heading, the message a grid holds the login for until \
                  it has been read, and Continue, which logs in again.",
        spec: crate::login_terms::critical_floater_spec,
        content: crate::login_terms::spawn_critical_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_critical.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "login-terms",
        summary: "Terms of Service: the heading, the terms a grid holds the login for (a page \
                  or its text), Open in browser, the consent box and Cancel / Continue.",
        spec: crate::login_terms::terms_floater_spec,
        content: crate::login_terms::spawn_terms_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_tos.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "material-editor",
        summary: "Edit Material: the GLTF material asset editor — the base-colour, metallic / \
                  roughness, normal and emissive channels with their texture swatches. One \
                  window per material, so a second one cannot discard the first's unsaved \
                  edit.",
        spec: crate::edit_material_asset::material_editor_floater_spec,
        content: crate::edit_material_asset::spawn_material_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_material_editor.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "media-settings",
        summary: "Media Settings: a prim face's media-on-a-prim — the General tab's home page, \
                  preview, current page and playback switches, the Customize tab's control \
                  bar and permissions, and the Security tab's white-list.",
        spec: crate::edit_media::media_settings_floater_spec,
        content: crate::edit_media::spawn_media_settings_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_media_settings.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "media-whitelist-entry",
        summary: "Whitelist Entry: the one-field window the Media Settings Security tab's \
                  Add… opens for a URL pattern.",
        spec: crate::edit_media::whitelist_entry_floater_spec,
        content: crate::edit_media::spawn_whitelist_entry_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_whitelist_entry.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "minimap",
        summary: "Mini-map: the composited local map surface with its parcel lines, avatar dots \
                  and compass labels.",
        spec: crate::minimap::minimap_floater_spec,
        content: crate::minimap::spawn_minimap_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_map.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::money_tracker::MONEY_TRACKER_FLOATER_ID,
        summary: "Money Tracker: the payments made and received this session — time, name \
                  and amount, newest first — with the totals, Always track payments and \
                  Clear.",
        spec: crate::money_tracker::money_tracker_floater_spec,
        content: crate::money_tracker::spawn_money_tracker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_money_tracker.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "my-environments",
        summary: "My Environments: every settings asset in inventory over the three kind \
                  checkboxes and the name filter, with the creators and the trash under it.",
        spec: crate::my_environments::my_environments_floater_spec,
        content: crate::my_environments::spawn_my_environments_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_my_environments.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "nearby-media",
        summary: "Nearby Media: Stop All / Start All and the preferences gear, the Show filter, \
                  the list of the parcel stream and the media faces around the agent with a \
                  play tick each, and the selected row's transport.",
        spec: crate::nearby_media::nearby_media_floater_spec,
        content: crate::nearby_media::spawn_nearby_media_specimen,
        reference: ReferenceFloater::Panel {
            shown_in: "the status bar's nearby-media pop-up (`panel_nearby_media.xml`)",
        },
    },
    FloaterElement {
        id: "notecard-editor",
        summary: "Notecard: the view toggle over the editable body and the Save button — the \
                  notecard asset editor. One window per notecard, so a second one cannot \
                  discard the first's unsaved text.",
        spec: crate::edit_notecard::notecard_editor_floater_spec,
        content: crate::edit_notecard::spawn_notecard_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_preview_notecard.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "object-contents",
        summary: "Object Contents: a picked object's task-inventory list with its drop target, \
                  the double-click open and the copy actions. One window per object, so two \
                  objects' contents can be side by side.",
        spec: crate::edit_contents::object_contents_floater_spec,
        content: crate::edit_contents::spawn_object_contents_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_openobject.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "panorama",
        summary: "360° Snapshot: the panorama capture — the cube-face and panorama size pickers, \
                  the output format, and the Capture / Save row over a 2:1 preview.",
        spec: crate::panorama::panorama_floater_spec,
        content: crate::panorama::spawn_panorama_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_360capture.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: crate::pay::PAY_OBJECT_FLOATER_ID,
        summary: "Pay (object): paying a prim through its money script — the owner, the object, \
                  the quick amounts the script offers, the amount field unless the script \
                  hides it, and the Pay / Cancel row.",
        spec: crate::pay::pay_object_floater_spec,
        content: crate::pay::spawn_pay_object_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_pay_object.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: crate::pay::PAY_RESIDENT_FLOATER_ID,
        summary: "Pay Resident: paying a resident or a group directly — the payee, the four \
                  quick amounts, an amount of the payer's own, the optional message and the \
                  Pay / Cancel row.",
        spec: crate::pay::pay_resident_floater_spec,
        content: crate::pay::spawn_pay_resident_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_pay.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "personal-lighting",
        summary: "Personal Lighting: the local sky and water override — colour swatches, cloud \
                  and water images, the atmosphere sliders, where the sun and moon sit, the \
                  water knobs, and Reset.",
        spec: crate::personal_lighting::personal_lighting_floater_spec,
        content: crate::personal_lighting::spawn_personal_lighting_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_adjust_environment.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "phototools",
        summary: "Phototools: the photographer's tabbed window — the environment preset library, \
                  the four times of day and the way back to the region's sky, over the render \
                  knobs that change the look (reflections, shadows, tone mapping, glow, quality).",
        spec: crate::phototools::phototools_floater_spec,
        content: crate::phototools::spawn_phototools_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_phototools.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "preferences",
        summary: "Preferences: the search box over a leading tab strip, the labelled setting rows \
                  and the OK / Cancel footer.",
        spec: crate::preferences::preferences_floater_spec,
        content: crate::preferences::spawn_preferences_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_preferences.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "preview-animation",
        summary: "Animation preview: an animation item's play / stop controls and its metadata. \
                  One window per animation asset, so its geometry is not persisted.",
        spec: crate::inventory_properties::animation_preview_floater_spec,
        content: crate::inventory_properties::spawn_animation_preview_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_preview_animation.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "preview-texture",
        summary: "Texture preview: an inventory texture decoded to an image node at its own \
                  aspect. One window per texture, so two can be compared side by side and \
                  neither persists its geometry.",
        spec: crate::inventory_properties::texture_preview_floater_spec,
        content: crate::inventory_properties::spawn_texture_preview_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_preview_texture.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "quick-preferences",
        summary: "Quick Preferences: the environment preset and time-of-day combos over the \
                  curated setting sliders.",
        spec: crate::quick_preferences::quick_prefs_floater_spec,
        content: crate::quick_preferences::spawn_quick_prefs_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_quickprefs.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "radar",
        summary: "Radar: the filter / range-limit row, the counts line, the nearby-avatar \
                  table with its status glyphs and band-coloured ranges, and the action buttons.",
        spec: crate::radar::radar_floater_spec,
        content: crate::radar::spawn_radar_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_radar.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "rlv-behaviours",
        summary: "RLVa Restrictions: the restrictions in force grouped by the object holding \
                  each, the exceptions poked in them, and the modifier slots.",
        spec: crate::rlv_behaviours::rlv_behaviours_floater_spec,
        content: crate::rlv_behaviours::spawn_rlv_behaviours_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_rlv_behaviours.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "rlv-console",
        summary: "RLVa Console: type @-commands at your own viewer and watch the transcript of \
                  what each one did.",
        spec: crate::rlv_console::rlv_console_floater_spec,
        content: crate::rlv_console::spawn_rlv_console_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_rlv_console.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "rlv-locks",
        summary: "RLVa Locks: the lock model's four registries — which attachment, point, layer \
                  or folder may not be worn on or taken off, and which object decided.",
        spec: crate::rlv_locks::rlv_locks_floater_spec,
        content: crate::rlv_locks::spawn_rlv_locks_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_rlv_locks.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "rlv-strings",
        summary: "RLVa Strings: the customisable canned texts RLVa emits, with the description \
                  of when each is sent and the editor for rewriting it.",
        spec: crate::rlv_strings::rlv_strings_floater_spec,
        content: crate::rlv_strings::spawn_rlv_strings_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_rlv_strings.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "script-editor",
        summary: "Script: the LSL editor's body, the Running toggle, Save & Compile, and the \
                  compile-diagnostic rows. One window per script, as the reference opens \
                  several at once.",
        spec: crate::edit_script::script_editor_floater_spec,
        content: crate::edit_script::spawn_script_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_live_lsleditor.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "script-errors",
        summary: "Script Errors: what scripts said on DEBUG_CHANNEL, each line stamped with \
                  the time it arrived, under an All tab and a tab per object, whose name \
                  links to the object inspector.",
        spec: crate::script_errors::script_errors_floater_spec,
        content: crate::script_errors::spawn_script_errors_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_script_debug.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "search",
        summary: "Search: the query field over the category tabs and the result list — the \
                  directory surface.",
        spec: crate::search::search_floater_spec,
        content: crate::search::spawn_search_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_search.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "settings-editor-sky",
        summary: "Sky Settings: the name field over the atmosphere / clouds / sun & moon tabs of \
                  an inventory sky asset, with Save, Save As and Revert.",
        spec: crate::settings_editor::sky_settings_editor_floater_spec,
        content: crate::settings_editor::spawn_sky_settings_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_fixedenvironment.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "settings-editor-water",
        summary: "Water Settings: the name field over the water knobs of an inventory water \
                  asset, with Save, Save As and Revert.",
        spec: crate::settings_editor::water_settings_editor_floater_spec,
        content: crate::settings_editor::spawn_water_settings_editor_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_fs_fixedenvironment.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "settings-picker",
        summary: "Pick: Sky / Water / Day Cycle — the settings assets of one kind over a name \
                  filter, and the OK / Cancel reply protocol an environment panel is written \
                  against.",
        spec: crate::settings_picker::settings_picker_floater_spec,
        content: crate::settings_picker::spawn_settings_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_settings_picker.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "sell-land",
        summary: "Sell Land: the parcel's name and size, then the price with its L$ per \
                  m², who may buy (anyone or one resident picked with Select) and whether \
                  the objects go with the land (Show Objects highlights them), and Set Land \
                  For Sale.",
        spec: crate::sell_land::sell_land_floater_spec,
        content: crate::sell_land::spawn_sell_land_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_sell_land.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "snapshot",
        summary: "Snapshot: the preview frame, the include toggles, Refresh, the format picker and \
                  the destination tabs.",
        spec: crate::snapshot_floater::snapshot_floater_spec,
        content: crate::snapshot_floater::spawn_snapshot_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_snapshot.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "telehub",
        summary: "Telehub: the region's telehub object and its spawn points — Connect / \
                  Disconnect over the current selection, and the spawn-point list with Add / \
                  Remove Spawn.",
        spec: crate::telehub::telehub_floater_spec,
        content: crate::telehub::spawn_telehub_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_telehub.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "texture-picker",
        summary: "Pick: Texture — the inventory swatch grid, the quick-choice row and the \
                  OK / Cancel reply protocol every texture swatch is written against. One \
                  window per field, each remembering its own geometry.",
        spec: crate::ui_texture_picker::texture_picker_floater_spec,
        content: crate::ui_texture_picker::spawn_texture_picker_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_texture_ctrl.xml",
            can_minimize: false,
        },
    },
    FloaterElement {
        id: "top-colliders",
        summary: "Top Colliders: the objects a region spends the most collisions on — the \
                  sortable report, the three region-side filters, and the return / disable / \
                  beacon actions over what it lists. One window per region.",
        spec: crate::top_objects::top_colliders_floater_spec,
        content: crate::top_objects::spawn_top_colliders_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_top_objects.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "top-scripts",
        summary: "Top Scripts: the objects a region spends the most script time on — the same \
                  report with the script memory and public-URL columns. One window per region.",
        spec: crate::top_objects::top_scripts_floater_spec,
        content: crate::top_objects::spawn_top_scripts_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_top_objects.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "wearable-editor",
        summary: "Edit Wearable: a worn item's visual-param sliders and its texture swatches, with \
                  the Save / Save As row. One window per wearable, so a second one cannot discard \
                  the first's unsaved edit.",
        spec: crate::edit_wearable::wearable_editor_floater_spec,
        content: crate::edit_wearable::spawn_wearable_editor_specimen,
        reference: ReferenceFloater::Panel {
            shown_in: "the appearance side bar's wearable editor (`panel_edit_wearable.xml`)",
        },
    },
    FloaterElement {
        id: "web-browser",
        summary: "Web Browser: the navigation toolbar, the embedded browser view and the status \
                  row — where a script's `llLoadURL` and a profile's web tab land. One window per \
                  page, as the reference opens them, so its geometry is not persisted.",
        spec: crate::web_floater::web_floater_spec,
        content: crate::web_floater::spawn_web_floater_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_web_content.xml",
            can_minimize: true,
        },
    },
    FloaterElement {
        id: "worldmap",
        summary: "World Map: the composited grid-tile surface with its region fills and markers, \
                  beside the search side panel.",
        spec: crate::world_map::world_map_floater_spec,
        content: crate::world_map::spawn_world_map_specimen,
        reference: ReferenceFloater::Xui {
            file: "floater_world_map.xml",
            can_minimize: true,
        },
    },
];

#[cfg(test)]
mod tests {
    use super::FLOATERS;
    use pretty_assertions::assert_eq;
    use std::collections::BTreeSet;

    /// Ids are what a failing check names, what the gallery lists and what
    /// `floater_persist` keys a remembered rectangle by — so a duplicate would
    /// make one window's failure indistinguishable from another's, and would
    /// make two windows share one saved geometry.
    #[test]
    fn floater_ids_are_unique() {
        let mut ids: Vec<&str> = FLOATERS.iter().map(|floater| floater.id).collect();
        let total = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), total, "two registered floaters share an id");
    }

    /// Every window RLV's information hiding can keep shut is a registered
    /// floater: the veto matches by id, so a misspelt one would veto nothing.
    #[test]
    fn every_window_rlv_can_shut_is_registered() {
        let ids: BTreeSet<&str> = FLOATERS.iter().map(|floater| floater.id).collect();
        let rules = sl_viewer_world_api::rlv::RlvDisplayRules::default();
        let gated = sl_viewer_rlv::display::gated_floaters(&rules.0);
        let unknown: Vec<&str> = gated
            .iter()
            .map(|(id, _shut)| *id)
            .filter(|id| !ids.contains(id))
            .collect();
        assert_eq!(
            unknown,
            Vec::<&str>::new(),
            "RLV gates unregistered floaters"
        );
    }

    /// The registry has to be non-empty, or every sweep over it passes by
    /// iterating over nothing.
    #[test]
    fn the_registry_is_not_empty() {
        assert!(!FLOATERS.is_empty(), "no floaters are registered");
    }

    /// An entry's `id` must be the id its own spec constructor returns.
    ///
    /// The entry carries the id twice — once so the list reads as a list, and
    /// once inside the spec the viewer actually spawns — and the whole value of
    /// the registry rests on those being the same string. If they diverge, the
    /// gallery labels a card with one name while spawning another window, and a
    /// failing sweep names an id nothing in the viewer answers to.
    #[test]
    fn a_registered_floater_agrees_with_its_own_spec() {
        for floater in FLOATERS {
            let spec = (floater.spec)();
            assert_eq!(
                floater.id, spec.id,
                "the `{}` entry spawns a floater whose id is `{}`",
                floater.id, spec.id
            );
        }
    }

    /// A registered floater's title must be non-empty, and its minimum must fit
    /// inside its default: a `min_size` larger than `default_size` opens the
    /// window already below its own floor, which `apply_floater_content`
    /// silently corrects by growing it — so the declared default is a fiction
    /// nobody would notice.
    #[test]
    fn a_registered_floater_declares_a_coherent_rectangle() {
        for floater in FLOATERS {
            let spec = (floater.spec)();
            assert!(
                !spec.title.trim().is_empty(),
                "the `{}` floater has no title",
                floater.id
            );
            if let (Some(default_size), Some(min_size)) = (spec.default_size, spec.min_size) {
                assert!(
                    min_size.x <= default_size.x && min_size.y <= default_size.y,
                    "the `{}` floater opens at {default_size:?}, below its own minimum \
                     {min_size:?}",
                    floater.id
                );
            }
        }
    }

    /// A registered floater offers the minimize box exactly when the
    /// reference window it ports does.
    ///
    /// Before this check the choice was made by hand at each spawn site, and
    /// 27 windows had drifted from the reference (About Land, the radar, the
    /// profiles, the pickers and more could not be minimized there; the emoji
    /// picker could here and not there).
    #[test]
    fn a_registered_floater_minimizes_as_its_reference_does() {
        let drifted: Vec<String> = FLOATERS
            .iter()
            .filter_map(|floater| {
                let ours = (floater.spec)().caps.minimizable;
                let theirs = floater.reference.can_minimize();
                (ours != theirs).then(|| {
                    format!(
                        "`{}`: minimizable {ours}, its reference {:?} says {theirs}",
                        floater.id, floater.reference
                    )
                })
            })
            .collect();
        assert!(
            drifted.is_empty(),
            "these floaters' minimize boxes differ from the reference window each ports: \
             {drifted:#?}"
        );
    }

    /// A reference file name names a reference file: the guard above is only
    /// as good as the table it reads, so a typo'd or non-XUI name is caught
    /// rather than silently trusted.
    #[test]
    fn a_reference_file_is_a_floater_xui_file() {
        for floater in FLOATERS {
            if let super::ReferenceFloater::Xui { file, .. } = floater.reference {
                assert!(
                    file.starts_with("floater_")
                        && std::path::Path::new(file)
                            .extension()
                            .is_some_and(|extension| extension == "xml")
                        && !file.contains('/'),
                    "the `{}` floater's reference `{file}` is not a `floater_*.xml` file name",
                    floater.id
                );
            }
        }
    }

    /// **The rule, enforced.** Every `*_floater_spec` constructor in the
    /// workspace must be named by an entry in [`FLOATERS`].
    ///
    /// Writing "every floater registers" in a doc comment makes it a
    /// convention; this makes it a check. A new window is a new spec
    /// constructor — that is the shape every one of them has — so scanning for
    /// the constructors and demanding each be referenced here catches the one
    /// failure mode a registry actually has: somebody adds a window, never adds
    /// the line, and every sweep goes on being green about a smaller viewer
    /// than it claims.
    ///
    /// Source-scanning rather than reflective because a `const` list cannot see
    /// what was never added to it, and the alternative — a runtime census of an
    /// app with every plugin installed — would need the session the registry
    /// exists to do without. The precedent is `ui_font`'s scan of `src` for
    /// unregistered faces.
    #[test]
    fn every_floater_spec_in_the_workspace_is_registered() -> Result<(), std::io::Error> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| {
                std::io::Error::other("the viewer crate has no parent directory".to_owned())
            })?
            .to_owned();
        let registry = fs_err::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/floaters.rs"),
        )?;

        let mut defined: BTreeSet<String> = BTreeSet::new();
        for crate_dir in fs_err::read_dir(&root)? {
            let src = crate_dir?.path().join("src");
            if !src.is_dir() {
                continue;
            }
            collect_spec_constructors(&src, &mut defined)?;
        }
        assert!(
            !defined.is_empty(),
            "found no `*_floater_spec` constructors at all — the scan is looking in the wrong \
             place and this test is passing vacuously"
        );

        let unregistered: Vec<&String> = defined
            .iter()
            .filter(|name| !registry.contains(name.as_str()))
            .collect();
        assert!(
            unregistered.is_empty(),
            "these floaters are not in `FLOATERS`, so no sweep and no gallery can reach them — \
             add an entry for each: {unregistered:#?}"
        );
        Ok(())
    }

    /// Every `fn <name>_floater_spec(` defined under `dir`, recursively.
    ///
    /// Deliberately naive: it matches the declaration line, which is what the
    /// convention is about. The private helper `preview_floater_spec` (which the
    /// two item previews share) is skipped by the `pub` prefix — it is not a
    /// window of its own, and its two public callers are what the registry
    /// names.
    fn collect_spec_constructors(
        dir: &std::path::Path,
        found: &mut BTreeSet<String>,
    ) -> Result<(), std::io::Error> {
        for entry in fs_err::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                collect_spec_constructors(&path, found)?;
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            for line in fs_err::read_to_string(&path)?.lines() {
                let Some(rest) = line
                    .strip_prefix("pub fn ")
                    .or_else(|| line.strip_prefix("pub(crate) fn "))
                else {
                    continue;
                };
                let Some((name, _)) = rest.split_once('(') else {
                    continue;
                };
                if name.ends_with("_floater_spec") {
                    found.insert(name.to_owned());
                }
            }
        }
        Ok(())
    }
}
