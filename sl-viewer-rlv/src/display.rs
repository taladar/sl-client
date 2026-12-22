//! The RLV layer's half of **information hiding**: what the `@show*` and
//! `@view*` restrictions take out of the viewer's windows.
//!
//! The rules live in [`RlvDisplayRules`], kept in step with the held
//! restrictions by the intake; the per-surface rewriting (names, places,
//! hover text) is each surface's call to
//! [`RlvDisplayFilter`](sl_viewer_world_api::rlv_display::RlvDisplayFilter).
//! What is left here is what no single surface owns:
//!
//! - **the windows that may not open** — the mini-map (`@showminimap`), the
//!   world map (`@showworldmap`), the inventory (`@showinv`) and the notecard,
//!   script and texture previews (`@viewnote`, `@viewscript`,
//!   `@viewtexture`), vetoed through the floater manager's
//!   [`FloaterOpenVeto`] so every way of opening them is covered at once —
//!   the reference's `RlvUIEnabler` floater filters;
//! - **the notice** for a refused preview ("Unable to open notecard due to RLV
//!   restrictions"), which the reference gives for the previews and not for
//!   the maps or the inventory;
//! - **the mini-map coming back** when `@showminimap` lifts, if it was open
//!   when the restriction took it away, as `onToggleShowMinimap` restores it;
//! - **the translated placeholders** a hidden place reads as
//!   ([`RlvHiddenTexts`]).
//!
//! Reference (Firestorm, read-only): `rlvui.cpp` (`onToggleShowMinimap`,
//! `onToggleShowWorldMap`, `onToggleViewXXX`, `filterFloaterViewXXX`),
//! `rlvhandler.cpp` (`RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>`),
//! `rlvcommon.h` (`notifyBlockedViewXXX`).

use bevy::prelude::*;
use sl_rlv::RlvInfoHiding;
use sl_viewer_ui_core::i18n::Translator;
use sl_viewer_ui_core::ui::UiPanelShown;
use sl_viewer_ui_widgets::floater::{Floater, FloaterOpenRefused, FloaterOpenVeto};
use sl_viewer_world_api::rlv::{RlvDisplayRules, RlvViewKind};
use sl_viewer_world_api::rlv_display::RlvHiddenTexts;
use sl_viewer_world_api::rlv_gate::{RlvBlocked, RlvNotice};

/// The mini-map's floater id (`sl-viewer-map`'s `MINIMAP_FLOATER_ID`).
pub const MINIMAP_FLOATER: &str = "minimap";
/// The world map's floater id (`sl-viewer-map`'s `WORLD_MAP_FLOATER_ID`).
pub const WORLD_MAP_FLOATER: &str = "worldmap";
/// The inventory's floater id (`sl-viewer-inventory`'s `INVENTORY_FLOATER_ID`).
pub const INVENTORY_FLOATER: &str = "inventory";
/// The notecard editor's floater id.
pub const NOTECARD_FLOATER: &str = "notecard-editor";
/// The script editor's floater id.
pub const SCRIPT_FLOATER: &str = "script-editor";
/// The texture preview's floater id.
pub const TEXTURE_FLOATER: &str = "preview-texture";

/// Every floater the information-hiding family can keep shut, with whether
/// `rules` keeps it shut now. The viewer's registry test checks every id here
/// names a real window, since a typo would silently veto nothing.
#[must_use]
pub const fn gated_floaters(rules: &RlvInfoHiding) -> [(&'static str, bool); 6] {
    [
        (MINIMAP_FLOATER, !rules.can_show_minimap()),
        (WORLD_MAP_FLOATER, !rules.can_show_world_map()),
        (INVENTORY_FLOATER, !rules.can_show_inventory()),
        (NOTECARD_FLOATER, !rules.can_view(RlvViewKind::Notecard)),
        (SCRIPT_FLOATER, !rules.can_view(RlvViewKind::Script)),
        (TEXTURE_FLOATER, !rules.can_view(RlvViewKind::Texture)),
    ]
}

/// Which kind of preview the floater `id` is, if it is one.
#[must_use]
pub fn preview_kind(id: &str) -> Option<RlvViewKind> {
    match id {
        NOTECARD_FLOATER => Some(RlvViewKind::Notecard),
        SCRIPT_FLOATER => Some(RlvViewKind::Script),
        TEXTURE_FLOATER => Some(RlvViewKind::Texture),
        _ => None,
    }
}

/// Keep the floater veto in step with the rules: each gated window vetoed
/// exactly while its restriction holds.
pub fn apply_rlv_floater_veto(rules: Res<RlvDisplayRules>, veto: Option<ResMut<FloaterOpenVeto>>) {
    let Some(mut veto) = veto else {
        return;
    };
    if !rules.is_changed() {
        return;
    }
    for (id, vetoed) in gated_floaters(&rules) {
        if veto.vetoes(id) != vetoed {
            veto.set(id, vetoed);
        }
    }
}

/// Tell the user a preview was refused, and remember a mini-map the veto
/// closed so it can come back.
pub fn report_refused_floaters(
    mut refused: MessageReader<FloaterOpenRefused>,
    mut minimap_was_open: Local<bool>,
    rules: Res<RlvDisplayRules>,
    mut floaters: Query<(&Floater, &mut UiPanelShown)>,
    mut commands: Commands,
) {
    for refusal in refused.read() {
        if refusal.id == MINIMAP_FLOATER && refusal.was_open {
            *minimap_was_open = true;
        }
        if refusal.was_open {
            continue;
        }
        if let Some(kind) = preview_kind(refusal.id) {
            commands.trigger(RlvBlocked(RlvNotice::View { kind }));
        }
    }
    if *minimap_was_open && rules.can_show_minimap() {
        *minimap_was_open = false;
        for (floater, mut shown) in &mut floaters {
            if floater.id == MINIMAP_FLOATER && !shown.0 {
                shown.0 = true;
            }
        }
    }
}

/// Keep the hidden-place placeholders in the current locale.
pub fn sync_rlv_hidden_texts(
    translator: Option<Translator>,
    texts: Option<ResMut<RlvHiddenTexts>>,
) {
    // A host without localisation keeps the reference's English.
    let (Some(translator), Some(mut texts)) = (translator, texts) else {
        return;
    };
    let current = RlvHiddenTexts {
        region: translator.get("rlv-hidden-region"),
        parcel: translator.get("rlv-hidden-parcel"),
        generic: translator.get("rlv-hidden-generic"),
    };
    texts.set_if_neq(current);
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use sl_rlv::{RlvState, parse_chat_line};
    use uuid::Uuid;

    use super::{gated_floaters, preview_kind};
    use sl_viewer_world_api::rlv::RlvViewKind;

    #[test]
    fn each_restriction_vetoes_its_window() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = RlvState::new();
        for command in parse_chat_line("@showminimap=n,viewscript=n").ok_or("not RLV")? {
            state.apply(Uuid::from_u128(1), &command?);
        }
        let vetoed: Vec<&str> = gated_floaters(&state.info_hiding())
            .into_iter()
            .filter_map(|(id, vetoed)| vetoed.then_some(id))
            .collect();
        assert_eq!(vetoed, ["minimap", "script-editor"]);
        assert!(
            gated_floaters(&RlvState::new().info_hiding())
                .iter()
                .all(|&(_, vetoed)| !vetoed)
        );
        assert_eq!(preview_kind("preview-texture"), Some(RlvViewKind::Texture));
        assert_eq!(preview_kind("minimap"), None);
        Ok(())
    }
}
