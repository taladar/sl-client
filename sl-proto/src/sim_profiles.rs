//! The simulator side of profiles: the profile, pick and classified requests a
//! [`SimSession`] decodes into typed [`ServerEvent`]s, and the replies it sends
//! back, each the inverse of the client's decoding of the same message.
//!
//! Five of the reads travel as their own messages (`AvatarPropertiesRequest`,
//! `ClassifiedInfoRequest`) or as edits (`AvatarPropertiesUpdate`,
//! `AvatarInterestsUpdate`, `AvatarNotesUpdate`, `PickInfoUpdate`,
//! `PickDelete`, `PickGodDelete`, `ClassifiedInfoUpdate`, `ClassifiedDelete`,
//! `ClassifiedGodDelete`); four ride a `GenericMessage`: `avatarpicksrequest`,
//! `avatarnotesrequest`, `avatarclassifiedsrequest` and `pickinforequest`.
//!
//! Both grids answer a generic request only when its method name is
//! NUL-terminated, as the reference's `addString` packs it (`profiles`,
//! 2026-10-15): without the terminator neither Second Life nor OpenSim said
//! anything. So a request whose method lacks one is not decoded here; it
//! reaches the driver verbatim as [`ServerEvent::ClientMessage`], which a
//! driver imitating either grid leaves unanswered. The same goes for a request
//! whose parameters do not read as the ids the method names.
//!
//! Like the rest of [`SimSession`], nothing here keeps profiles: what a
//! profile holds, which replies a grid volunteers after an edit, and what a
//! listing costs are the driver's.

use std::time::Instant;

use sl_types::key::{AgentKey, ClassifiedKey, ParcelKey, TextureKey};
use sl_types::map::GlobalCoordinates;
use sl_wire::messages::{
    AnyMessage, AvatarClassifiedReply, AvatarClassifiedReplyAgentDataBlock,
    AvatarClassifiedReplyDataBlock, AvatarGroupsReply, AvatarGroupsReplyAgentDataBlock,
    AvatarGroupsReplyGroupDataBlock, AvatarGroupsReplyNewGroupDataBlock, AvatarInterestsReply,
    AvatarInterestsReplyAgentDataBlock, AvatarInterestsReplyPropertiesDataBlock, AvatarNotesReply,
    AvatarNotesReplyAgentDataBlock, AvatarNotesReplyDataBlock, AvatarPicksReply,
    AvatarPicksReplyAgentDataBlock, AvatarPicksReplyDataBlock, AvatarPropertiesReply,
    AvatarPropertiesReplyAgentDataBlock, AvatarPropertiesReplyPropertiesDataBlock,
    ClassifiedInfoReply, ClassifiedInfoReplyAgentDataBlock, ClassifiedInfoReplyDataBlock,
    GenericMessage, GenericMessageAgentDataBlock, GenericMessageMethodDataBlock,
    GenericMessageParamListBlock, PickInfoReply, PickInfoReplyAgentDataBlock,
    PickInfoReplyDataBlock,
};
use uuid::Uuid;

use crate::bookkeeping_ids::QueryId;
use crate::sim_session::{trimmed_string, with_nul, with_nul_unless_empty};
use crate::split::{MAX_VARIABLE_BLOCKS, fill_messages_or_one_empty};
use crate::types::{
    AvatarClassified, AvatarGroupMembership, AvatarInterests, AvatarPick, AvatarProperties,
    ClassifiedCategory, ClassifiedClickStats, ClassifiedInfo, ClassifiedUpdate, InterestsUpdate,
    PickInfo, PickKey, PickUpdate, ProfileUpdate, Reliability,
};
use crate::{Error, ServerEvent, SimSession};

/// The generic method asking for an avatar's picks.
const AVATAR_PICKS_REQUEST: &str = "avatarpicksrequest";
/// The generic method asking for the agent's notes about an avatar.
const AVATAR_NOTES_REQUEST: &str = "avatarnotesrequest";
/// The generic method asking for an avatar's classifieds.
const AVATAR_CLASSIFIEDS_REQUEST: &str = "avatarclassifiedsrequest";
/// The generic method asking for one pick's details.
const PICK_INFO_REQUEST: &str = "pickinforequest";
/// The generic method stating a classified's click counts.
const CLASSIFIED_CLICK_THROUGH: &str = "classifiedclickthrough";

/// A nil id as `None`, any other as the key it names.
fn optional<K: From<Uuid>>(id: Uuid) -> Option<K> {
    (!id.is_nil()).then(|| K::from(id))
}

/// `key`'s id, or nil for `None`.
fn or_nil<K>(key: Option<K>, uuid: impl Fn(K) -> Uuid) -> Uuid {
    key.map_or_else(Uuid::nil, uuid)
}

/// The [`GlobalCoordinates`] a wire `LLVector3d` names.
const fn global(position: [f64; 3]) -> GlobalCoordinates {
    let [x, y, z] = position;
    GlobalCoordinates::new(x, y, z)
}

/// The wire `LLVector3d` of `position`.
const fn global_to_wire(position: GlobalCoordinates) -> [f64; 3] {
    [position.x(), position.y(), position.z()]
}

/// A generic request's parameter `index` as an id, where it is one.
fn uuid_param(params: &[GenericMessageParamListBlock], index: usize) -> Option<Uuid> {
    let block = params.get(index)?;
    Uuid::parse_str(trimmed_string(&block.parameter).trim()).ok()
}

/// The typed event a profile `GenericMessage` stands for, or `None` for any
/// other method, a method name sent without its NUL terminator, and
/// parameters that do not read as the ids the method names (see the module
/// documentation).
fn generic_profile_event(message: &GenericMessage) -> Option<ServerEvent> {
    let method = core::str::from_utf8(message.method_data.method.strip_suffix(b"\0")?).ok()?;
    let params = &message.param_list;
    match method {
        AVATAR_PICKS_REQUEST => Some(ServerEvent::RequestAvatarPicks {
            target_id: AgentKey::from(uuid_param(params, 0)?),
        }),
        AVATAR_NOTES_REQUEST => Some(ServerEvent::RequestAvatarNotes {
            target_id: AgentKey::from(uuid_param(params, 0)?),
        }),
        AVATAR_CLASSIFIEDS_REQUEST => Some(ServerEvent::RequestAvatarClassifieds {
            target_id: AgentKey::from(uuid_param(params, 0)?),
        }),
        PICK_INFO_REQUEST => Some(ServerEvent::RequestPickInfo {
            creator_id: AgentKey::from(uuid_param(params, 0)?),
            pick_id: PickKey::from(uuid_param(params, 1)?),
        }),
        _other => None,
    }
}

/// The typed event a profile, pick or classified request stands for, or
/// `None` for any other message (which the session dispatches as usual).
///
/// # Errors
///
/// Returns a wire error where a classified's listing price is negative.
pub(crate) fn profile_server_event(message: &AnyMessage) -> Result<Option<ServerEvent>, Error> {
    let event = match message {
        AnyMessage::AvatarPropertiesRequest(request) => ServerEvent::RequestAvatarProperties {
            avatar_id: AgentKey::from(request.agent_data.avatar_id),
        },
        AnyMessage::AvatarPropertiesUpdate(update) => {
            let data = &update.properties_data;
            ServerEvent::UpdateAvatarProperties(ProfileUpdate {
                image_id: TextureKey::from(data.image_id),
                fl_image_id: TextureKey::from(data.fl_image_id),
                about_text: trimmed_string(&data.about_text),
                fl_about_text: trimmed_string(&data.fl_about_text),
                allow_publish: data.allow_publish,
                mature_publish: data.mature_publish,
                profile_url: trimmed_string(&data.profile_url),
                // UDP has no field for it.
                hide_age: None,
            })
        }
        AnyMessage::AvatarInterestsUpdate(update) => {
            let data = &update.properties_data;
            ServerEvent::UpdateAvatarInterests(InterestsUpdate {
                want_to_mask: data.want_to_mask,
                want_to_text: trimmed_string(&data.want_to_text),
                skills_mask: data.skills_mask,
                skills_text: trimmed_string(&data.skills_text),
                languages_text: trimmed_string(&data.languages_text),
            })
        }
        AnyMessage::AvatarNotesUpdate(update) => ServerEvent::UpdateAvatarNotes {
            target_id: AgentKey::from(update.data.target_id),
            notes: trimmed_string(&update.data.notes),
        },
        AnyMessage::PickInfoUpdate(update) => {
            let data = &update.data;
            ServerEvent::UpdatePick {
                creator_id: AgentKey::from(data.creator_id),
                top_pick: data.top_pick,
                update: PickUpdate {
                    pick_id: PickKey::from(data.pick_id),
                    parcel_id: optional::<ParcelKey>(data.parcel_id),
                    name: trimmed_string(&data.name),
                    description: trimmed_string(&data.desc),
                    snapshot_id: optional::<TextureKey>(data.snapshot_id),
                    pos_global: global(data.pos_global),
                    sort_order: data.sort_order,
                    enabled: data.enabled,
                },
            }
        }
        AnyMessage::PickDelete(delete) => ServerEvent::DeletePick {
            pick_id: PickKey::from(delete.data.pick_id),
        },
        AnyMessage::PickGodDelete(delete) => ServerEvent::GodDeletePick {
            pick_id: PickKey::from(delete.data.pick_id),
            query_id: QueryId::from(delete.data.query_id),
        },
        AnyMessage::ClassifiedInfoRequest(request) => ServerEvent::RequestClassifiedInfo {
            classified_id: ClassifiedKey::from(request.data.classified_id),
        },
        AnyMessage::ClassifiedInfoUpdate(update) => {
            let data = &update.data;
            ServerEvent::UpdateClassified {
                update: ClassifiedUpdate {
                    classified_id: ClassifiedKey::from(data.classified_id),
                    category: ClassifiedCategory::from_u32(data.category),
                    name: trimmed_string(&data.name),
                    description: trimmed_string(&data.desc),
                    parcel_id: optional::<ParcelKey>(data.parcel_id),
                    snapshot_id: optional::<TextureKey>(data.snapshot_id),
                    pos_global: global(data.pos_global),
                    classified_flags: data.classified_flags,
                    price_for_listing: crate::types::linden_from_wire(
                        "PriceForListing",
                        data.price_for_listing,
                    )?,
                },
                parent_estate: data.parent_estate,
            }
        }
        AnyMessage::ClassifiedDelete(delete) => ServerEvent::DeleteClassified {
            classified_id: ClassifiedKey::from(delete.data.classified_id),
        },
        AnyMessage::ClassifiedGodDelete(delete) => ServerEvent::GodDeleteClassified {
            classified_id: ClassifiedKey::from(delete.data.classified_id),
            query_id: QueryId::from(delete.data.query_id),
        },
        AnyMessage::GenericMessage(generic) => match generic_profile_event(generic) {
            Some(event) => event,
            None => return Ok(None),
        },
        _other => return Ok(None),
    };
    Ok(Some(event))
}

#[expect(
    clippy::multiple_inherent_impl,
    reason = "the profile replies own their `impl SimSession` block, apart from the session's \
              canonical impl in `sim_session.rs`"
)]
impl SimSession {
    /// This circuit's agent id, nil before the circuit opened.
    fn profile_agent_uuid(&self) -> Uuid {
        self.agent_id().map_or_else(Uuid::nil, |agent| agent.uuid())
    }

    /// Sends an `AvatarPropertiesReply` of `profile` — the answer to
    /// [`ServerEvent::RequestAvatarProperties`] (the client's
    /// [`Event::AvatarProperties`](crate::Event::AvatarProperties)).
    ///
    /// `charter_member` goes out as its bytes with no terminator: the field is
    /// "usually U8", and Second Life sends the one byte `1` there while
    /// OpenSim sends nothing. `hide_age`, `customer_type` and `online` have no
    /// UDP field; the online state travels in `flags` (`0x10`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a text is longer than its field holds.
    pub fn send_avatar_properties_reply(
        &mut self,
        profile: &AvatarProperties,
        now: Instant,
    ) -> Result<(), Error> {
        let reply = AnyMessage::AvatarPropertiesReply(AvatarPropertiesReply {
            agent_data: AvatarPropertiesReplyAgentDataBlock {
                agent_id: self.profile_agent_uuid(),
                avatar_id: profile.avatar_id.uuid(),
            },
            properties_data: AvatarPropertiesReplyPropertiesDataBlock {
                image_id: profile.image_id.uuid(),
                fl_image_id: profile.fl_image_id.uuid(),
                partner_id: or_nil(profile.partner_id, |partner| partner.uuid()),
                about_text: with_nul_unless_empty(&profile.about_text),
                fl_about_text: with_nul_unless_empty(&profile.fl_about_text),
                born_on: with_nul_unless_empty(&profile.born_on),
                profile_url: with_nul_unless_empty(&profile.profile_url),
                charter_member: profile.charter_member.as_bytes().to_vec(),
                flags: profile.flags,
            },
        });
        self.push(&reply, Reliability::Reliable, now)
    }

    /// Sends an `AvatarInterestsReply` of `interests` — sent with the
    /// properties in answer to [`ServerEvent::RequestAvatarProperties`] (the
    /// client's [`Event::AvatarInterests`](crate::Event::AvatarInterests)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a text is longer than its field holds.
    pub fn send_avatar_interests_reply(
        &mut self,
        interests: &AvatarInterests,
        now: Instant,
    ) -> Result<(), Error> {
        let reply = AnyMessage::AvatarInterestsReply(AvatarInterestsReply {
            agent_data: AvatarInterestsReplyAgentDataBlock {
                agent_id: self.profile_agent_uuid(),
                avatar_id: interests.avatar_id.uuid(),
            },
            properties_data: AvatarInterestsReplyPropertiesDataBlock {
                want_to_mask: interests.want_to_mask,
                want_to_text: with_nul_unless_empty(&interests.want_to_text),
                skills_mask: interests.skills_mask,
                skills_text: with_nul_unless_empty(&interests.skills_text),
                languages_text: with_nul_unless_empty(&interests.languages_text),
            },
        });
        self.push(&reply, Reliability::Reliable, now)
    }

    /// Sends the `AvatarGroupsReply` messages listing `groups` for `avatar_id`
    /// — Second Life's third answer to
    /// [`ServerEvent::RequestAvatarProperties`]; OpenSim sends none (the
    /// client's [`Event::AvatarGroups`](crate::Event::AvatarGroups), one per
    /// message).
    ///
    /// As many messages as the list takes, as Second Life sends "one or more";
    /// an empty list is one message with no groups.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a name or title is longer than its field holds.
    pub fn send_avatar_groups_reply(
        &mut self,
        avatar_id: AgentKey,
        groups: &[AvatarGroupMembership],
        list_in_profile: bool,
        now: Instant,
    ) -> Result<(), Error> {
        let agent_id = self.profile_agent_uuid();
        let blocks: Vec<AvatarGroupsReplyGroupDataBlock> = groups
            .iter()
            .map(|group| AvatarGroupsReplyGroupDataBlock {
                group_powers: group.group_powers,
                accept_notices: group.accept_notices,
                group_title: with_nul(&group.group_title),
                group_id: group.group_id.uuid(),
                group_name: with_nul(&group.group_name),
                group_insignia_id: group.group_insignia_id.uuid(),
            })
            .collect();
        let messages = fill_messages_or_one_empty(blocks, MAX_VARIABLE_BLOCKS, |group_data| {
            AnyMessage::AvatarGroupsReply(AvatarGroupsReply {
                agent_data: AvatarGroupsReplyAgentDataBlock {
                    agent_id,
                    avatar_id: avatar_id.uuid(),
                },
                group_data,
                new_group_data: AvatarGroupsReplyNewGroupDataBlock { list_in_profile },
            })
        })?;
        for message in &messages {
            self.push(message, Reliability::Reliable, now)?;
        }
        Ok(())
    }

    /// Sends the `AvatarPicksReply` messages listing `target_id`'s `picks` —
    /// the answer to [`ServerEvent::RequestAvatarPicks`], and what both grids
    /// volunteer after a pick is made or edited (the client's
    /// [`Event::AvatarPicks`](crate::Event::AvatarPicks)). An empty list is one
    /// message with no picks, which is how both grids say "none".
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a name is longer than its field holds.
    pub fn send_avatar_picks_reply(
        &mut self,
        target_id: AgentKey,
        picks: &[AvatarPick],
        now: Instant,
    ) -> Result<(), Error> {
        let agent_id = self.profile_agent_uuid();
        let blocks: Vec<AvatarPicksReplyDataBlock> = picks
            .iter()
            .map(|pick| AvatarPicksReplyDataBlock {
                pick_id: pick.pick_id.uuid(),
                pick_name: with_nul(&pick.name),
            })
            .collect();
        let messages = fill_messages_or_one_empty(blocks, MAX_VARIABLE_BLOCKS, |data| {
            AnyMessage::AvatarPicksReply(AvatarPicksReply {
                agent_data: AvatarPicksReplyAgentDataBlock {
                    agent_id,
                    target_id: target_id.uuid(),
                },
                data,
            })
        })?;
        for message in &messages {
            self.push(message, Reliability::Reliable, now)?;
        }
        Ok(())
    }

    /// Sends an `AvatarNotesReply` of the agent's `notes` about `target_id` —
    /// the answer to [`ServerEvent::RequestAvatarNotes`] (the client's
    /// [`Event::AvatarNotes`](crate::Event::AvatarNotes)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if the notes are longer than the field holds.
    pub fn send_avatar_notes_reply(
        &mut self,
        target_id: AgentKey,
        notes: &str,
        now: Instant,
    ) -> Result<(), Error> {
        let reply = AnyMessage::AvatarNotesReply(AvatarNotesReply {
            agent_data: AvatarNotesReplyAgentDataBlock {
                agent_id: self.profile_agent_uuid(),
            },
            data: AvatarNotesReplyDataBlock {
                target_id: target_id.uuid(),
                notes: with_nul_unless_empty(notes),
            },
        });
        self.push(&reply, Reliability::Reliable, now)
    }

    /// Sends the `AvatarClassifiedReply` messages listing `target_id`'s
    /// `classifieds` — the answer to
    /// [`ServerEvent::RequestAvatarClassifieds`] (the client's
    /// [`Event::AvatarClassifieds`](crate::Event::AvatarClassifieds)). An
    /// empty list is one message with none.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a name is longer than its field holds.
    pub fn send_avatar_classified_reply(
        &mut self,
        target_id: AgentKey,
        classifieds: &[AvatarClassified],
        now: Instant,
    ) -> Result<(), Error> {
        let agent_id = self.profile_agent_uuid();
        let blocks: Vec<AvatarClassifiedReplyDataBlock> = classifieds
            .iter()
            .map(|classified| AvatarClassifiedReplyDataBlock {
                classified_id: classified.classified_id.uuid(),
                name: with_nul(&classified.name),
            })
            .collect();
        let messages = fill_messages_or_one_empty(blocks, MAX_VARIABLE_BLOCKS, |data| {
            AnyMessage::AvatarClassifiedReply(AvatarClassifiedReply {
                agent_data: AvatarClassifiedReplyAgentDataBlock {
                    agent_id,
                    target_id: target_id.uuid(),
                },
                data,
            })
        })?;
        for message in &messages {
            self.push(message, Reliability::Reliable, now)?;
        }
        Ok(())
    }

    /// Sends a `PickInfoReply` of `pick` — the answer to
    /// [`ServerEvent::RequestPickInfo`], and what both grids volunteer after a
    /// pick is made or edited (the client's
    /// [`Event::PickInfo`](crate::Event::PickInfo)). `user` is what the grid
    /// puts there: the parcel's owner on Second Life, the parcel's name on
    /// OpenSim.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a text is longer than its field holds.
    pub fn send_pick_info_reply(&mut self, pick: &PickInfo, now: Instant) -> Result<(), Error> {
        let reply = AnyMessage::PickInfoReply(PickInfoReply {
            agent_data: PickInfoReplyAgentDataBlock {
                agent_id: self.profile_agent_uuid(),
            },
            data: PickInfoReplyDataBlock {
                pick_id: pick.pick_id.uuid(),
                creator_id: pick.creator_id.uuid(),
                top_pick: pick.top_pick,
                parcel_id: pick.parcel_id.uuid(),
                name: with_nul(&pick.name),
                desc: with_nul(&pick.description),
                snapshot_id: or_nil(pick.snapshot_id, |snapshot| snapshot.uuid()),
                user: with_nul(&pick.user),
                original_name: with_nul(&pick.original_name),
                sim_name: with_nul_unless_empty(&sl_wire::region_name_to_wire(
                    pick.sim_name.as_ref(),
                )),
                pos_global: global_to_wire(pick.pos_global),
                sort_order: pick.sort_order,
                enabled: pick.enabled,
            },
        });
        self.push(&reply, Reliability::Reliable, now)
    }

    /// Sends a `ClassifiedInfoReply` of `classified` — the answer to
    /// [`ServerEvent::RequestClassifiedInfo`], and what Second Life volunteers
    /// after a classified is listed or edited (the client's
    /// [`Event::ClassifiedInfo`](crate::Event::ClassifiedInfo)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if a text is longer than its field holds or the price does not fit the
    /// wire's range.
    pub fn send_classified_info_reply(
        &mut self,
        classified: &ClassifiedInfo,
        now: Instant,
    ) -> Result<(), Error> {
        let reply = AnyMessage::ClassifiedInfoReply(ClassifiedInfoReply {
            agent_data: ClassifiedInfoReplyAgentDataBlock {
                agent_id: self.profile_agent_uuid(),
            },
            data: ClassifiedInfoReplyDataBlock {
                classified_id: classified.classified_id.uuid(),
                creator_id: classified.creator_id.uuid(),
                creation_date: classified.creation_date,
                expiration_date: classified.expiration_date,
                category: classified.category.to_u32(),
                name: with_nul(&classified.name),
                desc: with_nul(&classified.description),
                parcel_id: classified.parcel_id.uuid(),
                parent_estate: classified.parent_estate,
                snapshot_id: or_nil(classified.snapshot_id, |snapshot| snapshot.uuid()),
                sim_name: with_nul_unless_empty(&sl_wire::region_name_to_wire(
                    classified.sim_name.as_ref(),
                )),
                pos_global: global_to_wire(classified.pos_global),
                parcel_name: with_nul_unless_empty(&classified.parcel_name),
                classified_flags: classified.classified_flags,
                price_for_listing: crate::types::linden_to_wire(
                    "PriceForListing",
                    &classified.price_for_listing,
                )?,
            },
        });
        self.push(&reply, Reliability::Reliable, now)
    }

    /// Sends a `classifiedclickthrough` generic message of `stats` — Second
    /// Life's companion to every `ClassifiedInfoReply` (the client's
    /// [`Event::ClassifiedClickStats`](crate::Event::ClassifiedClickStats)).
    /// The message holds the classified's id and its teleport, map and profile
    /// counts, each NUL-terminated as the method name is; it has no room for
    /// the search counts, so [`search`](ClassifiedClickStats::search) is not
    /// sent.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoCircuit`] if the circuit is not open, or a wire error
    /// if the message fails to encode.
    pub fn send_classified_click_through(
        &mut self,
        stats: &ClassifiedClickStats,
        now: Instant,
    ) -> Result<(), Error> {
        let params = [
            stats.classified_id.uuid().to_string(),
            stats.teleport.to_string(),
            stats.map.to_string(),
            stats.profile.to_string(),
        ];
        let message = AnyMessage::GenericMessage(GenericMessage {
            agent_data: GenericMessageAgentDataBlock {
                agent_id: self.profile_agent_uuid(),
                session_id: self.session_id().unwrap_or_else(Uuid::nil),
                transaction_id: Uuid::nil(),
            },
            method_data: GenericMessageMethodDataBlock {
                method: with_nul(CLASSIFIED_CLICK_THROUGH),
                invoice: Uuid::nil(),
            },
            param_list: params
                .iter()
                .map(|parameter| GenericMessageParamListBlock {
                    parameter: with_nul(parameter),
                })
                .collect(),
        });
        self.push(&message, Reliability::Reliable, now)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AVATAR_CLASSIFIEDS_REQUEST, AVATAR_NOTES_REQUEST, AVATAR_PICKS_REQUEST, PICK_INFO_REQUEST,
        generic_profile_event,
    };
    use crate::types::PickKey;
    use crate::{AgentKey, ServerEvent};
    use pretty_assertions::assert_eq;
    use sl_wire::messages::{
        GenericMessage, GenericMessageAgentDataBlock, GenericMessageMethodDataBlock,
        GenericMessageParamListBlock,
    };
    use uuid::Uuid;

    /// A `GenericMessage` of `method` and `params`, each sent as the bytes
    /// given.
    fn generic(method: &[u8], params: &[&[u8]]) -> GenericMessage {
        GenericMessage {
            agent_data: GenericMessageAgentDataBlock {
                agent_id: Uuid::from_u128(1),
                session_id: Uuid::from_u128(2),
                transaction_id: Uuid::nil(),
            },
            method_data: GenericMessageMethodDataBlock {
                method: method.to_vec(),
                invoice: Uuid::nil(),
            },
            param_list: params
                .iter()
                .map(|parameter| GenericMessageParamListBlock {
                    parameter: parameter.to_vec(),
                })
                .collect(),
        }
    }

    /// `text` NUL-terminated.
    fn nul(text: &str) -> Vec<u8> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        bytes
    }

    #[test]
    fn each_generic_profile_request_decodes_when_terminated() {
        let target = Uuid::from_u128(0xA1);
        let pick = Uuid::from_u128(0xC1);
        let id = nul(&target.to_string());
        assert_eq!(
            generic_profile_event(&generic(&nul(AVATAR_PICKS_REQUEST), &[&id])),
            Some(ServerEvent::RequestAvatarPicks {
                target_id: AgentKey::from(target)
            })
        );
        assert_eq!(
            generic_profile_event(&generic(&nul(AVATAR_NOTES_REQUEST), &[&id])),
            Some(ServerEvent::RequestAvatarNotes {
                target_id: AgentKey::from(target)
            })
        );
        assert_eq!(
            generic_profile_event(&generic(&nul(AVATAR_CLASSIFIEDS_REQUEST), &[&id])),
            Some(ServerEvent::RequestAvatarClassifieds {
                target_id: AgentKey::from(target)
            })
        );
        assert_eq!(
            generic_profile_event(&generic(
                &nul(PICK_INFO_REQUEST),
                &[&id, &nul(&pick.to_string())]
            )),
            Some(ServerEvent::RequestPickInfo {
                creator_id: AgentKey::from(target),
                pick_id: PickKey::from(pick),
            })
        );
    }

    /// Neither grid answers a generic request whose method name has no
    /// terminator (`profiles`, 2026-10-15), so it is not decoded.
    #[test]
    fn an_unterminated_method_name_is_not_a_request() {
        let id = nul(&Uuid::from_u128(0xA1).to_string());
        assert_eq!(
            generic_profile_event(&generic(AVATAR_PICKS_REQUEST.as_bytes(), &[&id])),
            None
        );
    }

    #[test]
    fn a_parameter_that_is_no_id_is_not_a_request() {
        assert_eq!(
            generic_profile_event(&generic(&nul(AVATAR_NOTES_REQUEST), &[&nul("nobody")])),
            None
        );
        assert_eq!(
            generic_profile_event(&generic(&nul(AVATAR_NOTES_REQUEST), &[])),
            None
        );
        let id = nul(&Uuid::from_u128(0xA1).to_string());
        assert_eq!(
            generic_profile_event(&generic(&nul(PICK_INFO_REQUEST), &[&id])),
            None,
            "a pick request names the pick too"
        );
    }

    #[test]
    fn another_generic_method_is_left_alone() {
        assert_eq!(
            generic_profile_event(&generic(&nul("autopilot"), &[&nul("1")])),
            None
        );
    }
}
