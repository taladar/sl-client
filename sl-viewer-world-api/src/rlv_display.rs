//! The **one filter** every display surface passes a name, a place or hover
//! text through before the user sees it — the viewer's side of RLV's
//! information-hiding family (`@shownames`, `@showloc`, `@shownearby`, …).
//!
//! The rules themselves are [`RlvDisplayRules`], kept in step with the held
//! restrictions by the RLV layer. What they cannot do alone is *rewrite*: a
//! hidden resident's name becomes an anonym only when somebody knows their
//! name, and a hidden region's name is only found in a line by knowing which
//! regions there are. [`RlvDisplayFilter`] is the system parameter that knows
//! both — the rules, the user's own id, the regions the viewer holds and the
//! parcel the user stands on — and hands the rewriting to `sl-rlv`'s
//! [anonymiser](sl_rlv::anonym), so a chat line, a notice, a tooltip and a
//! name tag all come out of the same door.
//!
//! The avatar name cache is *not* part of the parameter: half the surfaces
//! that draw names hold it mutably, and one system cannot borrow a resource
//! both ways. They pass it in.
//!
//! What a hidden place reads as is translated; the RLV layer keeps the
//! current locale's words in [`RlvHiddenTexts`].

use std::borrow::Cow;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use sl_client_bevy::{AgentKey, SlAgentParcel, SlIdentity, SlRegionIdentity, Uuid};
use sl_rlv::anonym::{self, RlvKnownName};
use sl_rlv::{RlvHoverTextPlace, RlvInfoHiding};

use crate::AvatarState;
use crate::rlv::RlvDisplayRules;

/// What a hidden place reads as, in the current locale (`hidden_region`,
/// `hidden_parcel` and `hidden_generic` in the reference's
/// `rlva_strings.xml`). The defaults are the reference's English.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct RlvHiddenTexts {
    /// A region's name.
    pub region: String,
    /// A parcel's name.
    pub parcel: String,
    /// Any other detail of where the user is.
    pub generic: String,
}

impl Default for RlvHiddenTexts {
    fn default() -> Self {
        Self {
            region: anonym::HIDDEN_REGION.to_owned(),
            parcel: anonym::HIDDEN_PARCEL.to_owned(),
            generic: anonym::HIDDEN_GENERIC.to_owned(),
        }
    }
}

/// The rules a viewer with no RLV layer (or RLV switched off) answers with:
/// nothing hidden.
static NOTHING_HIDDEN: std::sync::LazyLock<RlvInfoHiding> =
    std::sync::LazyLock::new(RlvInfoHiding::default);

/// The information-hiding filter — see the module documentation.
#[derive(Debug, SystemParam)]
#[expect(
    clippy::module_name_repetitions,
    reason = "the RLV display filter, named alongside RlvDisplayRules and \
              RlvGate, which every surface imports by that name"
)]
pub struct RlvDisplayFilter<'w, 's> {
    /// What the held restrictions hide; absent without an RLV layer.
    rules: Option<Res<'w, RlvDisplayRules>>,
    /// What a hidden place reads as.
    texts: Option<Res<'w, RlvHiddenTexts>>,
    /// The user's own id, whose name is never hidden from them.
    identity: Option<Res<'w, SlIdentity>>,
    /// The parcel the user stands on, whose name `@showloc` hides.
    parcel: Option<Res<'w, SlAgentParcel>>,
    /// Every region the viewer holds, whose names `@showloc` hides.
    regions: Query<'w, 's, &'static SlRegionIdentity>,
}

impl RlvDisplayFilter<'_, '_> {
    /// The rules in force.
    #[must_use]
    pub fn rules(&self) -> &RlvInfoHiding {
        self.rules
            .as_deref()
            .map_or(&NOTHING_HIDDEN, |rules| &rules.0)
    }

    /// Whether the rules changed since this system last ran — the moment a
    /// surface that caches what it showed has to show it again.
    #[must_use]
    pub fn is_changed(&self) -> bool {
        self.rules.as_ref().is_some_and(DetectChanges::is_changed)
    }

    /// The user's own agent id (nil before login).
    #[must_use]
    pub fn own(&self) -> Uuid {
        self.identity
            .as_ref()
            .and_then(|identity| identity.agent_id)
            .map(|agent| agent.uuid())
            .unwrap_or_default()
    }

    /// Whether `agent`'s name may be shown (`RlvActions::canShowName`).
    #[must_use]
    pub fn can_show_name(&self, agent: Uuid) -> bool {
        self.rules().can_show_name(agent, self.own())
    }

    /// Whether the user may know where they are (`@showloc`).
    #[must_use]
    pub fn can_show_location(&self) -> bool {
        self.rules().can_show_location()
    }

    /// The anonym `agent` reads as, from their legacy name when the cache
    /// holds it and from `fallback` (a name the wire carried) otherwise —
    /// the reference's `getAnonym(av_name)` / `getAnonym(mFromName)` pair.
    #[must_use]
    pub fn anonym_of(avatars: &AvatarState, agent: AgentKey, fallback: &str) -> &'static str {
        anonym::anonym(avatars.name_of(agent).unwrap_or(fallback))
    }

    /// `shown` — the name a surface was about to draw for `agent` — or their
    /// anonym when `@shownames` hides it.
    #[must_use]
    pub fn avatar_name<'name>(
        &self,
        avatars: &AvatarState,
        agent: AgentKey,
        shown: &'name str,
    ) -> Cow<'name, str> {
        if self.can_show_name(agent.uuid()) {
            Cow::Borrowed(shown)
        } else {
            Cow::Borrowed(Self::anonym_of(avatars, agent, shown))
        }
    }

    /// The name an offer, a request or a script's message from `agent` names
    /// them by: their anonym while `@shownames` hides them **and** they are
    /// nearby — someone far away cannot be picked out in the room, so the
    /// reference (`LLOfferInfo`, `LLIMProcessing`) shows them as they are.
    /// The reference also leaves the name alone while an IM session or the
    /// profile with them is open; this viewer hides it then too.
    #[must_use]
    pub fn sender_name<'name>(
        &self,
        avatars: &AvatarState,
        agent: AgentKey,
        shown: &'name str,
    ) -> Cow<'name, str> {
        if self.can_show_name(agent.uuid()) || !avatars.is_nearby(agent) {
            Cow::Borrowed(shown)
        } else {
            Cow::Borrowed(Self::anonym_of(avatars, agent, shown))
        }
    }

    /// The name to draw for `agent` — [`AvatarState::label_text`] through
    /// [`Self::avatar_name`].
    #[must_use]
    pub fn avatar_label(&self, avatars: &AvatarState, agent: AgentKey) -> String {
        if self.can_show_name(agent.uuid()) {
            avatars.label_text(agent)
        } else {
            Self::anonym_of(avatars, agent, &avatars.label_text(agent)).to_owned()
        }
    }

    /// The region name to draw: `name`, or the hidden-region text under
    /// `@showloc`.
    #[must_use]
    pub fn region_name<'name>(&self, name: &'name str) -> Cow<'name, str> {
        if self.can_show_location() {
            Cow::Borrowed(name)
        } else {
            Cow::Owned(self.hidden_texts().region.clone())
        }
    }

    /// The parcel name to draw: `name`, or the hidden-parcel text under
    /// `@showloc`.
    #[must_use]
    pub fn parcel_name<'name>(&self, name: &'name str) -> Cow<'name, str> {
        if self.can_show_location() {
            Cow::Borrowed(name)
        } else {
            Cow::Owned(self.hidden_texts().parcel.clone())
        }
    }

    /// Any other location detail to draw (coordinates, a SLURL): `text`, or
    /// the generic hidden text under `@showloc`.
    #[must_use]
    pub fn location_detail<'text>(&self, text: &'text str) -> Cow<'text, str> {
        if self.can_show_location() {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(self.hidden_texts().generic.clone())
        }
    }

    /// What a hidden place reads as.
    #[must_use]
    pub fn hidden_texts(&self) -> RlvHiddenTexts {
        self.texts.as_deref().cloned().unwrap_or_default()
    }

    /// Every nearby resident the cache can name — the reference's
    /// `LLWorld::getAvatars` with each one's display and legacy names.
    fn nearby_names(avatars: &AvatarState) -> Vec<RlvKnownName> {
        avatars
            .known_agents()
            .into_iter()
            .filter_map(|(agent, _)| {
                let record = avatars.name_record(agent)?;
                let legacy = record.legacy.clone()?;
                let display = record
                    .preferred_name()
                    .map_or_else(|| legacy.clone(), str::to_owned);
                Some(RlvKnownName::new(agent.uuid(), display, legacy))
            })
            .collect()
    }

    /// Hide every location detail in `text` under `@showloc`
    /// (`RlvUtil::filterLocation`): the names of the regions the viewer holds
    /// and of the parcel the user stands on.
    pub fn filter_location(&self, text: &mut String) {
        if self.can_show_location() {
            return;
        }
        let texts = self.hidden_texts();
        let regions: Vec<String> = self
            .regions
            .iter()
            .filter_map(|region| region.0.sim_name.as_ref().map(ToString::to_string))
            .collect();
        let parcel = self
            .parcel
            .as_ref()
            .and_then(|parcel| parcel.current.as_ref())
            .map(|parcel| parcel.name.clone());
        anonym::filter_location_with(
            text,
            regions.iter().map(String::as_str),
            parcel.as_deref(),
            &texts.region,
            &texts.parcel,
        );
    }

    /// Hide every nearby resident's name in `text` under `@shownames`
    /// (`RlvUtil::filterNames`), and their mention links.
    pub fn filter_names(&self, text: &mut String, avatars: &AvatarState) {
        if !self.rules().names_hidden() {
            return;
        }
        anonym::filter_names(
            text,
            self.rules(),
            self.own(),
            &Self::nearby_names(avatars),
            true,
            false,
        );
    }

    /// Turn every mention link of a hidden resident in `text` into their
    /// anonym (`RlvUtil::filterMentions`) — what is done even to a resident's
    /// own words, whose other names are left alone.
    pub fn filter_mentions(&self, text: &mut String, avatars: &AvatarState) {
        if !self.rules().names_hidden() {
            return;
        }
        anonym::filter_mentions(text, self.rules(), self.own(), |agent| {
            avatars.name_of(AgentKey::from(agent)).map(str::to_owned)
        });
    }

    /// A nearby chat line as it may be shown (`process_chat_from_simulator`
    /// and `LLFloaterIMNearbyChatHandler::processChat` under RLVa): a hidden
    /// resident speaks under their anonym; an object's or the system's name and
    /// words lose every location and hidden name in them; and a mention of a
    /// hidden resident reads as their anonym whoever spoke.
    #[must_use]
    pub fn heard_chat(
        &self,
        message: &sl_client_bevy::ChatMessage,
        avatars: &AvatarState,
    ) -> sl_client_bevy::ChatMessage {
        let mut heard = message.clone();
        let rules = self.rules();
        if rules.is_empty() {
            return heard;
        }
        if let sl_client_bevy::ChatSource::Agent(agent) = message.source {
            if !self.can_show_name(agent.uuid()) {
                Self::anonym_of(avatars, agent, &message.from_name)
                    .clone_into(&mut heard.from_name);
            }
            self.filter_mentions(&mut heard.message, avatars);
        } else {
            self.filter_names(&mut heard.from_name, avatars);
            self.filter_location(&mut heard.message);
            self.filter_names(&mut heard.message, avatars);
        }
        heard
    }

    /// Free text from anyone but a resident — an object's chat, a system
    /// notice, an alert — with every place and every hidden name taken out:
    /// the reference's `filterLocation` then `filterNames` pair, applied
    /// wherever it lets text through that no resident wrote.
    #[must_use]
    pub fn filter_text(&self, text: &str, avatars: &AvatarState) -> String {
        let mut text = text.to_owned();
        if self.rules().is_empty() {
            return text;
        }
        self.filter_location(&mut text);
        self.filter_names(&mut text, avatars);
        text
    }

    /// The hover text of `object` floating at `place`, as it may be drawn
    /// (`LLHUDText::setString` under RLVa): `None` when the restrictions hide
    /// it, else the text with the location and — under `@shownames`, or with
    /// every name *cleared* under `@shownearby` — the nearby names taken out.
    #[must_use]
    pub fn hover_text(
        &self,
        object: Uuid,
        place: RlvHoverTextPlace,
        text: &str,
        avatars: &AvatarState,
    ) -> Option<String> {
        let rules = self.rules();
        if !rules.can_show_hover_text(object, place) {
            return None;
        }
        let mut text = text.to_owned();
        if rules.is_empty() {
            return Some(text);
        }
        self.filter_location(&mut text);
        let nearby_shown = rules.can_show_nearby_agents();
        if rules.names_hidden() || !nearby_shown {
            anonym::filter_names(
                &mut text,
                rules,
                self.own(),
                &Self::nearby_names(avatars),
                true,
                !nearby_shown,
            );
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests;
