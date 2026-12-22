//! The **information-hiding** family: what the viewer may *show* the user.
//!
//! Every other enforcement family decides whether something happens. This one
//! decides what the user gets to see of what already did: whose name a line
//! carries (`@shownames`), whose tag floats over their head
//! (`@shownametags`), whether there is anyone nearby at all (`@shownearby`),
//! where the user is (`@showloc`), the maps and the inventory (`@showminimap`,
//! `@showworldmap`, `@showinv`), hover text (`@showhovertext*`), the user's
//! own avatar (`@showself`, `@showselfhead`), what may be opened
//! (`@viewnote`, `@viewscript`, `@viewtexture`) and two render debug modes
//! (`@viewtransparent`, `@viewwireframe`).
//!
//! The reference answers these from a dozen `RlvActions::canShowX` predicates
//! and `RlvUIEnabler` toggles called all over the viewer. Here they are one
//! owned value, [`RlvInfoHiding`], taken from the state whenever it changes:
//! a display surface asks it — and the [anonymiser](crate::anonym) it feeds —
//! without holding the state machine, so a frame that draws a hundred name
//! tags asks a hundred cheap questions rather than walking the exception list
//! a hundred times.
//!
//! Reference (Firestorm, read-only): `rlvactions.cpp` (`canShowName`,
//! `canShowNameTag`, `canShowNearbyAgents`, `canShowHoverText`,
//! `canShowLocation`, `canHighlightTransparent`, `canViewWireframe`),
//! `rlvui.cpp` (`RlvUIEnabler`: the floater filters, `canViewParcelProperties`,
//! `canViewRegionProperties`), `rlvhandler.cpp` (the `@shownames`,
//! `@shownametags`, `@showinv`, `@showself` and render-mode toggle handlers),
//! `llagent.cpp` (`needsRenderAvatar`, `needsRenderHead`) and
//! `llvoavatarself.cpp` (`updateAttachmentVisibility`).

use std::collections::BTreeSet;

use uuid::Uuid;

use crate::behaviour::RlvBehaviour;
use crate::modifier::RlvModifier;
use crate::query::RlvAttachGroup;
use crate::state::{RlvExceptionCheck, RlvExceptionOption, RlvState};

/// The kind of preview window `@viewnote`, `@viewscript` and `@viewtexture`
/// keep shut (`RlvUIEnabler::filterFloaterViewXXX`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RlvViewKind {
    /// A notecard (`preview_notecard`).
    Notecard,
    /// A script, read or edited (`preview_script`, `preview_scriptedit`).
    Script,
    /// A texture or snapshot (`preview_texture`).
    Texture,
}

impl RlvViewKind {
    /// The behaviour that keeps this kind of window shut.
    #[must_use]
    pub const fn behaviour(self) -> RlvBehaviour {
        match self {
            Self::Notecard => RlvBehaviour::Viewnote,
            Self::Script => RlvBehaviour::Viewscript,
            Self::Texture => RlvBehaviour::Viewtexture,
        }
    }
}

/// Where a piece of hover text floats, as `@showhovertextworld` and
/// `@showhovertexthud` tell them apart (`RlvActions::canShowHoverText`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlvHoverTextPlace {
    /// On an object in the world or a body attachment.
    World,
    /// On a HUD attachment.
    Hud,
}

/// The facts about the parcel the user stands on (or has selected) that
/// decide whether About Land may open under `@showloc`
/// (`RlvUIEnabler::canViewParcelProperties`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlvParcelAccess {
    /// No parcel is known.
    Unknown,
    /// The parcel selection covers land of more than one owner.
    OthersSelected,
    /// The user owns the parcel.
    Owned,
    /// A group owns the parcel; `can_return` says whether the user holds the
    /// group's land-return power there.
    GroupOwned {
        /// The user may return objects on the group's land.
        can_return: bool,
    },
    /// Somebody else owns it.
    Foreign,
}

/// What the held restrictions let the viewer **show**, taken once per change
/// of the held set ([`RlvState::info_hiding`]).
///
/// The default hides nothing, which is what a viewer with RLV switched off
/// shows.
#[derive(Debug, Default, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is one held restriction (@shownames, @showloc, …), \
              answered independently; there is no state machine to fold them into"
)]
pub struct RlvInfoHiding {
    /// `@shownames` is held.
    names_hidden: bool,
    /// The avatars `@shownames` lets through.
    name_exceptions: BTreeSet<Uuid>,
    /// `@shownametags` is held.
    name_tags_hidden: bool,
    /// The avatars `@shownametags` lets through.
    name_tag_exceptions: BTreeSet<Uuid>,
    /// How near, metres, a tag stays shown under `@shownametags`; `0` hides
    /// every tag.
    name_tag_distance: f32,
    /// `@shownearby` is held.
    nearby_hidden: bool,
    /// `@showloc` is held.
    location_hidden: bool,
    /// `@showminimap` is held.
    minimap_hidden: bool,
    /// `@showworldmap` is held.
    world_map_hidden: bool,
    /// `@showinv` is held.
    inventory_hidden: bool,
    /// `@showhovertextall` is held.
    hover_text_all_hidden: bool,
    /// `@showhovertextworld` is held.
    hover_text_world_hidden: bool,
    /// `@showhovertexthud` is held.
    hover_text_hud_hidden: bool,
    /// The objects whose hover text `@showhovertext:<uuid>` hides.
    hover_text_hidden_objects: BTreeSet<Uuid>,
    /// `@showself` is held.
    self_hidden: bool,
    /// `@showselfhead` is held.
    self_head_hidden: bool,
    /// `@viewnote` is held.
    notecards_blocked: bool,
    /// `@viewscript` is held.
    scripts_blocked: bool,
    /// `@viewtexture` is held.
    textures_blocked: bool,
    /// `@edit` is held, which also takes "highlight transparent" away.
    edit_blocked: bool,
    /// `@viewtransparent` is held.
    transparent_blocked: bool,
    /// `@viewwireframe` is held.
    wireframe_blocked: bool,
}

impl RlvInfoHiding {
    /// What `state`'s restrictions hide; also [`RlvState::info_hiding`].
    #[must_use]
    pub fn of(state: &RlvState) -> Self {
        let has = |behaviour| state.has_behaviour(behaviour);
        let excepted = |behaviour, check| -> BTreeSet<Uuid> {
            state
                .exceptions()
                .filter(|entry| entry.behaviour == behaviour)
                .filter_map(|entry| match entry.option {
                    RlvExceptionOption::Avatar(id) => Some(id),
                    RlvExceptionOption::Channel(_) | RlvExceptionOption::Behaviour(_) => None,
                })
                .filter(|&id| state.is_exception(behaviour, RlvExceptionOption::Avatar(id), check))
                .collect()
        };
        Self {
            names_hidden: has(RlvBehaviour::Shownames),
            name_exceptions: excepted(RlvBehaviour::Shownames, RlvExceptionCheck::Automatic),
            name_tags_hidden: has(RlvBehaviour::Shownametags),
            name_tag_exceptions: excepted(RlvBehaviour::Shownametags, RlvExceptionCheck::Automatic),
            name_tag_distance: state
                .modifiers()
                .value(RlvModifier::ShownametagsDist)
                .as_float()
                .unwrap_or_default(),
            nearby_hidden: has(RlvBehaviour::Shownearby),
            location_hidden: has(RlvBehaviour::Showloc),
            minimap_hidden: has(RlvBehaviour::Showminimap),
            world_map_hidden: has(RlvBehaviour::Showworldmap),
            inventory_hidden: has(RlvBehaviour::Showinv),
            hover_text_all_hidden: has(RlvBehaviour::Showhovertextall),
            hover_text_world_hidden: has(RlvBehaviour::Showhovertextworld),
            hover_text_hud_hidden: has(RlvBehaviour::Showhovertexthud),
            // `@showhovertext:<uuid>` records its object as an exception and
            // is checked permissively: one object's word hides the text.
            hover_text_hidden_objects: excepted(
                RlvBehaviour::Showhovertext,
                RlvExceptionCheck::Permissive,
            ),
            self_hidden: has(RlvBehaviour::Showself),
            self_head_hidden: has(RlvBehaviour::Showselfhead),
            notecards_blocked: has(RlvBehaviour::Viewnote),
            scripts_blocked: has(RlvBehaviour::Viewscript),
            textures_blocked: has(RlvBehaviour::Viewtexture),
            edit_blocked: has(RlvBehaviour::Edit),
            transparent_blocked: has(RlvBehaviour::Viewtransparent),
            wireframe_blocked: has(RlvBehaviour::Viewwireframe),
        }
    }

    /// Whether anything at all is hidden — a surface may skip its filtering
    /// work when nothing is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether any name may be hidden (`!RlvActions::canShowName(SNC_DEFAULT)`
    /// with no avatar): `@shownames` is held, whatever its exceptions. Text
    /// that may mention anyone is filtered exactly when this holds.
    #[must_use]
    pub const fn names_hidden(&self) -> bool {
        self.names_hidden
    }

    /// Whether `avatar`'s name may be shown (`RlvActions::canShowName`): no
    /// `@shownames`, or `avatar` is one of its exceptions, or `avatar` is the
    /// user (`own`), whose own name is never hidden from them.
    #[must_use]
    pub fn can_show_name(&self, avatar: Uuid, own: Uuid) -> bool {
        !self.names_hidden || avatar == own || self.name_exceptions.contains(&avatar)
    }

    /// Whether `avatar`'s name tag may be drawn (`RlvActions::canShowNameTag`)
    /// when it stands `distance` metres from the user: no `@shownametags`, an
    /// exception for `avatar`, the user's own tag, or closer than the
    /// `@shownametags:<distance>` the restriction allows (a distance of `0`
    /// allows none).
    #[must_use]
    pub fn can_show_name_tag(&self, avatar: Uuid, own: Uuid, distance: f32) -> bool {
        if !self.name_tags_hidden || avatar == own || self.name_tag_exceptions.contains(&avatar) {
            return true;
        }
        self.name_tag_distance != 0.0
            && distance * distance < self.name_tag_distance * self.name_tag_distance
    }

    /// Whether the user may see that there is anyone nearby at all
    /// (`RlvActions::canShowNearbyAgents`, `@shownearby`): the nearby people
    /// list, the radar and the voice speakers list empty out when not.
    #[must_use]
    pub const fn can_show_nearby_agents(&self) -> bool {
        !self.nearby_hidden
    }

    /// Whether the user may know where they are (`RlvActions::canShowLocation`,
    /// `@showloc`).
    #[must_use]
    pub const fn can_show_location(&self) -> bool {
        !self.location_hidden
    }

    /// Whether the mini-map may be shown (`@showminimap`).
    #[must_use]
    pub const fn can_show_minimap(&self) -> bool {
        !self.minimap_hidden
    }

    /// Whether the world map may be shown (`@showworldmap`).
    #[must_use]
    pub const fn can_show_world_map(&self) -> bool {
        !self.world_map_hidden
    }

    /// Whether the inventory may be shown (`@showinv`).
    #[must_use]
    pub const fn can_show_inventory(&self) -> bool {
        !self.inventory_hidden
    }

    /// Whether the hover text of `object`, floating at `place`, may be drawn
    /// (`RlvActions::canShowHoverText`): not while `@showhovertextall` holds,
    /// nor `@showhovertextworld` on a world object or body attachment, nor
    /// `@showhovertexthud` on a HUD, nor `@showhovertext:<object>` on that one
    /// object. Only a prim (a volume) carries hover text the reference
    /// filters; trees and grass never carry any.
    #[must_use]
    pub fn can_show_hover_text(&self, object: Uuid, place: RlvHoverTextPlace) -> bool {
        !(self.hover_text_all_hidden
            || (self.hover_text_world_hidden && place == RlvHoverTextPlace::World)
            || (self.hover_text_hud_hidden && place == RlvHoverTextPlace::Hud)
            || self.hover_text_hidden_objects.contains(&object))
    }

    /// Whether the user's own avatar is drawn at all (`@showself`;
    /// `LLAgent::needsRenderAvatar`).
    #[must_use]
    pub const fn can_show_self(&self) -> bool {
        !self.self_hidden
    }

    /// Whether the user's own head is drawn (`@showselfhead`;
    /// `LLAgent::needsRenderHead`).
    #[must_use]
    pub const fn can_show_self_head(&self) -> bool {
        !self.self_head_hidden
    }

    /// Whether one of the user's own body attachments, on a point of `group`,
    /// is drawn (`LLVOAvatarSelf::updateAttachmentVisibility`): none under
    /// `@showself`, none on the head under `@showselfhead`. A HUD is always
    /// drawn.
    #[must_use]
    pub fn can_show_own_attachment(&self, group: RlvAttachGroup) -> bool {
        group == RlvAttachGroup::Hud
            || (!self.self_hidden && !(self.self_head_hidden && group == RlvAttachGroup::Head))
    }

    /// Whether a preview window of `kind` may open (`@viewnote`, `@viewscript`,
    /// `@viewtexture`; `RlvUIEnabler::filterFloaterViewXXX`).
    #[must_use]
    pub const fn can_view(&self, kind: RlvViewKind) -> bool {
        match kind {
            RlvViewKind::Notecard => !self.notecards_blocked,
            RlvViewKind::Script => !self.scripts_blocked,
            RlvViewKind::Texture => !self.textures_blocked,
        }
    }

    /// Whether "highlight transparent" may be switched on
    /// (`RlvActions::canHighlightTransparent`).
    ///
    /// The reference refuses it under `@edit` and — its comment says
    /// "specifically prevented from highlighting transparent faces", its code
    /// asks `@showloc` — under `@showloc`, while `@viewtransparent` only
    /// switches it off when taken and then lets the user switch it back on.
    /// Both of the reference's conditions are kept and `@viewtransparent` is
    /// added, which is what its comment and its toggle handler meant.
    #[must_use]
    pub const fn can_highlight_transparent(&self) -> bool {
        !self.edit_blocked && !self.location_hidden && !self.transparent_blocked
    }

    /// Whether wireframe rendering may be switched on, as far as the held
    /// restrictions go (`@viewwireframe`). The reference also refuses it while
    /// a HUD is locked on ([`RlvLocks::has_locked_hud`](crate::RlvLocks::has_locked_hud)),
    /// which needs the worn attachments, so the caller asks that too
    /// (`RlvActions::canViewWireframe`).
    #[must_use]
    pub const fn can_view_wireframe(&self) -> bool {
        !self.wireframe_blocked
    }

    /// Whether About Land may open on a parcel the user has `access` to
    /// (`RlvUIEnabler::canViewParcelProperties`): always without `@showloc`;
    /// under it only on the user's own land or a group's land they may return
    /// objects on, so a land owner can still manage it.
    #[must_use]
    pub const fn can_view_parcel_properties(&self, access: RlvParcelAccess) -> bool {
        if !self.location_hidden {
            return true;
        }
        match access {
            RlvParcelAccess::Owned => true,
            RlvParcelAccess::GroupOwned { can_return } => can_return,
            RlvParcelAccess::Unknown
            | RlvParcelAccess::OthersSelected
            | RlvParcelAccess::Foreign => false,
        }
    }

    /// Whether Region / Estate may open (`RlvUIEnabler::canViewRegionProperties`):
    /// always without `@showloc`; under it only for the region's owner or an
    /// estate manager (`manages`).
    #[must_use]
    pub const fn can_view_region_properties(&self, manages: bool) -> bool {
        !self.location_hidden || manages
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use uuid::Uuid;

    use super::{RlvHoverTextPlace, RlvInfoHiding, RlvParcelAccess, RlvViewKind};
    use crate::parse_chat_line;
    use crate::query::RlvAttachGroup;
    use crate::state::RlvState;

    /// The error every test returns.
    type TestError = Box<dyn std::error::Error>;

    /// A state after `object` sent `line`.
    fn holding(object: Uuid, line: &str) -> Result<RlvState, TestError> {
        let mut state = RlvState::new();
        apply(&mut state, object, line)?;
        Ok(state)
    }

    /// Apply every command of `line` from `object`.
    fn apply(state: &mut RlvState, object: Uuid, line: &str) -> Result<(), TestError> {
        for command in parse_chat_line(line).ok_or("not an RLV line")? {
            state.apply(object, &command?);
        }
        Ok(())
    }

    /// The collar every test's restrictions come from.
    const COLLAR: Uuid = Uuid::from_u128(1);
    /// The user.
    const OWN: Uuid = Uuid::from_u128(2);
    /// Another resident.
    const STRANGER: Uuid = Uuid::from_u128(3);
    /// A friend the collar lets through.
    const FRIEND: Uuid = Uuid::from_u128(4);

    #[test]
    fn nothing_held_hides_nothing() {
        let hiding = RlvState::new().info_hiding();
        assert!(hiding.is_empty());
        assert!(hiding.can_show_name(STRANGER, OWN));
        assert!(hiding.can_show_name_tag(STRANGER, OWN, 1000.0));
        assert!(hiding.can_show_location());
        assert!(hiding.can_show_hover_text(STRANGER, RlvHoverTextPlace::Hud));
        assert!(hiding.can_highlight_transparent());
    }

    #[test]
    fn shownames_hides_all_but_the_user_and_exceptions() -> Result<(), TestError> {
        let state = holding(COLLAR, &format!("@shownames=n,shownames:{FRIEND}=n"))?;
        let hiding = state.info_hiding();
        assert!(hiding.names_hidden());
        assert!(!hiding.can_show_name(STRANGER, OWN));
        assert!(hiding.can_show_name(OWN, OWN));
        assert!(hiding.can_show_name(FRIEND, OWN));
        Ok(())
    }

    #[test]
    fn a_second_collar_withholds_a_strict_exception() -> Result<(), TestError> {
        // Another collar's exception lets a friend through an ordinary
        // `@shownames`, but not one taken strict with `_sec`: then only an
        // exception every holder granted counts.
        let mut state = holding(COLLAR, &format!("@shownames=n,shownames:{FRIEND}=n"))?;
        apply(&mut state, Uuid::from_u128(9), "@shownames=n")?;
        assert!(state.info_hiding().can_show_name(FRIEND, OWN));
        apply(&mut state, Uuid::from_u128(9), "@shownames_sec=n")?;
        assert!(!state.info_hiding().can_show_name(FRIEND, OWN));
        Ok(())
    }

    #[test]
    fn shownametags_keeps_near_tags_and_exceptions() -> Result<(), TestError> {
        let state = holding(COLLAR, &format!("@shownametags=n,shownametags:{FRIEND}=n"))?;
        let hiding = state.info_hiding();
        assert!(!hiding.can_show_name_tag(STRANGER, OWN, 0.5));
        assert!(hiding.can_show_name_tag(FRIEND, OWN, 50.0));
        assert!(hiding.can_show_name_tag(OWN, OWN, 0.0));

        let near = holding(COLLAR, "@shownametags:5=n")?.info_hiding();
        assert!(near.can_show_name_tag(STRANGER, OWN, 4.9));
        assert!(!near.can_show_name_tag(STRANGER, OWN, 5.0));
        Ok(())
    }

    #[test]
    fn hover_text_hides_by_place_and_object() -> Result<(), TestError> {
        let world = holding(COLLAR, "@showhovertextworld=n")?.info_hiding();
        assert!(!world.can_show_hover_text(STRANGER, RlvHoverTextPlace::World));
        assert!(world.can_show_hover_text(STRANGER, RlvHoverTextPlace::Hud));

        let hud = holding(COLLAR, "@showhovertexthud=n")?.info_hiding();
        assert!(hud.can_show_hover_text(STRANGER, RlvHoverTextPlace::World));
        assert!(!hud.can_show_hover_text(STRANGER, RlvHoverTextPlace::Hud));

        let all = holding(COLLAR, "@showhovertextall=n")?.info_hiding();
        assert!(!all.can_show_hover_text(STRANGER, RlvHoverTextPlace::World));
        assert!(!all.can_show_hover_text(STRANGER, RlvHoverTextPlace::Hud));

        let one = holding(COLLAR, &format!("@showhovertext:{FRIEND}=n"))?.info_hiding();
        assert!(!one.can_show_hover_text(FRIEND, RlvHoverTextPlace::World));
        assert!(one.can_show_hover_text(STRANGER, RlvHoverTextPlace::World));
        Ok(())
    }

    #[test]
    fn showself_hides_body_attachments_and_showselfhead_the_head() -> Result<(), TestError> {
        let body = holding(COLLAR, "@showself=n")?.info_hiding();
        assert!(!body.can_show_self());
        assert!(!body.can_show_own_attachment(RlvAttachGroup::Legs));
        assert!(body.can_show_own_attachment(RlvAttachGroup::Hud));

        let head = holding(COLLAR, "@showselfhead=n")?.info_hiding();
        assert!(head.can_show_self());
        assert!(!head.can_show_self_head());
        assert!(!head.can_show_own_attachment(RlvAttachGroup::Head));
        assert!(head.can_show_own_attachment(RlvAttachGroup::Torso));
        Ok(())
    }

    #[test]
    fn showloc_keeps_land_management_open_to_its_manager() -> Result<(), TestError> {
        let hiding = holding(COLLAR, "@showloc=n")?.info_hiding();
        assert!(!hiding.can_show_location());
        assert!(hiding.can_view_parcel_properties(RlvParcelAccess::Owned));
        assert!(
            hiding.can_view_parcel_properties(RlvParcelAccess::GroupOwned { can_return: true })
        );
        assert!(
            !hiding.can_view_parcel_properties(RlvParcelAccess::GroupOwned { can_return: false })
        );
        assert!(!hiding.can_view_parcel_properties(RlvParcelAccess::Foreign));
        assert!(hiding.can_view_region_properties(true));
        assert!(!hiding.can_view_region_properties(false));
        // The reference also takes "highlight transparent" away under @showloc.
        assert!(!hiding.can_highlight_transparent());
        Ok(())
    }

    #[test]
    fn the_view_family_and_render_modes() -> Result<(), TestError> {
        let hiding = holding(
            COLLAR,
            "@viewnote=n,viewtexture=n,viewtransparent=n,viewwireframe=n,showinv=n,\
             showminimap=n,showworldmap=n,shownearby=n",
        )?
        .info_hiding();
        assert_eq!(
            [
                RlvViewKind::Notecard,
                RlvViewKind::Script,
                RlvViewKind::Texture
            ]
            .map(|kind| hiding.can_view(kind)),
            [false, true, false]
        );
        assert!(!hiding.can_highlight_transparent());
        assert!(!hiding.can_view_wireframe());
        assert!(!hiding.can_show_inventory());
        assert!(!hiding.can_show_minimap());
        assert!(!hiding.can_show_world_map());
        assert!(!hiding.can_show_nearby_agents());
        Ok(())
    }

    #[test]
    fn edit_takes_highlight_transparent_away() -> Result<(), TestError> {
        let hiding = holding(COLLAR, "@edit=n")?.info_hiding();
        assert!(!hiding.can_highlight_transparent());
        assert!(hiding.can_view_wireframe());
        assert_eq!(RlvInfoHiding::default(), RlvState::new().info_hiding());
        Ok(())
    }
}
