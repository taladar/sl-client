//! The command registry: one build entry per [`Command`] variant.
//!
//! [`Registry::new`] builds the table; [`Registry::build`] looks an entry up by
//! name and runs its build function against the parsed [`Args`] and a
//! [`ReplContext`]. Each build function is a non-capturing closure, so the table
//! is a plain data structure with no per-command boilerplate types.
//!
//! Conventions for the grammar:
//!
//! - Scalars parse as you would write them (`42`, `1.5`, `true`); UUIDs are the
//!   usual hyphenated form; vectors/rotations use LSL `<x,y,z>` / `<x,y,z,s>`.
//! - Bytes are hex (`deadbeef`). Lists are comma-separated; records inside a
//!   list use `:` between fields (`role:member:add`).
//! - Enums accept their lowercase name (underscores optional) and/or their
//!   numeric wire code (e.g. `texture`, `lsl_text`, or `0` for an asset type).
//! - Optional struct fields are set by `key=value`; missing ones take a default.
//!
//! Every accessor takes one index used for **both** the `key=value` lookup and
//! the positional slot. A field with no positional spelling at all — the
//! sub-fields of a struct-shaped command, which have no meaningful argument
//! order — is given an index at or above the crate's `KEYWORD_ONLY` base
//! (`100`), which [`Args`] refuses to look up positionally. Where one command
//! builds several such structs, each numbers upward from its own multiple of
//! that base, so the index says which struct a field belongs to and nothing
//! else.
//!
//! Each [`CommandSpec::usage`] must name every field its build function reads,
//! since `help <command>` prints it and a name that appears nowhere in the
//! usage cannot be passed as a keyword; a test asserts it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use sl_proto::AgentKey;
use sl_proto::AnimationKey;
use sl_proto::AssetKey;
use sl_proto::AssetUpdateLocation;
use sl_proto::AvatarRenderReport;
use sl_proto::ChatChannel;
use sl_proto::ChatSessionKind;
use sl_proto::CircuitId;
use sl_proto::CircuitProbe;
use sl_proto::ClassifiedKey;
use sl_proto::Direction;
use sl_proto::DiscardLevel;
use sl_proto::Distance;
use sl_proto::EventId;
use sl_proto::ExperienceKey;
use sl_proto::FriendKey;
use sl_proto::GlobalCoordinates;
use sl_proto::GodKickAction;
use sl_proto::GodKickTarget;
use sl_proto::GroupKey;
use sl_proto::GroupRequestId;
use sl_proto::GroupRoleKey;
use sl_proto::ImSessionId;
use sl_proto::InterestListMode;
use sl_proto::InventoryFolderKey;
use sl_proto::InventoryItemOrFolderKey;
use sl_proto::InventoryKey;
use sl_proto::LureId;
use sl_proto::MeshKey;
use sl_proto::ObjectKey;
use sl_proto::OwnerKey;
use sl_proto::ParcelKey;
use sl_proto::QueryId;
use sl_proto::RegionCoordinates;
use sl_proto::TextureKey;
use sl_proto::TransactionId;
use sl_proto::{
    AbuseReport, AbuseReportType, AgentPreferences, AssetType, AssociateInventory, AttachmentMode,
    AttachmentPoint, Camera, ChatLogConfig, ChatType, ClassifiedCategory, ClassifiedQueryFlags,
    ClassifiedUpdate, ClockStyle, Command, ControlFlags, CreateGroupParams, CreateListing,
    DeRezDestination, DetachOrder, DirFindFlags, DirectoryVisibility, EjectAction,
    EstateAccessDelta, EstateAccessScope, EstateInfoUpdate, ExperiencePermission, ExperienceUpdate,
    ExtendedMesh, FaceMaterialPut, FlexibleData, FolderType, FreezeAction, FriendRights,
    GestureActivation, GodRegionUpdate, GroupNoticeAttachment, GroupNoticeKey, GroupRoleChange,
    GroupRoleEdit, GroupRoleMemberChange, InterestsUpdate, InventoryItem, InventoryOffer,
    InventoryType, LandBrushAction, LandBrushRadius, LandBrushSize, LandEdit, LandSearchType,
    LandStatReportType, LegacyMaterial, LightData, LightImage, LindenAmount, ListingId,
    LoggedChatType, LookAtType, MapItemType, MapRequestFlags, MarketplaceAssociateInventoryInfo,
    MarketplaceInventoryInfo, Material, MaterialOverrideUpdate, Maturity, MediaEntry, MoneyPayee,
    MoneyTransactionType, MovementMode, MuteFlags, MuteType, NewInventoryItem, NewInventoryLink,
    NotecardRez, ObjectBuyItem, ObjectExtraParams, ObjectFlagSettings, ObjectPermMasks,
    ObjectTransform, ParcelAccessEntry, ParcelAccessFlags, ParcelAccessScope, ParcelCategory,
    ParcelFlags, ParcelReturnType, ParcelUpdate, PermissionField, Permissions, Permissions5,
    PickKey, PickUpdate, PointAtType, Postcard, PrimShape, PrimShapeParams, ProfileImage,
    ProfileUpdate, ProposalVoteId, ReflectionProbe, ReflectionProbeFlags, RegionDebugUpdate,
    RegionFlags, RegionHandle, RegionInfoUpdate, RegionLocalObjectId, RegionLocalParcelId,
    RegionName, RegionSchedule, RegionTerrainUpdate, RenderMaterialRef, RestartDays, RestartWhen,
    RestoreItem, RezAttachment, RezObjectParams, RezScriptParams, Rotation, SaleType,
    ScopedObjectId, ScopedParcelId, ScriptLanguage, ScriptPermissions, ScriptTarget,
    ScriptUploadLocation, SculptData, SculptOrMeshKey, SimWideDeleteFlags, StartLocationSlot,
    TaskInventoryKey, TerraformArea, TextureEntry, TextureFace, Throttle, ThumbnailTarget,
    TimestampFormat, UpdatableAssetType, UpdateGroupInfoParams, UpdateListing, Uuid, Vector,
    ViewerEffect, ViewerEffectData, ViewerEffectType, VoiceProvisionRequest, Wearable,
    WearableType,
};

use crate::args::{self, Args};
use crate::context::ReplContext;
use crate::error::ReplError;

/// The current root circuit, for scoping a freshly typed region-local id into
/// the [`ScopedObjectId`] / [`ScopedParcelId`] the object/parcel commands now
/// take. Errors with [`ReplError::Unresolved`] when no circuit is established
/// yet (so a command issued before login is rejected clearly).
fn current_circuit(ctx: &dyn ReplContext) -> Result<CircuitId, ReplError> {
    ctx.current_circuit_id()
        .ok_or_else(|| ReplError::Unresolved("circuitid".to_owned()))
}

/// Scopes a raw region-local object id to the current circuit.
pub(crate) fn scoped_object(ctx: &dyn ReplContext, id: u32) -> Result<ScopedObjectId, ReplError> {
    Ok(ScopedObjectId::new(
        current_circuit(ctx)?,
        RegionLocalObjectId(id),
    ))
}

/// Scopes a raw region-local parcel id to the current circuit.
fn scoped_parcel(ctx: &dyn ReplContext, id: i32) -> Result<ScopedParcelId, ReplError> {
    Ok(ScopedParcelId::new(
        current_circuit(ctx)?,
        RegionLocalParcelId(id),
    ))
}

/// Scopes a batch of raw region-local object ids to the current circuit.
fn scoped_objects(ctx: &dyn ReplContext, ids: Vec<u32>) -> Result<Vec<ScopedObjectId>, ReplError> {
    let circuit = current_circuit(ctx)?;
    Ok(ids
        .into_iter()
        .map(|id| ScopedObjectId::new(circuit, RegionLocalObjectId(id)))
        .collect())
}
use crate::parse::PendingCommand;

/// The signature of a registry build function: parsed arguments plus a
/// resolution context in, a [`Command`] (or an error) out.
pub type BuildFn = fn(&Args, &dyn ReplContext) -> Result<Command, ReplError>;

/// One registry entry: a command name, a one-line usage hint, and the build
/// function that constructs the [`Command`].
#[derive(Clone, Copy)]
pub struct CommandSpec {
    /// The command name used on a REPL line.
    pub name: &'static str,
    /// A short usage hint (argument names, in order).
    pub usage: &'static str,
    /// The build function turning [`Args`] into a [`Command`].
    pub build: BuildFn,
}

impl std::fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandSpec")
            .field("name", &self.name)
            .field("usage", &self.usage)
            .finish_non_exhaustive()
    }
}

/// The command registry: a name-indexed table of [`CommandSpec`]s.
#[derive(Debug, Clone)]
pub struct Registry {
    /// The specs, in registration order.
    specs: Vec<CommandSpec>,
    /// A name → index lookup into `specs`.
    by_name: BTreeMap<&'static str, usize>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

/// The shared default [`Registry`], built once on first use.
static DEFAULT_REGISTRY: LazyLock<Registry> = LazyLock::new(Registry::new);

/// The help lines for `name` (or every command) from the
/// [shared](Registry::shared) registry and the `script` verbs
/// ([`SCRIPT_USAGE`](crate::script_verbs::SCRIPT_USAGE)) — what a binary prints
/// for a [`MetaCommand::Help`](crate::meta::MetaCommand::Help) line.
///
/// # Errors
///
/// Returns [`ReplError::UnknownCommand`] when `name` names no command.
pub fn help_lines(name: Option<&str>) -> Result<Vec<String>, ReplError> {
    let script = crate::script_verbs::SCRIPT_USAGE
        .iter()
        .map(|line| (*line).to_owned());
    match name {
        Some("script") => Ok(script.collect()),
        Some(_) => Registry::shared().help(name),
        None => Ok(Registry::shared()
            .help(None)?
            .into_iter()
            .chain(script)
            .collect()),
    }
}

impl Registry {
    /// The process-wide default registry, built once.
    ///
    /// [`PendingCommand::resolve`] and [`help_lines`] both dispatch through it
    /// so a binary need not thread a registry of its own to every call site.
    #[must_use]
    pub fn shared() -> &'static Self {
        &DEFAULT_REGISTRY
    }

    /// Build the registry with every command entry.
    #[must_use]
    pub fn new() -> Self {
        let specs = all_specs();
        let mut by_name = BTreeMap::new();
        for (index, spec) in specs.iter().enumerate() {
            let _: Option<usize> = by_name.insert(spec.name, index);
        }
        Self { specs, by_name }
    }

    /// All registered specs, in registration order.
    #[must_use]
    pub fn specs(&self) -> &[CommandSpec] {
        &self.specs
    }

    /// Look a spec up by command name.
    #[must_use]
    pub fn spec(&self, name: &str) -> Option<&CommandSpec> {
        self.by_name
            .get(name)
            .and_then(|index| self.specs.get(*index))
    }

    /// The help lines a [`MetaCommand::Help`](crate::meta::MetaCommand::Help)
    /// asks for: one `name — usage` line per command when `name` is `None`
    /// (in registration order), or the single matching line.
    ///
    /// This is what reads [`CommandSpec::usage`]. A usage hint that no one can
    /// ask for is a comment that drifts silently, which is exactly what these
    /// had done.
    ///
    /// # Errors
    ///
    /// Returns [`ReplError::UnknownCommand`] when `name` is given but not
    /// registered.
    pub fn help(&self, name: Option<&str>) -> Result<Vec<String>, ReplError> {
        /// Render one spec as its help line, omitting the dash for a command
        /// that takes no arguments.
        fn line(spec: &CommandSpec) -> String {
            if spec.usage.is_empty() {
                spec.name.to_owned()
            } else {
                format!("{} — {}", spec.name, spec.usage)
            }
        }
        match name {
            Some(name) => {
                let spec = self
                    .spec(name)
                    .ok_or_else(|| ReplError::UnknownCommand(name.to_owned()))?;
                Ok(vec![line(spec)])
            }
            None => Ok(self.specs.iter().map(line).collect()),
        }
    }

    /// Build the [`Command`] named by a [`PendingCommand`], resolving its
    /// arguments against `ctx`.
    ///
    /// # Errors
    ///
    /// Returns [`ReplError::UnknownCommand`] if the name is not registered,
    /// whatever the command's build function returns when an argument is
    /// missing, malformed, or an unresolvable placeholder, and
    /// [`ReplError::UnreadArgs`] when the line gave an argument the build
    /// function never read — a misspelled key or a surplus positional, which
    /// would otherwise be silently ignored.
    pub fn build(
        &self,
        pending: &PendingCommand,
        ctx: &dyn ReplContext,
    ) -> Result<Command, ReplError> {
        let spec = self
            .spec(&pending.name)
            .ok_or_else(|| ReplError::UnknownCommand(pending.name.clone()))?;
        let args = pending.args.clone().with_command(spec.name);
        let command = (spec.build)(&args, ctx)?;
        let unread = args.unread();
        if !unread.is_empty() {
            return Err(ReplError::UnreadArgs {
                command: spec.name.to_owned(),
                unread,
            });
        }
        Ok(command)
    }
}

/// Build a [`ReplError::InvalidArg`].
fn invalid(field: &str, value: &str, expected: &str) -> ReplError {
    ReplError::InvalidArg {
        field: field.to_owned(),
        value: value.to_owned(),
        expected: expected.to_owned(),
    }
}

/// Normalise an enum name for matching: lowercase, with `_` removed.
fn norm(value: &str) -> String {
    value.to_ascii_lowercase().replace('_', "")
}

/// Resolve a required argument and parse it with `f`.
fn enum_arg<T>(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
    f: fn(&str, &str) -> Result<T, ReplError>,
) -> Result<T, ReplError> {
    let value = args.req_str(ctx, field, pos)?;
    f(field, &value)
}

/// Parse an enum argument like [`enum_arg`], falling back to `default` when the
/// argument is absent (an optional positional or keyword field).
fn enum_arg_or<T>(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
    f: fn(&str, &str) -> Result<T, ReplError>,
    default: T,
) -> Result<T, ReplError> {
    match args.opt_str(ctx, field, pos)? {
        Some(value) => f(field, &value),
        None => Ok(default),
    }
}

/// The `idx`-th colon-field of a list record, or an error.
fn record_field<'a>(field: &str, record: &'a [String], idx: usize) -> Result<&'a str, ReplError> {
    record
        .get(idx)
        .map(String::as_str)
        .ok_or_else(|| invalid(field, &record.join(":"), "more colon-separated fields"))
}

/// Parse a `<x,y,z>` triple of `f64`s (a global position).
fn parse_global(field: &str, value: &str) -> Result<(f64, f64, f64), ReplError> {
    let [x, y, z] = args::parse_components::<f64, 3>(field, value, "global <x,y,z>")?;
    Ok((x, y, z))
}

/// An optional global-position triple from `field`, defaulting to the origin.
fn global_or_zero(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
) -> Result<GlobalCoordinates, ReplError> {
    match args.opt_str(ctx, field, pos)? {
        Some(value) => {
            let (x, y, z) = parse_global(field, &value)?;
            Ok(GlobalCoordinates::new(x, y, z))
        }
        None => Ok(GlobalCoordinates::new(0.0, 0.0, 0.0)),
    }
}

// ---- enum parsers -------------------------------------------------------

/// Parse a [`ChatType`] from its name or wire byte.
fn parse_chat_type(field: &str, value: &str) -> Result<ChatType, ReplError> {
    Ok(match norm(value).as_str() {
        "whisper" => ChatType::Whisper,
        "normal" | "say" => ChatType::Normal,
        "shout" => ChatType::Shout,
        "starttyping" => ChatType::StartTyping,
        "stoptyping" => ChatType::StopTyping,
        "debug" | "debugchannel" => ChatType::DebugChannel,
        "region" => ChatType::Region,
        "owner" => ChatType::Owner,
        "direct" => ChatType::Direct,
        _ => ChatType::from_u8(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "chat type"))?,
        ),
    })
}

/// Parse a [`MoneyTransactionType`] from its name or wire code.
fn parse_money_tx_type(field: &str, value: &str) -> Result<MoneyTransactionType, ReplError> {
    Ok(match norm(value).as_str() {
        "gift" => MoneyTransactionType::Gift,
        "payobject" | "pay" => MoneyTransactionType::PayObject,
        "objectsale" | "sale" => MoneyTransactionType::ObjectSale,
        _ => MoneyTransactionType::from_i32(
            value
                .parse::<i32>()
                .ok()
                .ok_or_else(|| invalid(field, value, "transaction type"))?,
        ),
    })
}

/// Parse a [`MoneyPayee`] from its name.
fn parse_money_payee(field: &str, value: &str) -> Result<MoneyPayee, ReplError> {
    Ok(match norm(value).as_str() {
        "agent" | "resident" | "avatar" => MoneyPayee::Agent,
        "group" => MoneyPayee::Group,
        "object" | "prim" => MoneyPayee::Object,
        _ => return Err(invalid(field, value, "payee (agent, group or object)")),
    })
}

/// Parse a [`MapItemType`] from its name or wire code.
fn parse_map_item_type(field: &str, value: &str) -> Result<MapItemType, ReplError> {
    Ok(match norm(value).as_str() {
        "telehub" => MapItemType::Telehub,
        "pgevent" => MapItemType::PgEvent,
        "matureevent" => MapItemType::MatureEvent,
        "agentlocations" | "agents" => MapItemType::AgentLocations,
        "landforsale" => MapItemType::LandForSale,
        "classified" => MapItemType::Classified,
        "adultevent" => MapItemType::AdultEvent,
        "adultlandforsale" => MapItemType::AdultLandForSale,
        _ => MapItemType::from_u32(
            value
                .parse::<u32>()
                .ok()
                .ok_or_else(|| invalid(field, value, "map item type"))?,
        ),
    })
}

/// Parses an [`AbuseReportType`] from `bug`/`complaint` (or a raw byte).
fn parse_abuse_report_type(field: &str, value: &str) -> Result<AbuseReportType, ReplError> {
    Ok(match norm(value).as_str() {
        "bug" => AbuseReportType::Bug,
        "complaint" | "abuse" => AbuseReportType::Complaint,
        _ => AbuseReportType::from_u8(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "abuse report type"))?,
        ),
    })
}

/// Builds an [`AbuseReport`] from the shared `send_abuse_report` /
/// `send_abuse_report_caps` argument list, so both the UDP and capability
/// commands parse identically.
///
/// The seven fields a report is normally written with are positional; the five
/// the reference viewer fills in for you — the free-text body, the viewer
/// version string, an already-uploaded snapshot's asset id, the abuse region's
/// id and the "checkbox" flags — are keyword-only (`args::KEYWORD_ONLY`), since
/// they have no natural argument order and are rarely set by hand.
fn abuse_report_from_args(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<Box<AbuseReport>, ReplError> {
    Ok(Box::new(AbuseReport {
        report_type: enum_arg_or(
            args,
            ctx,
            "report_type",
            4,
            parse_abuse_report_type,
            AbuseReportType::Complaint,
        )?,
        category: args.parse_or(ctx, "category", 3, "u8", 0)?,
        position: args.opt_vector(ctx, "position", 6)?.unwrap_or(Vector {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }),
        check_flags: args.parse_or(ctx, "check_flags", args::KEYWORD_ONLY + 4, "u8", 0)?,
        screenshot_id: args.uuid_or_nil(ctx, "screenshot_id", args::KEYWORD_ONLY + 2)?,
        object_id: args.object_or_nil(ctx, "object_id", 5)?,
        abuser_id: args.uuid_or_nil(ctx, "abuser_id", 1)?,
        abuse_region_name: {
            let raw = args.opt_str(ctx, "region_name", 2)?.unwrap_or_default();
            sl_proto::region_name_from_wire("region_name", &raw).map_err(|err| {
                ReplError::InvalidArg {
                    field: "region_name".to_owned(),
                    value: err.to_string(),
                    expected: "a valid region name (2-35 chars)".to_owned(),
                }
            })?
        },
        abuse_region_id: args.uuid_or_nil(ctx, "abuse_region_id", args::KEYWORD_ONLY + 3)?,
        summary: args.req_str(ctx, "summary", 0)?,
        details: args
            .opt_str(ctx, "details", args::KEYWORD_ONLY)?
            .unwrap_or_default(),
        version_string: args
            .opt_str(ctx, "version_string", args::KEYWORD_ONLY + 1)?
            .unwrap_or_default(),
    }))
}

/// Parse a [`ParcelAccessScope`] from `access`/`ban`.
fn parse_parcel_access_scope(field: &str, value: &str) -> Result<ParcelAccessScope, ReplError> {
    match norm(value).as_str() {
        "access" | "allow" | "1" => Ok(ParcelAccessScope::Access),
        "ban" | "banned" | "2" => Ok(ParcelAccessScope::Ban),
        _ => Err(invalid(field, value, "access scope")),
    }
}

/// Parse an [`EstateAccessDelta`] from its name.
fn parse_estate_access_delta(field: &str, value: &str) -> Result<EstateAccessDelta, ReplError> {
    Ok(match norm(value).as_str() {
        "allowedagentadd" => EstateAccessDelta::AllowedAgentAdd,
        "allowedagentremove" => EstateAccessDelta::AllowedAgentRemove,
        "allowedgroupadd" => EstateAccessDelta::AllowedGroupAdd,
        "allowedgroupremove" => EstateAccessDelta::AllowedGroupRemove,
        "bannedagentadd" => EstateAccessDelta::BannedAgentAdd,
        "bannedagentremove" => EstateAccessDelta::BannedAgentRemove,
        "manageradd" => EstateAccessDelta::ManagerAdd,
        "managerremove" => EstateAccessDelta::ManagerRemove,
        _ => return Err(invalid(field, value, "estate access delta")),
    })
}

/// Parse an [`EstateAccessScope`] from its name.
fn parse_estate_access_scope(field: &str, value: &str) -> Result<EstateAccessScope, ReplError> {
    Ok(match norm(value).as_str() {
        "this" | "thisestate" => EstateAccessScope::ThisEstate,
        "all" | "allestates" => EstateAccessScope::AllEstates,
        "managed" | "managedestates" => EstateAccessScope::ManagedEstates,
        _ => return Err(invalid(field, value, "estate access scope")),
    })
}

/// Parse a [`MuteType`] from its name or wire code.
fn parse_mute_type(field: &str, value: &str) -> Result<MuteType, ReplError> {
    Ok(match norm(value).as_str() {
        "byname" => MuteType::ByName,
        "agent" => MuteType::Agent,
        "object" => MuteType::Object,
        "group" => MuteType::Group,
        "external" => MuteType::External,
        _ => MuteType::from_i32(
            value
                .parse::<i32>()
                .ok()
                .ok_or_else(|| invalid(field, value, "mute type"))?,
        ),
    })
}

/// Parse a [`DeRezDestination`] from its name and the destination id `id` (a
/// folder, item, or task id, depending on the destination; ignored by the
/// destinations that take no id).
fn parse_derez_destination(
    field: &str,
    value: &str,
    id: Uuid,
) -> Result<DeRezDestination, ReplError> {
    Ok(match norm(value).as_str() {
        "saveintoagentinventory" => {
            DeRezDestination::SaveIntoAgentInventory(InventoryKey::from(id))
        }
        "acquiretoagentinventory" => {
            DeRezDestination::AcquireToAgentInventory(InventoryFolderKey::from(id))
        }
        "saveintotaskinventory" => DeRezDestination::SaveIntoTaskInventory(ObjectKey::from(id)),
        "attachment" => DeRezDestination::Attachment,
        "takeintoagentinventory" | "take" => {
            DeRezDestination::TakeIntoAgentInventory(InventoryFolderKey::from(id))
        }
        "forcetogodinventory" => {
            DeRezDestination::ForceToGodInventory(InventoryFolderKey::from(id))
        }
        "trash" => DeRezDestination::Trash(InventoryFolderKey::from(id)),
        "attachmenttoinventory" => DeRezDestination::AttachmentToInventory,
        "attachmentexists" => DeRezDestination::AttachmentExists,
        "returntoowner" | "return" => DeRezDestination::ReturnToOwner,
        "returntolastowner" => DeRezDestination::ReturnToLastOwner,
        _ => return Err(invalid(field, value, "derez destination")),
    })
}

/// Parse a [`PermissionField`] from its name.
fn parse_permission_field(field: &str, value: &str) -> Result<PermissionField, ReplError> {
    Ok(match norm(value).as_str() {
        "base" => PermissionField::Base,
        "owner" => PermissionField::Owner,
        "group" => PermissionField::Group,
        "everyone" => PermissionField::Everyone,
        "nextowner" => PermissionField::NextOwner,
        _ => return Err(invalid(field, value, "permission field")),
    })
}

/// Parse a [`Material`] from its name or wire code.
fn parse_material(field: &str, value: &str) -> Result<Material, ReplError> {
    Ok(match norm(value).as_str() {
        "stone" => Material::Stone,
        "metal" => Material::Metal,
        "glass" => Material::Glass,
        "wood" => Material::Wood,
        "flesh" => Material::Flesh,
        "plastic" => Material::Plastic,
        "rubber" => Material::Rubber,
        "light" => Material::Light,
        _ => Material::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "material"))?,
        ),
    })
}

/// Parse a [`SaleType`] from its name or wire code.
fn parse_sale_type(field: &str, value: &str) -> Result<SaleType, ReplError> {
    Ok(match norm(value).as_str() {
        "notforsale" | "none" => SaleType::NotForSale,
        "original" => SaleType::Original,
        "copy" => SaleType::Copy,
        "contents" => SaleType::Contents,
        _ => SaleType::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "sale type"))?,
        ),
    })
}

/// Parse a [`TaskInventoryKey`] from its name or wire code (`0` = item key,
/// `1` = asset key).
fn parse_task_inventory_key(field: &str, value: &str) -> Result<TaskInventoryKey, ReplError> {
    Ok(match norm(value).as_str() {
        "item" | "0" => TaskInventoryKey::Item,
        "asset" | "1" => TaskInventoryKey::Asset,
        _ => TaskInventoryKey::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "task inventory key"))?,
        ),
    })
}

/// Parse a [`LandBrushAction`] from its name or wire code (`0` = level …
/// `5` = revert).
fn parse_land_brush_action(field: &str, value: &str) -> Result<LandBrushAction, ReplError> {
    Ok(match norm(value).as_str() {
        "level" | "0" => LandBrushAction::Level,
        "raise" | "1" => LandBrushAction::Raise,
        "lower" | "2" => LandBrushAction::Lower,
        "smooth" | "3" => LandBrushAction::Smooth,
        "noise" | "4" => LandBrushAction::Noise,
        "revert" | "5" => LandBrushAction::Revert,
        _ => return Err(invalid(field, value, "land brush action")),
    })
}

/// Parse a [`LandBrushRadius`] from one of the three LSL constant names
/// (`small` = 1 m, `medium` = 2 m, `large` = 4 m) or a radius **in metres**,
/// which is what the wire carries and what the reference's continuous bulldozer
/// slider sends.
///
/// A number outside the slider's 1 m…11 m travel is **rejected**, where
/// [`LandBrushRadius::new`] would clamp it: this parses what a person typed, and
/// silently brushing at a radius nobody asked for is the kind of quiet
/// correction that makes a probe's result a lie. The type still clamps for
/// callers that compute a radius rather than read one.
fn parse_land_brush_radius(field: &str, value: &str) -> Result<LandBrushRadius, ReplError> {
    let normalised = norm(value);
    Ok(match normalised.as_str() {
        "small" => LandBrushSize::Small.into(),
        "medium" => LandBrushSize::Medium.into(),
        "large" => LandBrushSize::Large.into(),
        metres => {
            let parsed: f32 = metres
                .parse()
                .map_err(|_error| invalid(field, value, "land brush radius"))?;
            if !(LandBrushRadius::MIN_METRES..=LandBrushRadius::MAX_METRES).contains(&parsed) {
                return Err(invalid(
                    field,
                    value,
                    "land brush radius in metres (1..=11), or small / medium / large",
                ));
            }
            LandBrushRadius::new(parsed)
        }
    })
}

/// Parse a [`DirectoryVisibility`] from its wire token (`default` / `hidden`).
fn parse_directory_visibility(field: &str, value: &str) -> Result<DirectoryVisibility, ReplError> {
    Ok(match norm(value).as_str() {
        "default" => DirectoryVisibility::Default,
        "hidden" => DirectoryVisibility::Hidden,
        _ => return Err(invalid(field, value, "directory visibility")),
    })
}

/// Parse a [`StartLocationSlot`] from its name or wire code (`0` = last …
/// `5` = url).
fn parse_start_location_slot(field: &str, value: &str) -> Result<StartLocationSlot, ReplError> {
    Ok(match norm(value).as_str() {
        "last" | "0" => StartLocationSlot::Last,
        "home" | "1" => StartLocationSlot::Home,
        "direct" | "2" => StartLocationSlot::Direct,
        "parcel" | "3" => StartLocationSlot::Parcel,
        "telehub" | "4" => StartLocationSlot::Telehub,
        "url" | "5" => StartLocationSlot::Url,
        _ => return Err(invalid(field, value, "start location slot")),
    })
}

/// Parse a [`LandStatReportType`] from its name or wire code (`0` = scripts,
/// `1` = colliders).
fn parse_land_stat_report_type(field: &str, value: &str) -> Result<LandStatReportType, ReplError> {
    Ok(match norm(value).as_str() {
        "scripts" | "topscripts" | "0" => LandStatReportType::TopScripts,
        "colliders" | "topcolliders" | "1" => LandStatReportType::TopColliders,
        _ => LandStatReportType::from_u32(
            value
                .parse::<u32>()
                .ok()
                .ok_or_else(|| invalid(field, value, "land stat report type"))?,
        ),
    })
}

/// Parse an [`AssetType`] from its name or wire code.
fn parse_asset_type(field: &str, value: &str) -> Result<AssetType, ReplError> {
    Ok(match norm(value).as_str() {
        "texture" => AssetType::Texture,
        "sound" => AssetType::Sound,
        "callingcard" => AssetType::CallingCard,
        "landmark" => AssetType::Landmark,
        "clothing" => AssetType::Clothing,
        "object" => AssetType::Object,
        "notecard" => AssetType::Notecard,
        "lsltext" | "lsl" | "script" => AssetType::ScriptText,
        "lslbytecode" | "bytecode" => AssetType::ScriptBytecode,
        "texturetga" => AssetType::TextureTga,
        "bodypart" => AssetType::Bodypart,
        "soundwav" => AssetType::SoundWav,
        "imagetga" => AssetType::ImageTga,
        "imagejpeg" => AssetType::ImageJpeg,
        "animation" => AssetType::Animation,
        "gesture" => AssetType::Gesture,
        "mesh" => AssetType::Mesh,
        "settings" => AssetType::Settings,
        "material" => AssetType::Material,
        "gltf" => AssetType::Gltf,
        "gltfbin" => AssetType::GltfBin,
        "folder" | "category" => AssetType::Folder,
        _ => AssetType::from_code(
            value
                .parse::<i32>()
                .ok()
                .ok_or_else(|| invalid(field, value, "asset type"))?,
        ),
    })
}

/// Parse an [`UpdatableAssetType`] (the script-excluding narrowing used by
/// `update_inventory_asset`) from an [`AssetType`] name/code. A script class is
/// rejected — scripts are uploaded with `upload_script` so compile results are
/// surfaced.
fn parse_updatable_asset_type(field: &str, value: &str) -> Result<UpdatableAssetType, ReplError> {
    UpdatableAssetType::try_from(parse_asset_type(field, value)?).map_err(|_error| {
        invalid(
            field,
            value,
            "updatable asset type (gesture/notecard/settings/material; scripts use upload_script)",
        )
    })
}

/// Parse a [`ScriptTarget`] (script compile backend) from its wire token.
pub(crate) fn parse_script_target(field: &str, value: &str) -> Result<ScriptTarget, ReplError> {
    ScriptTarget::from_wire(&norm(value))
        .ok_or_else(|| invalid(field, value, "script target (mono/lsl2/luau)"))
}

/// Parse a [`ScriptLanguage`] from its name.
fn parse_script_language(field: &str, value: &str) -> Result<ScriptLanguage, ReplError> {
    match norm(value).as_str() {
        "lsl" => Ok(ScriptLanguage::Lsl),
        "luau" | "lua" | "slua" => Ok(ScriptLanguage::Luau),
        _ => Err(invalid(field, value, "script language (lsl/luau)")),
    }
}

/// Parse an [`InventoryType`] from its name or wire code.
fn parse_inventory_type(field: &str, value: &str) -> Result<InventoryType, ReplError> {
    Ok(match norm(value).as_str() {
        "texture" => InventoryType::Texture,
        "sound" => InventoryType::Sound,
        "callingcard" => InventoryType::CallingCard,
        "landmark" => InventoryType::Landmark,
        "object" => InventoryType::Object,
        "notecard" => InventoryType::Notecard,
        "category" | "folder" => InventoryType::Category,
        "script" | "lsl" | "lsltext" => InventoryType::Script,
        "snapshot" => InventoryType::Snapshot,
        "attachment" => InventoryType::Attachment,
        "wearable" => InventoryType::Wearable,
        "animation" => InventoryType::Animation,
        "gesture" => InventoryType::Gesture,
        "mesh" => InventoryType::Mesh,
        "settings" => InventoryType::Settings,
        "material" => InventoryType::Material,
        _ => InventoryType::from_code(
            value
                .parse::<i32>()
                .ok()
                .ok_or_else(|| invalid(field, value, "inventory type"))?,
        ),
    })
}

/// Parse a [`FolderType`] from its name or wire code (`-1` / `none` ⇒
/// [`FolderType::None`]).
fn parse_folder_type(field: &str, value: &str) -> Result<FolderType, ReplError> {
    Ok(match norm(value).as_str() {
        "none" => FolderType::None,
        "texture" => FolderType::Texture,
        "sound" => FolderType::Sound,
        "callingcard" => FolderType::CallingCard,
        "landmark" => FolderType::Landmark,
        "clothing" => FolderType::Clothing,
        "object" => FolderType::Object,
        "notecard" => FolderType::Notecard,
        "rootinventory" | "root" => FolderType::RootInventory,
        "lsltext" | "script" => FolderType::ScriptText,
        "bodypart" => FolderType::Bodypart,
        "trash" => FolderType::Trash,
        "snapshot" => FolderType::SnapshotCategory,
        "lostandfound" => FolderType::LostAndFound,
        "animation" => FolderType::Animation,
        "gesture" => FolderType::Gesture,
        "favorite" => FolderType::Favorite,
        "currentoutfit" => FolderType::CurrentOutfit,
        "outfit" => FolderType::Outfit,
        "myoutfits" => FolderType::MyOutfits,
        "mesh" => FolderType::Mesh,
        "inbox" => FolderType::Inbox,
        "outbox" => FolderType::Outbox,
        "basicroot" => FolderType::BasicRoot,
        "marketplacelistings" => FolderType::MarketplaceListings,
        "marketplacestock" => FolderType::MarketplaceStock,
        "marketplaceversion" => FolderType::MarketplaceVersion,
        "settings" => FolderType::Settings,
        "material" => FolderType::Material,
        _ => FolderType::from_code(
            value
                .parse::<i8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "folder type"))?,
        ),
    })
}

/// Parse a [`WearableType`] from its name or wire code.
fn parse_wearable_type(field: &str, value: &str) -> Result<WearableType, ReplError> {
    Ok(match norm(value).as_str() {
        "shape" => WearableType::Shape,
        "skin" => WearableType::Skin,
        "hair" => WearableType::Hair,
        "eyes" => WearableType::Eyes,
        "shirt" => WearableType::Shirt,
        "pants" => WearableType::Pants,
        "shoes" => WearableType::Shoes,
        "socks" => WearableType::Socks,
        "jacket" => WearableType::Jacket,
        "gloves" => WearableType::Gloves,
        "undershirt" => WearableType::Undershirt,
        "underpants" => WearableType::Underpants,
        "skirt" => WearableType::Skirt,
        "alpha" => WearableType::Alpha,
        "tattoo" => WearableType::Tattoo,
        "physics" => WearableType::Physics,
        "universal" => WearableType::Universal,
        _ => WearableType::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "wearable type"))?,
        ),
    })
}

/// Parse an [`AttachmentPoint`] from its name (e.g. `chest`, `lefthand`,
/// `hudtopright`, `default`) or its wire code.
fn parse_attachment_point(field: &str, value: &str) -> Result<AttachmentPoint, ReplError> {
    Ok(match norm(value).as_str() {
        "default" => AttachmentPoint::Default,
        "chest" => AttachmentPoint::Chest,
        "skull" | "head" => AttachmentPoint::Skull,
        "leftshoulder" => AttachmentPoint::LeftShoulder,
        "rightshoulder" => AttachmentPoint::RightShoulder,
        "lefthand" => AttachmentPoint::LeftHand,
        "righthand" => AttachmentPoint::RightHand,
        "leftfoot" => AttachmentPoint::LeftFoot,
        "rightfoot" => AttachmentPoint::RightFoot,
        "spine" | "back" => AttachmentPoint::Spine,
        "pelvis" => AttachmentPoint::Pelvis,
        "mouth" => AttachmentPoint::Mouth,
        "chin" => AttachmentPoint::Chin,
        "leftear" => AttachmentPoint::LeftEar,
        "rightear" => AttachmentPoint::RightEar,
        "lefteyeball" => AttachmentPoint::LeftEyeball,
        "righteyeball" => AttachmentPoint::RightEyeball,
        "nose" => AttachmentPoint::Nose,
        "rupperarm" => AttachmentPoint::RUpperArm,
        "rforearm" => AttachmentPoint::RForearm,
        "lupperarm" => AttachmentPoint::LUpperArm,
        "lforearm" => AttachmentPoint::LForearm,
        "righthip" => AttachmentPoint::RightHip,
        "rupperleg" => AttachmentPoint::RUpperLeg,
        "rlowerleg" => AttachmentPoint::RLowerLeg,
        "lefthip" => AttachmentPoint::LeftHip,
        "lupperleg" => AttachmentPoint::LUpperLeg,
        "llowerleg" => AttachmentPoint::LLowerLeg,
        "stomach" | "belly" => AttachmentPoint::Stomach,
        "leftpec" => AttachmentPoint::LeftPec,
        "rightpec" => AttachmentPoint::RightPec,
        "hudcenter2" => AttachmentPoint::HudCenter2,
        "hudtopright" => AttachmentPoint::HudTopRight,
        "hudtop" => AttachmentPoint::HudTop,
        "hudtopleft" => AttachmentPoint::HudTopLeft,
        "hudcenter" => AttachmentPoint::HudCenter,
        "hudbottomleft" => AttachmentPoint::HudBottomLeft,
        "hudbottom" => AttachmentPoint::HudBottom,
        "hudbottomright" => AttachmentPoint::HudBottomRight,
        "neck" => AttachmentPoint::Neck,
        "avatarcenter" | "root" => AttachmentPoint::AvatarCenter,
        "leftringfinger" => AttachmentPoint::LeftRingFinger,
        "rightringfinger" => AttachmentPoint::RightRingFinger,
        "tailbase" => AttachmentPoint::TailBase,
        "tailtip" => AttachmentPoint::TailTip,
        "leftwing" => AttachmentPoint::LeftWing,
        "rightwing" => AttachmentPoint::RightWing,
        "jaw" => AttachmentPoint::Jaw,
        "altleftear" => AttachmentPoint::AltLeftEar,
        "altrightear" => AttachmentPoint::AltRightEar,
        "altlefteye" => AttachmentPoint::AltLeftEye,
        "altrighteye" => AttachmentPoint::AltRightEye,
        "tongue" => AttachmentPoint::Tongue,
        "groin" => AttachmentPoint::Groin,
        "lefthindfoot" => AttachmentPoint::LeftHindFoot,
        "righthindfoot" => AttachmentPoint::RightHindFoot,
        _ => AttachmentPoint::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "attachment point"))?,
        ),
    })
}

/// Parse a two-valued enum spelled by name, falling back to the shared boolean
/// grammar.
///
/// Several commands carry an enum that reads as a labelled boolean and still
/// accepts the boolean spelling it replaced. Rather than each parser re-listing
/// `true`/`yes`/`1` — and each forgetting a different spelling, as all three
/// forgot `on`/`off` — the domain names are matched first and anything else
/// goes to [`args::parse_bool`], so every boolean spelling the rest of the REPL
/// accepts works here too. `on_names` and `off_names` are matched against the
/// [normalised](norm) value, and `expected` names the pair in the error.
fn parse_named_bool<T>(
    field: &str,
    value: &str,
    on_names: &[&str],
    on: T,
    off_names: &[&str],
    off: T,
    expected: &str,
) -> Result<T, ReplError> {
    let normalised = norm(value);
    if on_names.contains(&normalised.as_str()) {
        return Ok(on);
    }
    if off_names.contains(&normalised.as_str()) {
        return Ok(off);
    }
    match args::parse_bool(field, value) {
        Ok(true) => Ok(on),
        Ok(false) => Ok(off),
        Err(_not_a_boolean) => Err(invalid(field, value, expected)),
    }
}

/// Parse an [`AttachmentMode`] from `add`/`replace` (or the boolean spelling:
/// true = [`AttachmentMode::Add`], false = [`AttachmentMode::Replace`]).
fn parse_attachment_mode(field: &str, value: &str) -> Result<AttachmentMode, ReplError> {
    parse_named_bool(
        field,
        value,
        &["add"],
        AttachmentMode::Add,
        &["replace"],
        AttachmentMode::Replace,
        "add|replace",
    )
}

/// Parse a [`MovementMode`] from `run`/`walk` (or the boolean spelling:
/// true = [`MovementMode::AlwaysRun`], false = [`MovementMode::Walk`]).
fn parse_movement_mode(field: &str, value: &str) -> Result<MovementMode, ReplError> {
    parse_named_bool(
        field,
        value,
        &["run", "alwaysrun"],
        MovementMode::AlwaysRun,
        &["walk"],
        MovementMode::Walk,
        "run|walk",
    )
}

/// Parse a [`DetachOrder`] from `detach`/`keep` (or the boolean spelling:
/// true = [`DetachOrder::DetachAllFirst`], false = [`DetachOrder::Keep`]).
fn parse_detach_order(field: &str, value: &str) -> Result<DetachOrder, ReplError> {
    parse_named_bool(
        field,
        value,
        &["detach", "detachall"],
        DetachOrder::DetachAllFirst,
        &["keep"],
        DetachOrder::Keep,
        "detach|keep",
    )
}

/// Parse a [`ViewerEffectType`] from its name or wire byte.
fn parse_viewer_effect_type(field: &str, value: &str) -> Result<ViewerEffectType, ReplError> {
    Ok(match norm(value).as_str() {
        "text" => ViewerEffectType::Text,
        "icon" => ViewerEffectType::Icon,
        "connector" => ViewerEffectType::Connector,
        "flexibleobject" => ViewerEffectType::FlexibleObject,
        "animalcontrols" => ViewerEffectType::AnimalControls,
        "localanimationobject" => ViewerEffectType::LocalAnimationObject,
        "cloth" => ViewerEffectType::Cloth,
        "beam" => ViewerEffectType::Beam,
        "glow" => ViewerEffectType::Glow,
        "point" => ViewerEffectType::Point,
        "trail" => ViewerEffectType::Trail,
        "sphere" => ViewerEffectType::Sphere,
        "spiral" => ViewerEffectType::Spiral,
        "edit" => ViewerEffectType::Edit,
        "lookat" => ViewerEffectType::LookAt,
        "pointat" => ViewerEffectType::PointAt,
        "voicevisualizer" => ViewerEffectType::VoiceVisualizer,
        "nametag" => ViewerEffectType::NameTag,
        "blob" => ViewerEffectType::Blob,
        "resetskeleton" => ViewerEffectType::ResetSkeleton,
        _ => ViewerEffectType::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "viewer-effect type"))?,
        ),
    })
}

/// Parse a [`LookAtType`] from its name or wire byte.
fn parse_lookat_type(field: &str, value: &str) -> Result<LookAtType, ReplError> {
    Ok(match norm(value).as_str() {
        "none" => LookAtType::None,
        "idle" => LookAtType::Idle,
        "autolisten" => LookAtType::AutoListen,
        "freelook" => LookAtType::FreeLook,
        "respond" => LookAtType::Respond,
        "hover" => LookAtType::Hover,
        "conversation" => LookAtType::Conversation,
        "select" => LookAtType::Select,
        "focus" => LookAtType::Focus,
        "mouselook" => LookAtType::MouseLook,
        "clear" => LookAtType::Clear,
        _ => LookAtType::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "look-at type"))?,
        ),
    })
}

/// Parse a [`PointAtType`] from its name or wire byte.
fn parse_pointat_type(field: &str, value: &str) -> Result<PointAtType, ReplError> {
    Ok(match norm(value).as_str() {
        "none" => PointAtType::None,
        "select" => PointAtType::Select,
        "grab" => PointAtType::Grab,
        "clear" => PointAtType::Clear,
        _ => PointAtType::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "point-at type"))?,
        ),
    })
}

/// Parse an `RGBA` colour argument into the wire `[u8; 4]`, defaulting to
/// opaque white when the field is absent.
///
/// Two spellings are accepted, because two of them were already in use and a
/// transcript written against either must keep replaying: **8 hex digits**
/// (`ff8000ff`), and a **comma-separated** `r,g,b[,a]` of decimal `u8`s with any
/// missing channel defaulting to `255`. They cannot be confused — a hex colour
/// carries no comma, and a `u8` list is never eight bare hex digits long
/// (`12345678` parses as a single out-of-range channel, which is an error
/// either way).
fn color_or_white(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
) -> Result<[u8; 4], ReplError> {
    let mut color = [255_u8; 4];
    let Some(value) = args.opt_str(ctx, field, pos)? else {
        return Ok(color);
    };
    if value.contains(',') {
        for (slot, channel) in color.iter_mut().zip(value.split(',')) {
            *slot = args::literal::<u8>(field, channel.trim(), "u8")?;
        }
        return Ok(color);
    }
    let bytes = args::parse_hex(field, &value)?;
    <[u8; 4]>::try_from(bytes.as_slice())
        .ok()
        .ok_or_else(|| invalid(field, &value, "RGBA colour (8 hex digits or r,g,b[,a])"))
}

/// The default [`ViewerEffectData`] kind for an effect type: structured for the
/// look-at / point-at / spiral-family / skeleton-reset types, `raw` otherwise.
const fn default_effect_data_kind(effect_type: ViewerEffectType) -> &'static str {
    match effect_type {
        ViewerEffectType::LookAt => "lookat",
        ViewerEffectType::PointAt => "pointat",
        ViewerEffectType::ResetSkeleton => "resetskeleton",
        ViewerEffectType::Beam
        | ViewerEffectType::Glow
        | ViewerEffectType::Point
        | ViewerEffectType::Sphere
        | ViewerEffectType::Spiral
        | ViewerEffectType::Edit => "spiral",
        _ => "raw",
    }
}

/// Build the [`ViewerEffectData`] for a `viewer_effect` command: an explicit
/// `data=` selector picks the layout, otherwise it is inferred from the effect
/// type. The structured layouts read `source`/`target`/`position` (and a
/// `look_at`/`point_at` kind), the skeleton reset `target` and
/// `reset_animations`; `raw` reads a `raw=<hex>` blob.
fn parse_effect_data(
    args: &Args,
    ctx: &dyn ReplContext,
    effect_type: ViewerEffectType,
) -> Result<ViewerEffectData, ReplError> {
    let selector = args.str_or(ctx, "data", 200, default_effect_data_kind(effect_type))?;
    match norm(&selector).as_str() {
        "lookat" => Ok(ViewerEffectData::LookAt {
            source: args.opt_agent(ctx, "source", 201)?,
            target: args.opt_object(ctx, "target", 202)?,
            target_position: global_or_zero(args, ctx, "position", 203)?,
            look_at_type: parse_lookat_type("look_at", &args.str_or(ctx, "look_at", 204, "none")?)?,
        }),
        "pointat" => Ok(ViewerEffectData::PointAt {
            source: args.opt_agent(ctx, "source", 201)?,
            target: args.opt_object(ctx, "target", 202)?,
            target_position: global_or_zero(args, ctx, "position", 203)?,
            point_at_type: parse_pointat_type(
                "point_at",
                &args.str_or(ctx, "point_at", 205, "none")?,
            )?,
        }),
        "spiral" => Ok(ViewerEffectData::Spiral {
            source: args.opt_object(ctx, "source", 201)?,
            target: args.opt_object(ctx, "target", 202)?,
            position: global_or_zero(args, ctx, "position", 203)?,
        }),
        "resetskeleton" => Ok(ViewerEffectData::ResetSkeleton {
            target: args.opt_object(ctx, "target", 202)?,
            reset_animations: args.bool_or(ctx, "reset_animations", 207, false)?,
            reserved_flags: 0,
        }),
        "raw" => Ok(ViewerEffectData::Raw(args.bytes_or_empty(ctx, "raw", 206)?)),
        _ => Err(invalid(
            "data",
            &selector,
            "lookat|pointat|spiral|resetskeleton|raw",
        )),
    }
}

/// Parse an [`ExperiencePermission`] from `allow`/`block`/`forget`.
fn parse_experience_permission(
    field: &str,
    value: &str,
) -> Result<ExperiencePermission, ReplError> {
    Ok(match norm(value).as_str() {
        "allow" => ExperiencePermission::Allow,
        "block" => ExperiencePermission::Block,
        "forget" => ExperiencePermission::Forget,
        _ => return Err(invalid(field, value, "experience permission")),
    })
}

/// Parse a [`GroupRoleChange`] from `add`/`remove`.
fn parse_group_role_change(field: &str, value: &str) -> Result<GroupRoleChange, ReplError> {
    match norm(value).as_str() {
        "add" | "0" => Ok(GroupRoleChange::Add),
        "remove" | "1" => Ok(GroupRoleChange::Remove),
        _ => Err(invalid(field, value, "role change")),
    }
}

/// Parse a [`Maturity`] from `pg`/`mature`/`adult`.
fn parse_maturity(field: &str, value: &str) -> Result<Maturity, ReplError> {
    Ok(match norm(value).as_str() {
        "pg" | "general" => Maturity::Pg,
        "mature" | "moderate" => Maturity::Mature,
        "adult" => Maturity::Adult,
        _ => return Err(invalid(field, value, "maturity")),
    })
}

// ---- struct builders ----------------------------------------------------

/// Build a [`RestoreItem`] (the full inventory-item payload shared by the
/// `rez_restore_to_world` / `rez_object_from_inventory` / `rez_script` tokens)
/// from `item_id` plus the twenty optional permission/sale/metadata fields at
/// the positional indices `base..base + 19` (all are also addressable by name).
/// The `group_id` field doubles as the item's group and, when `group_owned` is
/// set, its owning group.
fn restore_item_from_args(
    args: &Args,
    ctx: &dyn ReplContext,
    item_id: InventoryKey,
    base: usize,
) -> Result<RestoreItem, ReplError> {
    // Positional fallback index for the field `base + offset` slots along, kept
    // saturating to honour the no-bare-arithmetic restriction lint.
    let at = |offset: usize| base.saturating_add(offset);
    let owner_id = args.uuid_or_nil(ctx, "owner_id", at(2))?;
    let group_id = args.uuid_or_nil(ctx, "group_id", at(3))?;
    let group_owned = args.bool_or(ctx, "group_owned", at(9), false)?;
    let owner = if group_owned {
        OwnerKey::Group(GroupKey::from(group_id))
    } else {
        OwnerKey::Agent(AgentKey::from(owner_id))
    };
    let group = if group_id.is_nil() {
        None
    } else {
        Some(GroupKey::from(group_id))
    };
    Ok(RestoreItem {
        item_id,
        folder_id: InventoryFolderKey::from(args.uuid_or_nil(ctx, "folder_id", base)?),
        creator_id: AgentKey::from(args.uuid_or_nil(ctx, "creator_id", at(1))?),
        owner,
        group,
        permissions: Permissions5 {
            base: Permissions::from_bits(args.parse_or(ctx, "base_mask", at(4), "u32", 0)?),
            owner: Permissions::from_bits(args.parse_or(ctx, "owner_mask", at(5), "u32", 0)?),
            group: Permissions::from_bits(args.parse_or(ctx, "group_mask", at(6), "u32", 0)?),
            everyone: Permissions::from_bits(args.parse_or(
                ctx,
                "everyone_mask",
                at(7),
                "u32",
                0,
            )?),
            next_owner: Permissions::from_bits(args.parse_or(
                ctx,
                "next_owner_mask",
                at(8),
                "u32",
                0,
            )?),
        },
        transaction_id: args.uuid_or_nil(ctx, "transaction_id", at(10))?,
        asset_type: args.parse_or(ctx, "asset_type", at(11), "i8", -1)?,
        inv_type: args.parse_or(ctx, "inv_type", at(12), "i8", -1)?,
        flags: args.parse_or(ctx, "flags", at(13), "u32", 0)?,
        sale_type: enum_arg_or(
            args,
            ctx,
            "sale_type",
            at(14),
            parse_sale_type,
            SaleType::NotForSale,
        )?,
        sale_price: Some(LindenAmount(args.parse_or(
            ctx,
            "sale_price",
            at(15),
            "u64",
            0,
        )?)),
        name: args.str_or(ctx, "name", at(16), "")?,
        description: args.str_or(ctx, "description", at(17), "")?,
        creation_date: args.parse_or(ctx, "creation_date", at(18), "i32", 0)?,
        crc: args.parse_or(ctx, "crc", at(19), "u32", 0)?,
    })
}

/// Build a [`Throttle`] from seven optional kbps fields (default `0.0`).
fn build_throttle(args: &Args, ctx: &dyn ReplContext) -> Result<Throttle, ReplError> {
    let resend = args.parse_or(ctx, "resend", 0, "kbps", 0.0)?;
    let land = args.parse_or(ctx, "land", 1, "kbps", 0.0)?;
    let wind = args.parse_or(ctx, "wind", 2, "kbps", 0.0)?;
    let cloud = args.parse_or(ctx, "cloud", 3, "kbps", 0.0)?;
    let task = args.parse_or(ctx, "task", 4, "kbps", 0.0)?;
    let texture = args.parse_or(ctx, "texture", 5, "kbps", 0.0)?;
    let asset = args.parse_or(ctx, "asset", 6, "kbps", 0.0)?;
    Throttle::new(resend, land, wind, cloud, task, texture, asset).map_err(|err| {
        ReplError::InvalidArg {
            field: "resend,land,wind,cloud,task,texture,asset".to_owned(),
            value: err.to_string(),
            expected: "finite, non-negative kbps rates".to_owned(),
        }
    })
}

/// Build a [`Camera`]: `eye`+`target` keywords use [`Camera::looking_at`];
/// otherwise the four basis vectors are required.
fn build_camera(args: &Args, ctx: &dyn ReplContext) -> Result<Camera, ReplError> {
    if let (Some(eye), Some(target)) = (
        args.opt_vector(ctx, "eye", 0)?,
        args.opt_vector(ctx, "target", 1)?,
    ) {
        return Ok(Camera::looking_at(eye, target));
    }
    let center = args.req_vector(ctx, "center", 0)?;
    let at_axis = args.req_vector(ctx, "at_axis", 1)?;
    let left_axis = args.req_vector(ctx, "left_axis", 2)?;
    let up_axis = args.req_vector(ctx, "up_axis", 3)?;
    Camera::new(center, at_axis, left_axis, up_axis).map_err(|err| ReplError::InvalidArg {
        field: "at_axis,left_axis,up_axis".to_owned(),
        value: err.to_string(),
        expected: "right-handed orthonormal camera basis (at × left = up)".to_owned(),
    })
}

/// Build a [`ProfileUpdate`] from keyword fields (all optional).
fn build_profile_update(args: &Args, ctx: &dyn ReplContext) -> Result<ProfileUpdate, ReplError> {
    Ok(ProfileUpdate {
        image_id: TextureKey::from(args.uuid_or_nil(ctx, "image_id", 0)?),
        fl_image_id: TextureKey::from(args.uuid_or_nil(ctx, "fl_image_id", 1)?),
        about_text: args.str_or(ctx, "about_text", 2, "")?,
        fl_about_text: args.str_or(ctx, "fl_about_text", 3, "")?,
        allow_publish: args.bool_or(ctx, "allow_publish", 4, false)?,
        mature_publish: args.bool_or(ctx, "mature_publish", 5, false)?,
        profile_url: args.str_or(ctx, "profile_url", 6, "")?,
        hide_age: args
            .opt_str(ctx, "hide_age", 7)?
            .map(|value| args::parse_bool("hide_age", &value))
            .transpose()?,
    })
}

/// Build an [`InterestsUpdate`] from keyword fields.
fn build_interests_update(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<InterestsUpdate, ReplError> {
    Ok(InterestsUpdate {
        want_to_mask: args.parse_or(ctx, "want_to_mask", 0, "u32", 0)?,
        want_to_text: args.str_or(ctx, "want_to_text", 1, "")?,
        skills_mask: args.parse_or(ctx, "skills_mask", 2, "u32", 0)?,
        skills_text: args.str_or(ctx, "skills_text", 3, "")?,
        languages_text: args.str_or(ctx, "languages_text", 4, "")?,
    })
}

/// Build a [`PickUpdate`] from keyword fields.
fn build_pick_update(args: &Args, ctx: &dyn ReplContext) -> Result<PickUpdate, ReplError> {
    Ok(PickUpdate {
        pick_id: PickKey::from(args.uuid_or_nil(ctx, "pick_id", 0)?),
        parcel_id: {
            // A nil/absent parcel id means "use the agent's current parcel".
            let parcel = args.uuid_or_nil(ctx, "parcel_id", 1)?;
            (!parcel.is_nil()).then(|| ParcelKey::from(parcel))
        },
        name: args.str_or(ctx, "name", 2, "")?,
        description: args.str_or(ctx, "description", 3, "")?,
        snapshot_id: args.opt_texture(ctx, "snapshot_id", 4)?,
        pos_global: global_or_zero(args, ctx, "pos_global", 5)?,
        sort_order: args.parse_or(ctx, "sort_order", 6, "i32", 0)?,
        enabled: args.bool_or(ctx, "enabled", 7, true)?,
    })
}

/// Build a [`ClassifiedUpdate`] from keyword fields.
fn build_classified_update(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<ClassifiedUpdate, ReplError> {
    Ok(ClassifiedUpdate {
        classified_id: ClassifiedKey::from(args.uuid_or_nil(ctx, "classified_id", 0)?),
        category: ClassifiedCategory::from_u32(args.parse_or(ctx, "category", 1, "u32", 0)?),
        name: args.str_or(ctx, "name", 2, "")?,
        description: args.str_or(ctx, "description", 3, "")?,
        parcel_id: {
            // A nil/absent parcel id means "use the agent's current parcel".
            let parcel = args.uuid_or_nil(ctx, "parcel_id", 4)?;
            (!parcel.is_nil()).then(|| ParcelKey::from(parcel))
        },
        snapshot_id: args.opt_texture(ctx, "snapshot_id", 5)?,
        pos_global: global_or_zero(args, ctx, "pos_global", 6)?,
        classified_flags: args.parse_or(ctx, "classified_flags", 7, "u8", 0)?,
        price_for_listing: LindenAmount(args.parse_or(ctx, "price_for_listing", 8, "u64", 0)?),
    })
}

/// Build [`CreateGroupParams`] from keyword fields (`name` required).
fn build_create_group_params(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<CreateGroupParams, ReplError> {
    Ok(CreateGroupParams {
        name: args.req_str(ctx, "name", 0)?,
        charter: args.str_or(ctx, "charter", 1, "")?,
        show_in_list: args.bool_or(ctx, "show_in_list", 2, true)?,
        insignia_id: args.opt_texture(ctx, "insignia_id", 3)?,
        membership_fee: LindenAmount(args.parse_or(ctx, "membership_fee", 4, "u64", 0)?),
        open_enrollment: args.bool_or(ctx, "open_enrollment", 5, false)?,
        allow_publish: args.bool_or(ctx, "allow_publish", 6, false)?,
        mature_publish: args.bool_or(ctx, "mature_publish", 7, false)?,
    })
}

/// Build an [`UpdateGroupInfoParams`] from keyword fields (`group_id` required).
fn build_update_group_info_params(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<UpdateGroupInfoParams, ReplError> {
    Ok(UpdateGroupInfoParams {
        group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
        charter: args.str_or(ctx, "charter", 1, "")?,
        show_in_list: args.bool_or(ctx, "show_in_list", 2, true)?,
        insignia_id: args.opt_texture(ctx, "insignia_id", 3)?,
        membership_fee: LindenAmount(args.parse_or(ctx, "membership_fee", 4, "u64", 0)?),
        open_enrollment: args.bool_or(ctx, "open_enrollment", 5, false)?,
        allow_publish: args.bool_or(ctx, "allow_publish", 6, false)?,
        mature_publish: args.bool_or(ctx, "mature_publish", 7, false)?,
    })
}

/// Build a [`NewInventoryItem`] from keyword fields.
fn build_new_inventory_item(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<NewInventoryItem, ReplError> {
    Ok(NewInventoryItem {
        folder_id: InventoryFolderKey::from(args.uuid_or_nil(ctx, "folder_id", 0)?),
        transaction_id: args.uuid_or_nil(ctx, "transaction_id", 1)?,
        next_owner_mask: Permissions::from_bits(args.parse_or(
            ctx,
            "next_owner_mask",
            2,
            "u32",
            0,
        )?),
        asset_type: enum_arg_or(
            args,
            ctx,
            "asset_type",
            3,
            parse_asset_type,
            AssetType::Texture,
        )?,
        inv_type: enum_arg_or(
            args,
            ctx,
            "inv_type",
            4,
            parse_inventory_type,
            InventoryType::Texture,
        )?,
        wearable_type: enum_arg_or(
            args,
            ctx,
            "wearable_type",
            5,
            parse_wearable_type,
            WearableType::Shape,
        )?,
        name: args.str_or(ctx, "name", 6, "")?,
        description: args.str_or(ctx, "description", 7, "")?,
    })
}

/// Build a [`NewInventoryLink`] from keyword fields (`linked_id` required). When
/// `folder_link` is set the target is treated as a folder/category, otherwise as
/// an item.
fn build_new_inventory_link(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<NewInventoryLink, ReplError> {
    let linked_uuid = args.req_uuid(ctx, "linked_id", 1)?;
    let folder_link = args.bool_or(ctx, "folder_link", 5, false)?;
    let linked_id = if folder_link {
        InventoryItemOrFolderKey::Folder(InventoryFolderKey::from(linked_uuid))
    } else {
        InventoryItemOrFolderKey::Item(InventoryKey::from(linked_uuid))
    };
    Ok(NewInventoryLink {
        folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
        linked_id,
        link_type: enum_arg_or(
            args,
            ctx,
            "link_type",
            2,
            parse_asset_type,
            AssetType::Other(24),
        )?,
        inv_type: enum_arg_or(
            args,
            ctx,
            "inv_type",
            3,
            parse_inventory_type,
            InventoryType::Texture,
        )?,
        name: args.str_or(ctx, "name", 4, "")?,
        description: args.str_or(ctx, "description", 6, "")?,
    })
}

/// Build an [`InventoryItem`] from keyword fields (`item_id` required).
fn build_inventory_item(args: &Args, ctx: &dyn ReplContext) -> Result<InventoryItem, ReplError> {
    let owner_id = args.uuid_or_nil(ctx, "owner_id", 11)?;
    let group_id = args.uuid_or_nil(ctx, "group_id", 14)?;
    let group_owned = args.bool_or(ctx, "group_owned", 15, false)?;
    let owner = if group_owned {
        OwnerKey::Group(GroupKey::from(group_id))
    } else {
        OwnerKey::Agent(AgentKey::from(owner_id))
    };
    let group = if group_id.is_nil() {
        None
    } else {
        Some(GroupKey::from(group_id))
    };
    Ok(InventoryItem {
        item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
        folder_id: InventoryFolderKey::from(args.uuid_or_nil(ctx, "folder_id", 1)?),
        name: args.str_or(ctx, "name", 2, "")?,
        description: args.str_or(ctx, "description", 3, "")?,
        asset_id: args.uuid_or_nil(ctx, "asset_id", 4)?,
        item_type: args.parse_or(ctx, "item_type", 5, "i8", 0)?,
        inv_type: args.parse_or(ctx, "inv_type", 6, "i8", 0)?,
        flags: args.parse_or(ctx, "flags", 7, "u32", 0)?,
        sale_type: args.parse_or(ctx, "sale_type", 8, "u8", 0)?,
        sale_price: Some(LindenAmount(args.parse_or(
            ctx,
            "sale_price",
            9,
            "u64",
            0,
        )?)),
        creation_date: args.parse_or(ctx, "creation_date", 10, "i32", 0)?,
        owner,
        last_owner_id: args.uuid_or_nil(ctx, "last_owner_id", 12)?,
        creator_id: AgentKey::from(args.uuid_or_nil(ctx, "creator_id", 13)?),
        group,
        permissions: Permissions5 {
            base: Permissions::from_bits(args.parse_or(ctx, "base_mask", 16, "u32", 0)?),
            owner: Permissions::from_bits(args.parse_or(ctx, "owner_mask", 17, "u32", 0)?),
            group: Permissions::from_bits(args.parse_or(ctx, "group_mask", 18, "u32", 0)?),
            everyone: Permissions::from_bits(args.parse_or(ctx, "everyone_mask", 19, "u32", 0)?),
            next_owner: Permissions::from_bits(args.parse_or(
                ctx,
                "next_owner_mask",
                20,
                "u32",
                0,
            )?),
        },
    })
}

/// Build a [`ParcelUpdate`] from keyword fields (`local_id` required).
fn build_parcel_update(args: &Args, ctx: &dyn ReplContext) -> Result<ParcelUpdate, ReplError> {
    Ok(ParcelUpdate {
        local_id: RegionLocalParcelId(args.req_parse(ctx, "local_id", 0, "i32")?),
        parcel_flags: ParcelFlags::from_bits(args.parse_or(ctx, "parcel_flags", 1, "u32", 0)?),
        sale_price: Some(LindenAmount(args.parse_or(
            ctx,
            "sale_price",
            2,
            "u64",
            0,
        )?)),
        name: args.str_or(ctx, "name", 3, "")?,
        description: args.str_or(ctx, "description", 4, "")?,
        music_url: args.opt_url(ctx, "music_url", 5)?,
        media_url: args.opt_url(ctx, "media_url", 6)?,
        media_id: args.opt_texture(ctx, "media_id", 7)?,
        media_auto_scale: args.bool_or(ctx, "media_auto_scale", 8, false)?,
        group_id: args.opt_group(ctx, "group_id", 9)?,
        pass_price: LindenAmount(args.parse_or(ctx, "pass_price", 10, "u64", 0)?),
        pass_hours: args.parse_or(ctx, "pass_hours", 11, "f32", 0.0)?,
        category: ParcelCategory::from_u8(args.parse_or(ctx, "category", 12, "u8", 0)?),
        auth_buyer_id: args.opt_agent(ctx, "auth_buyer_id", 13)?,
        snapshot_id: args.opt_texture(ctx, "snapshot_id", 14)?,
        user_location: args.opt_vector(ctx, "user_location", 15)?.map_or(
            RegionCoordinates::new(0.0, 0.0, 0.0),
            RegionCoordinates::from,
        ),
        user_look_at: args
            .opt_vector(ctx, "user_look_at", 16)?
            .map_or(Direction::ZERO, |v| Direction::new(v.x, v.y, v.z)),
        landing_type: args.parse_or(ctx, "landing_type", 17, "u8", 0)?,
        // Not settable here: a raw record from keywords. Over the capability
        // they go out as the reference viewer's defaults.
        media_data: None,
        media_sharing: None,
        see_avs: None,
        any_av_sounds: None,
        group_av_sounds: None,
        obscure_moap: None,
    })
}

/// Build an [`AgentPreferences`] from optional keyword fields. Only the fields
/// present on the line are set ([`Some`]); the rest stay [`None`] so the update
/// changes only what was named. The three permission masks
/// (`perm_group`/`perm_everyone`/`perm_next_owner`) collapse into one
/// [`ObjectPermMasks`] when any is present (absent masks default to `0`).
fn build_agent_preferences(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<AgentPreferences, ReplError> {
    let perm_group = args.opt_parse::<i32>(ctx, "perm_group", 1, "i32")?;
    let perm_everyone = args.opt_parse::<i32>(ctx, "perm_everyone", 2, "i32")?;
    let perm_next_owner = args.opt_parse::<i32>(ctx, "perm_next_owner", 3, "i32")?;
    let default_object_perm_masks =
        if perm_group.is_some() || perm_everyone.is_some() || perm_next_owner.is_some() {
            Some(ObjectPermMasks {
                group: perm_group.unwrap_or(0),
                everyone: perm_everyone.unwrap_or(0),
                next_owner: perm_next_owner.unwrap_or(0),
            })
        } else {
            None
        };
    Ok(AgentPreferences {
        hover_height: args.opt_parse::<f64>(ctx, "hover_height", 0, "f64")?,
        default_object_perm_masks,
        max_access_pref: args.opt_str(ctx, "max_access", 4)?,
        language: args.opt_str(ctx, "language", 5)?,
        language_is_public: args.opt_parse::<bool>(ctx, "language_is_public", 6, "bool")?,
        god_level: None,
    })
}

/// Build a [`RegionInfoUpdate`] from keyword fields.
fn build_region_info_update(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<RegionInfoUpdate, ReplError> {
    let maturity = match args.opt_str(ctx, "maturity", 6)? {
        Some(value) => parse_maturity("maturity", &value)?,
        None => Maturity::Pg,
    };
    Ok(RegionInfoUpdate {
        block_terraform: args.bool_or(ctx, "block_terraform", 0, false)?,
        block_fly: args.bool_or(ctx, "block_fly", 1, false)?,
        allow_damage: args.bool_or(ctx, "allow_damage", 2, false)?,
        allow_land_resell: args.bool_or(ctx, "allow_land_resell", 3, true)?,
        agent_limit: args.parse_or(ctx, "agent_limit", 4, "i32", 40)?,
        object_bonus: args.parse_or(ctx, "object_bonus", 5, "f32", 1.0)?,
        maturity,
        restrict_pushobject: args.bool_or(ctx, "restrict_pushobject", 7, false)?,
        allow_parcel_changes: args.bool_or(ctx, "allow_parcel_changes", 8, true)?,
        block_fly_over: args.bool_or(ctx, "block_fly_over", 9, false)?,
        block_parcel_search: args.bool_or(ctx, "block_parcel_search", 10, false)?,
    })
}

/// A comma-separated list of exactly `N` values parsed via [`FromStr`], or
/// `default` when the field is absent. Used for the fixed-width per-corner
/// terrain arrays, where a partial list is a mistake rather than a shorthand.
fn fixed_list<T, const N: usize>(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
    expected: &str,
    default: [T; N],
) -> Result<[T; N], ReplError>
where
    T: std::str::FromStr,
{
    let values = args.vec_parse::<T>(ctx, field, pos, expected)?;
    if values.is_empty() {
        return Ok(default);
    }
    let given = values.len();
    <[T; N]>::try_from(values).ok().ok_or_else(|| {
        invalid(
            field,
            &format!("{given} value(s)"),
            &format!("exactly {N} comma-separated {expected} values"),
        )
    })
}

/// Build a [`RegionTerrainUpdate`] from keyword fields, each defaulting to the
/// type's own default so only the differing settings need be given.
fn build_region_terrain_update(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<RegionTerrainUpdate, ReplError> {
    let defaults = RegionTerrainUpdate::default();
    let given = args.vec_uuid(ctx, "detail_textures", 6)?;
    let detail_textures = if given.is_empty() {
        defaults.detail_textures
    } else {
        let count = given.len();
        <[Uuid; 4]>::try_from(given).ok().ok_or_else(|| {
            invalid(
                "detail_textures",
                &format!("{count} value(s)"),
                "exactly 4 comma-separated UUIDs",
            )
        })?
    };
    Ok(RegionTerrainUpdate {
        water_height: args.parse_or(ctx, "water_height", 0, "f32", defaults.water_height)?,
        terrain_raise_limit: args.parse_or(
            ctx,
            "terrain_raise_limit",
            1,
            "f32",
            defaults.terrain_raise_limit,
        )?,
        terrain_lower_limit: args.parse_or(
            ctx,
            "terrain_lower_limit",
            2,
            "f32",
            defaults.terrain_lower_limit,
        )?,
        use_estate_sun: args.bool_or(ctx, "use_estate_sun", 3, defaults.use_estate_sun)?,
        fixed_sun: args.bool_or(ctx, "fixed_sun", 4, defaults.fixed_sun)?,
        sun_hour: args.parse_or(ctx, "sun_hour", 5, "f32", defaults.sun_hour)?,
        detail_textures,
        start_heights: fixed_list::<f32, 4>(
            args,
            ctx,
            "start_heights",
            7,
            "f32",
            defaults.start_heights,
        )?,
        height_ranges: fixed_list::<f32, 4>(
            args,
            ctx,
            "height_ranges",
            8,
            "f32",
            defaults.height_ranges,
        )?,
    })
}

/// Parse a [`LoggedChatType`] from its name.
fn parse_logged_chat_type(field: &str, value: &str) -> Result<LoggedChatType, ReplError> {
    Ok(match norm(value).as_str() {
        "nearby" | "local" => LoggedChatType::Nearby,
        "im" | "instantmessage" => LoggedChatType::InstantMessage,
        "group" => LoggedChatType::Group,
        "conference" | "adhoc" => LoggedChatType::Conference,
        _ => return Err(invalid(field, value, "nearby|im|group|conference")),
    })
}

/// Build a [`ChatLogConfig`] from keyword fields, layered over the type's own
/// defaults so an unmentioned knob keeps its default rather than being reset.
///
/// `timestamp` selects the `[…]` prefix: `none` omits it, `time` renders
/// `[HH:MM:SS]`, `datetime` prepends the date. `clock` and `seconds` refine
/// whichever prefix is left.
fn build_chat_log_config(args: &Args, ctx: &dyn ReplContext) -> Result<ChatLogConfig, ReplError> {
    let defaults = ChatLogConfig::default();
    let mut enabled = BTreeSet::new();
    for record in args.vec_records(ctx, "enabled", 0)? {
        enabled.insert(parse_logged_chat_type(
            "enabled",
            record_field("enabled", &record, 0)?,
        )?);
    }
    let date = match args.str_or(ctx, "timestamp", 3, "datetime")?.as_str() {
        "none" | "off" => None,
        "time" => Some(false),
        "datetime" | "date" => Some(true),
        other => return Err(invalid("timestamp", other, "none|time|datetime")),
    };
    let clock = match args.str_or(ctx, "clock", 4, "24")?.as_str() {
        "24" => ClockStyle::TwentyFourHour,
        "12" => ClockStyle::TwelveHour,
        other => return Err(invalid("clock", other, "24|12")),
    };
    let seconds = args.bool_or(ctx, "seconds", 5, true)?;
    Ok(ChatLogConfig {
        enabled,
        legacy_im_names: args.bool_or(ctx, "legacy_im_names", 1, defaults.legacy_im_names)?,
        date_suffix: args.bool_or(ctx, "date_suffix", 2, defaults.date_suffix)?,
        timestamp: date.map(|date| TimestampFormat {
            date,
            seconds,
            clock,
        }),
        recall_window: args.parse_or(ctx, "recall_window", 6, "usize", defaults.recall_window)?,
        conversation_log: args.bool_or(ctx, "conversation_log", 7, defaults.conversation_log)?,
        conversation_log_retention_days: args.parse_or(
            ctx,
            "conversation_log_retention_days",
            8,
            "u32",
            defaults.conversation_log_retention_days,
        )?,
        swallow_rlv_commands: args.bool_or(
            ctx,
            "swallow_rlv_commands",
            9,
            defaults.swallow_rlv_commands,
        )?,
        obey_temp_attachments: args.bool_or(
            ctx,
            "obey_temp_attachments",
            10,
            defaults.obey_temp_attachments,
        )?,
    })
}

/// An `<s,t>` pair of `f32`s, or `default` when the field is absent (a texture
/// transform's offset or repeats).
fn pair_or(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
    default: (f32, f32),
) -> Result<(f32, f32), ReplError> {
    match args.opt_str(ctx, field, pos)? {
        Some(value) => {
            let [s, t] = args::parse_components::<f32, 2>(field, &value, "pair <s,t>")?;
            Ok((s, t))
        }
        None => Ok(default),
    }
}

/// Build a [`LegacyMaterial`] from keyword fields, each defaulting to the
/// no-op value (no maps, identity transforms, opaque white highlight) so only
/// the channels being set need be given.
fn build_legacy_material(args: &Args, ctx: &dyn ReplContext) -> Result<LegacyMaterial, ReplError> {
    Ok(LegacyMaterial {
        normal_map: TextureKey::from(args.uuid_or_nil(ctx, "normal_map", 100)?),
        normal_offset: pair_or(args, ctx, "normal_offset", 101, (0.0, 0.0))?,
        normal_repeat: pair_or(args, ctx, "normal_repeat", 102, (1.0, 1.0))?,
        normal_rotation: args.parse_or(ctx, "normal_rotation", 103, "f32", 0.0)?,
        specular_map: TextureKey::from(args.uuid_or_nil(ctx, "specular_map", 104)?),
        specular_offset: pair_or(args, ctx, "specular_offset", 105, (0.0, 0.0))?,
        specular_repeat: pair_or(args, ctx, "specular_repeat", 106, (1.0, 1.0))?,
        specular_rotation: args.parse_or(ctx, "specular_rotation", 107, "f32", 0.0)?,
        specular_color: color_or_white(args, ctx, "specular_color", 108)?,
        specular_exponent: args.parse_or(ctx, "specular_exponent", 109, "u8", 0)?,
        environment_intensity: args.parse_or(ctx, "environment_intensity", 110, "u8", 0)?,
        diffuse_alpha_mode: args.parse_or(ctx, "diffuse_alpha_mode", 111, "u8", 0)?,
        alpha_mask_cutoff: args.parse_or(ctx, "alpha_mask_cutoff", 112, "u8", 0)?,
    })
}

/// Build an [`ObjectTransform`] from optional position/rotation/scale fields.
fn build_object_transform(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<ObjectTransform, ReplError> {
    Ok(ObjectTransform {
        position: args.opt_vector(ctx, "position", 1)?,
        rotation: args.opt_rotation(ctx, "rotation", 2)?,
        scale: args.opt_vector(ctx, "scale", 3)?,
        group: args.bool_or(ctx, "group", 4, false)?,
        uniform: args.bool_or(ctx, "uniform", 5, false)?,
    })
}

/// Build [`ObjectFlagSettings`] from four optional bool fields.
fn build_object_flag_settings(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<ObjectFlagSettings, ReplError> {
    Ok(ObjectFlagSettings {
        use_physics: args.bool_or(ctx, "use_physics", 1, false)?,
        is_temporary: args.bool_or(ctx, "is_temporary", 2, false)?,
        is_phantom: args.bool_or(ctx, "is_phantom", 3, false)?,
        casts_shadows: args.bool_or(ctx, "casts_shadows", 4, true)?,
    })
}

/// Build the optional `ExtraPhysics` record of a `set_object_flags`: absent
/// without `physics_shape=`, and otherwise the whole record, every one of its
/// five fields required — the wire block states all of them, so a default for
/// one would silently overwrite the prim's own value.
fn build_object_physics_record(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<Option<sl_proto::ObjectPhysicsData>, ReplError> {
    let Some(shape) = args.opt_str(ctx, "physics_shape", 5)? else {
        return Ok(None);
    };
    Ok(Some(sl_proto::ObjectPhysicsData {
        physics_shape_type: parse_physics_shape("physics_shape", &shape)?,
        density: args.req_parse(ctx, "density", 6, "f32")?,
        friction: args.req_parse(ctx, "friction", 7, "f32")?,
        restitution: args.req_parse(ctx, "restitution", 8, "f32")?,
        gravity_multiplier: args.req_parse(ctx, "gravity", 9, "f32")?,
    }))
}

/// Parse a physics shape type: `prim`, `none`, `convex` (or `convex_hull`),
/// or its raw byte.
fn parse_physics_shape(field: &str, value: &str) -> Result<sl_proto::PhysicsShapeType, ReplError> {
    use sl_proto::PhysicsShapeType;
    Ok(match norm(value).as_str() {
        "prim" => PhysicsShapeType::Prim,
        "none" => PhysicsShapeType::None,
        "convex" | "convexhull" => PhysicsShapeType::ConvexHull,
        _ => PhysicsShapeType::from_u8(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "physics shape type"))?,
        ),
    })
}

/// Build [`PrimShapeParams`] from keyword fields, defaulting each to a unit
/// cube's path/profile geometry (square profile, line path, full top size) so
/// only the differing fields need be given. The values are the quantized wire
/// integers (see [`PrimShapeParams`]).
fn build_prim_shape_params(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<PrimShapeParams, ReplError> {
    Ok(PrimShapeParams {
        path_curve: args.parse_or(ctx, "path_curve", 100, "u8", 0x10)?,
        profile_curve: args.parse_or(ctx, "profile_curve", 101, "u8", 0x01)?,
        path_begin: args.parse_or(ctx, "path_begin", 102, "u16", 0)?,
        path_end: args.parse_or(ctx, "path_end", 103, "u16", 0)?,
        path_scale_x: args.parse_or(ctx, "path_scale_x", 104, "u8", 100)?,
        path_scale_y: args.parse_or(ctx, "path_scale_y", 105, "u8", 100)?,
        path_shear_x: args.parse_or(ctx, "path_shear_x", 106, "u8", 0)?,
        path_shear_y: args.parse_or(ctx, "path_shear_y", 107, "u8", 0)?,
        path_twist: args.parse_or(ctx, "path_twist", 108, "i8", 0)?,
        path_twist_begin: args.parse_or(ctx, "path_twist_begin", 109, "i8", 0)?,
        path_radius_offset: args.parse_or(ctx, "path_radius_offset", 110, "i8", 0)?,
        path_taper_x: args.parse_or(ctx, "path_taper_x", 111, "i8", 0)?,
        path_taper_y: args.parse_or(ctx, "path_taper_y", 112, "i8", 0)?,
        path_revolutions: args.parse_or(ctx, "path_revolutions", 113, "u8", 0)?,
        path_skew: args.parse_or(ctx, "path_skew", 114, "i8", 0)?,
        profile_begin: args.parse_or(ctx, "profile_begin", 115, "u16", 0)?,
        profile_end: args.parse_or(ctx, "profile_end", 116, "u16", 0)?,
        profile_hollow: args.parse_or(ctx, "profile_hollow", 117, "u16", 0)?,
    })
}

/// Build [`ObjectExtraParams`] from keyword fields covering every subtype. A
/// subtype is included only when enabled (`flexi=true`, `light=true`,
/// `reflection_probe=true`, or a `sculpt_texture` / `projector_texture` /
/// `extended_mesh_flags` / `material_faces`+`material_ids` given); every subtype
/// left absent is *cleared* on the object, mirroring the reference viewer's
/// `sendExtraParameters`.
fn build_object_extra_params(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<ObjectExtraParams, ReplError> {
    let flexible = if args.bool_or(ctx, "flexi", 100, false)? {
        Some(FlexibleData {
            softness: args.parse_or(ctx, "flexi_softness", 101, "u8", 0)?,
            tension: args.parse_or(ctx, "flexi_tension", 102, "f32", 1.0)?,
            air_friction: args.parse_or(ctx, "flexi_air_friction", 103, "f32", 0.0)?,
            gravity: args.parse_or(ctx, "flexi_gravity", 104, "f32", 0.0)?,
            wind_sensitivity: args.parse_or(ctx, "flexi_wind", 105, "f32", 0.0)?,
            user_force: args.opt_vector(ctx, "flexi_force", 106)?.unwrap_or(Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            }),
        })
    } else {
        None
    };
    let light = if args.bool_or(ctx, "light", 110, false)? {
        Some(LightData {
            color: color_or_white(args, ctx, "light_color", 111)?,
            radius: args.parse_or(ctx, "light_radius", 112, "f32", 5.0)?,
            cutoff: args.parse_or(ctx, "light_cutoff", 113, "f32", 0.0)?,
            falloff: args.parse_or(ctx, "light_falloff", 114, "f32", 1.0)?,
        })
    } else {
        None
    };
    let sculpt = match args.opt_str(ctx, "sculpt_texture", 120)? {
        Some(value) => Some(SculptData {
            texture: SculptOrMeshKey::Sculpt(TextureKey::from(args::literal_uuid(
                "sculpt_texture",
                &value,
            )?)),
            sculpt_type: args.parse_or(ctx, "sculpt_type", 121, "u8", 0)?,
        }),
        None => None,
    };
    // A projected-light texture turns the object's light into a projector; the
    // params vector is `(field-of-view, focus, ambiance)`.
    let light_image = match args.opt_str(ctx, "projector_texture", 130)? {
        Some(value) => Some(LightImage {
            texture: TextureKey::from(args::literal_uuid("projector_texture", &value)?),
            params: args
                .opt_vector(ctx, "projector_params", 131)?
                .unwrap_or(Vector {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                }),
        }),
        None => None,
    };
    let extended_mesh = args
        .opt_parse::<u32>(ctx, "extended_mesh_flags", 132, "u32")?
        .map(|flags| ExtendedMesh { flags });
    let reflection_probe = if args.bool_or(ctx, "reflection_probe", 133, false)? {
        Some(ReflectionProbe {
            ambiance: args.parse_or(ctx, "probe_ambiance", 134, "f32", 0.0)?,
            clip_distance: args.parse_or(ctx, "probe_clip_distance", 135, "f32", 0.0)?,
            flags: ReflectionProbeFlags::from_bits(args.parse_or(
                ctx,
                "probe_flags",
                136,
                "u8",
                0,
            )?),
        })
    } else {
        None
    };
    // Per-face GLTF material references are two parallel lists: a face index and
    // a material asset id per entry.
    let material_faces = args.vec_parse::<u8>(ctx, "material_faces", 137, "u8")?;
    let material_ids = args.vec_uuid(ctx, "material_ids", 138)?;
    if material_faces.len() != material_ids.len() {
        return Err(invalid(
            "material_faces",
            &format!("{} faces, {} ids", material_faces.len(), material_ids.len()),
            "equal-length material_faces and material_ids lists",
        ));
    }
    let render_material = material_faces
        .into_iter()
        .zip(material_ids)
        .map(|(face, material_id)| RenderMaterialRef { face, material_id })
        .collect();
    Ok(ObjectExtraParams {
        flexible,
        light,
        sculpt,
        light_image,
        extended_mesh,
        render_material,
        reflection_probe,
    })
}

/// Build a [`MediaEntry`] from keyword fields (defaults match an empty entry).
fn build_media_entry(args: &Args, ctx: &dyn ReplContext) -> Result<MediaEntry, ReplError> {
    Ok(MediaEntry {
        alt_image_enable: args.bool_or(ctx, "alt_image_enable", 100, false)?,
        controls: args.parse_or(ctx, "controls", 101, "i32", 0)?,
        current_url: args.opt_url(ctx, "current_url", 102)?,
        home_url: args.opt_url(ctx, "home_url", 103)?,
        auto_loop: args.bool_or(ctx, "auto_loop", 104, false)?,
        auto_play: args.bool_or(ctx, "auto_play", 105, false)?,
        auto_scale: args.bool_or(ctx, "auto_scale", 106, false)?,
        auto_zoom: args.bool_or(ctx, "auto_zoom", 107, false)?,
        first_click_interact: args.bool_or(ctx, "first_click_interact", 108, false)?,
        width_pixels: args.parse_or(ctx, "width_pixels", 109, "i32", 0)?,
        height_pixels: args.parse_or(ctx, "height_pixels", 110, "i32", 0)?,
        whitelist_enable: args.bool_or(ctx, "whitelist_enable", 111, false)?,
        whitelist: args.vec_parse(ctx, "whitelist", 112, "url")?,
        perms_interact: args.parse_or(ctx, "perms_interact", 113, "u8", 0)?,
        perms_control: args.parse_or(ctx, "perms_control", 114, "u8", 0)?,
    })
}

/// Build a [`VoiceProvisionRequest`] from keyword fields (default: Vivox).
fn build_voice_request(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<VoiceProvisionRequest, ReplError> {
    Ok(VoiceProvisionRequest {
        voice_server_type: args.opt_str(ctx, "voice_server_type", 0)?,
        channel_type: args.opt_str(ctx, "channel_type", 1)?,
        parcel_local_id: match args.opt_str(ctx, "parcel_local_id", 2)? {
            Some(value) => Some(RegionLocalParcelId(args::literal::<i32>(
                "parcel_local_id",
                &value,
                "i32",
            )?)),
            None => None,
        },
        jsep_offer_sdp: args.opt_str(ctx, "jsep_offer_sdp", 3)?,
        logout: args.bool_or(ctx, "logout", 4, false)?,
        viewer_session: args.opt_str(ctx, "viewer_session", 5)?,
        channel: args.opt_str(ctx, "channel", 6)?,
        credentials: args.opt_str(ctx, "credentials", 7)?,
    })
}

/// Build an [`ExperienceUpdate`] from keyword fields (`public_id` required).
fn build_experience_update(
    args: &Args,
    ctx: &dyn ReplContext,
) -> Result<ExperienceUpdate, ReplError> {
    Ok(ExperienceUpdate {
        public_id: ExperienceKey::from(args.req_uuid(ctx, "public_id", 0)?),
        name: args.str_or(ctx, "name", 1, "")?,
        description: args.str_or(ctx, "description", 2, "")?,
        maturity: args.parse_or(ctx, "maturity", 3, "i32", 0)?,
        properties: args.parse_or(ctx, "properties", 4, "i32", 0)?,
        slurl: match args.opt_str(ctx, "slurl", 5)? {
            Some(value) => {
                sl_proto::ExperienceLocation::from_wire("slurl", &value).map_err(|_invalid| {
                    ReplError::InvalidArg {
                        field: "slurl".to_owned(),
                        value,
                        expected: "a URL, `last` or `home`".to_owned(),
                    }
                })?
            }
            None => None,
        },
        extended_metadata: args.str_or(ctx, "extended_metadata", 6, "")?,
        group: args.opt_uuid(ctx, "group_id", 7)?.map(GroupKey::from),
    })
}

/// Build a [`ChatSessionKind`] from a `kind` keyword (`direct` / `group` /
/// `conference`) at `kind_pos` and its id at the following position.
fn build_chat_session_kind(
    args: &Args,
    ctx: &dyn ReplContext,
    kind_pos: usize,
) -> Result<ChatSessionKind, ReplError> {
    let kind = args.req_str(ctx, "kind", kind_pos)?;
    let id = args.req_uuid(ctx, "id", kind_pos.saturating_add(1))?;
    Ok(match norm(&kind).as_str() {
        "direct" => ChatSessionKind::Direct {
            peer: AgentKey::from(id),
        },
        "group" => ChatSessionKind::Group {
            group_id: GroupKey::from(id),
        },
        "conference" => ChatSessionKind::Conference {
            id: ImSessionId::from(id),
        },
        _ => return Err(invalid("kind", &kind, "chat session kind")),
    })
}

/// Build an [`InventoryOffer`] from keyword fields.
fn build_inventory_offer(args: &Args, ctx: &dyn ReplContext) -> Result<InventoryOffer, ReplError> {
    let asset_type = enum_arg(args, ctx, "asset_type", 0, parse_asset_type)?;
    let id = args.req_uuid(ctx, "item_id", 1)?;
    // A folder offer types the id as a folder; any other asset class as an item.
    let item_id = if matches!(asset_type, AssetType::Folder) {
        InventoryItemOrFolderKey::Folder(InventoryFolderKey::from(id))
    } else {
        InventoryItemOrFolderKey::Item(InventoryKey::from(id))
    };
    Ok(InventoryOffer {
        asset_type,
        item_id: Some(item_id),
        transaction_id: args.uuid_or_nil(ctx, "transaction_id", 2)?,
        from_agent_id: AgentKey::from(args.uuid_or_nil(ctx, "from_agent_id", 3)?),
        from_task: args.bool_or(ctx, "from_task", 4, false)?,
    })
}

/// A `(Uuid, bool)` pair list (`uuid:true,uuid:false`).
fn uuid_bool_pairs(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
) -> Result<Vec<(Uuid, bool)>, ReplError> {
    let mut out = Vec::new();
    for record in args.vec_records(ctx, field, pos)? {
        let id = args::literal_uuid(field, record_field(field, &record, 0)?)?;
        let flag = args::literal_bool(field, record_field(field, &record, 1)?)?;
        out.push((id, flag));
    }
    Ok(out)
}

/// A `(Uuid, u8)` pair list (`uuid:index,…`).
fn uuid_u8_pairs(
    args: &Args,
    ctx: &dyn ReplContext,
    field: &str,
    pos: usize,
) -> Result<Vec<(Uuid, u8)>, ReplError> {
    let mut out = Vec::new();
    for record in args.vec_records(ctx, field, pos)? {
        let id = args::literal_uuid(field, record_field(field, &record, 0)?)?;
        let index = args::literal::<u8>(field, record_field(field, &record, 1)?, "u8")?;
        out.push((id, index));
    }
    Ok(out)
}

/// Build the full set of command specs, one per [`Command`] variant.
fn all_specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            name: "send",
            usage: "(not supported: arbitrary messages cannot be built from text)",
            build: |_args, _ctx| {
                Err(ReplError::NotSupported(
                    "send",
                    "construct a specific command instead of a raw message",
                ))
            },
        },
        CommandSpec {
            name: "chat",
            usage: "<message> [chat_type=normal] [channel=0]",
            build: |args, ctx| {
                let chat_type = match args.opt_str(ctx, "chat_type", 1)? {
                    Some(value) => parse_chat_type("chat_type", &value)?,
                    None => ChatType::Normal,
                };
                Ok(Command::Chat {
                    message: args.req_str(ctx, "message", 0)?,
                    chat_type,
                    channel: ChatChannel(args.parse_or(ctx, "channel", 2, "i32", 0)?),
                })
            },
        },
        CommandSpec {
            name: "typing",
            usage: "<typing: true|false>",
            build: |args, ctx| Ok(Command::Typing(args.req_bool(ctx, "typing", 0)?)),
        },
        CommandSpec {
            name: "im",
            usage: "<to_agent_id> <message>",
            build: |args, ctx| {
                Ok(Command::InstantMessage {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    message: args.req_str(ctx, "message", 1)?,
                })
            },
        },
        CommandSpec {
            name: "auto_response",
            usage: "<to_agent_id> <message>",
            build: |args, ctx| {
                Ok(Command::AutoResponse {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    message: args.req_str(ctx, "message", 1)?,
                })
            },
        },
        CommandSpec {
            name: "im_typing",
            usage: "<to_agent_id> <typing: true|false>",
            build: |args, ctx| {
                Ok(Command::ImTyping {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    typing: args.req_bool(ctx, "typing", 1)?,
                })
            },
        },
        CommandSpec {
            name: "set_controls",
            usage: "<bits-u32>",
            build: |args, ctx| {
                Ok(Command::SetControls(ControlFlags::from_bits(
                    args.req_parse(ctx, "bits", 0, "u32")?,
                )))
            },
        },
        CommandSpec {
            name: "set_throttle",
            usage: "[resend=] [land=] [wind=] [cloud=] [task=] [texture=] [asset=]",
            build: |args, ctx| Ok(Command::SetThrottle(build_throttle(args, ctx)?)),
        },
        CommandSpec {
            name: "set_rotation",
            usage: "<body-rot> <head-rot>",
            build: |args, ctx| {
                Ok(Command::SetRotation {
                    body: args.req_rotation(ctx, "body", 0)?,
                    head: args.req_rotation(ctx, "head", 1)?,
                })
            },
        },
        CommandSpec {
            name: "set_camera",
            usage: "eye=<v> target=<v> | center=<v> at_axis=<v> left_axis=<v> up_axis=<v>",
            build: |args, ctx| Ok(Command::SetCamera(build_camera(args, ctx)?)),
        },
        CommandSpec {
            name: "stand",
            usage: "",
            build: |_args, _ctx| Ok(Command::Stand),
        },
        CommandSpec {
            name: "finish_animation",
            usage: "",
            build: |_args, _ctx| Ok(Command::FinishAnimation),
        },
        CommandSpec {
            name: "sit_on_ground",
            usage: "",
            build: |_args, _ctx| Ok(Command::SitOnGround),
        },
        CommandSpec {
            name: "sit",
            usage: "<target> <offset-vec>",
            build: |args, ctx| {
                Ok(Command::Sit {
                    target: args.req_object(ctx, "target", 0)?,
                    offset: args.req_vector(ctx, "offset", 1)?,
                })
            },
        },
        CommandSpec {
            name: "autopilot",
            usage: "<global_x> <global_y> <z>",
            build: |args, ctx| {
                Ok(Command::Autopilot {
                    global_x: args.req_parse(ctx, "global_x", 0, "f64")?,
                    global_y: args.req_parse(ctx, "global_y", 1, "f64")?,
                    z: args.req_parse(ctx, "z", 2, "f64")?,
                })
            },
        },
        CommandSpec {
            name: "request_avatar_properties",
            usage: "<avatar_id>",
            build: |args, ctx| {
                Ok(Command::RequestAvatarProperties(args.req_agent(
                    ctx,
                    "avatar_id",
                    0,
                )?))
            },
        },
        CommandSpec {
            name: "request_avatar_picks",
            usage: "<avatar_id>",
            build: |args, ctx| {
                Ok(Command::RequestAvatarPicks(args.req_agent(
                    ctx,
                    "avatar_id",
                    0,
                )?))
            },
        },
        CommandSpec {
            name: "request_avatar_notes",
            usage: "<avatar_id>",
            build: |args, ctx| {
                Ok(Command::RequestAvatarNotes(args.req_agent(
                    ctx,
                    "avatar_id",
                    0,
                )?))
            },
        },
        CommandSpec {
            name: "request_avatar_classifieds",
            usage: "<avatar_id>",
            build: |args, ctx| {
                Ok(Command::RequestAvatarClassifieds(args.req_agent(
                    ctx,
                    "avatar_id",
                    0,
                )?))
            },
        },
        CommandSpec {
            name: "request_pick_info",
            usage: "<creator_id> <pick_id>",
            build: |args, ctx| {
                Ok(Command::RequestPickInfo {
                    creator_id: AgentKey::from(args.req_uuid(ctx, "creator_id", 0)?),
                    pick_id: PickKey::from(args.req_uuid(ctx, "pick_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "request_classified_info",
            usage: "<classified_id>",
            build: |args, ctx| {
                Ok(Command::RequestClassifiedInfo(ClassifiedKey::from(
                    args.req_uuid(ctx, "classified_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "update_profile",
            usage: "[image_id=] [about_text=] [profile_url=] …",
            build: |args, ctx| Ok(Command::UpdateProfile(build_profile_update(args, ctx)?)),
        },
        CommandSpec {
            name: "update_interests",
            usage: "[want_to_mask=] [want_to_text=] …",
            build: |args, ctx| Ok(Command::UpdateInterests(build_interests_update(args, ctx)?)),
        },
        CommandSpec {
            name: "update_avatar_notes",
            usage: "<target_id> <notes>",
            build: |args, ctx| {
                Ok(Command::UpdateAvatarNotes {
                    target_id: args.req_agent(ctx, "target_id", 0)?,
                    notes: args.req_str(ctx, "notes", 1)?,
                })
            },
        },
        CommandSpec {
            name: "update_pick",
            usage: "[pick_id=] [name=] [pos_global=<x,y,z>] …",
            build: |args, ctx| Ok(Command::UpdatePick(build_pick_update(args, ctx)?)),
        },
        CommandSpec {
            name: "delete_pick",
            usage: "<pick_id>",
            build: |args, ctx| {
                Ok(Command::DeletePick(PickKey::from(
                    args.req_uuid(ctx, "pick_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "god_delete_pick",
            usage: "<pick_id> <query_id>",
            build: |args, ctx| {
                Ok(Command::GodDeletePick {
                    pick_id: PickKey::from(args.req_uuid(ctx, "pick_id", 0)?),
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "update_classified",
            usage: "[classified_id=] [name=] …",
            build: |args, ctx| {
                Ok(Command::UpdateClassified(build_classified_update(
                    args, ctx,
                )?))
            },
        },
        CommandSpec {
            name: "delete_classified",
            usage: "<classified_id>",
            build: |args, ctx| {
                Ok(Command::DeleteClassified(ClassifiedKey::from(
                    args.req_uuid(ctx, "classified_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_classified_click_stats",
            usage: "<classified_id>",
            build: |args, ctx| {
                Ok(Command::RequestClassifiedClickStats(ClassifiedKey::from(
                    args.req_uuid(ctx, "classified_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_land_products",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestLandProducts),
        },
        CommandSpec {
            name: "upload_profile_image",
            usage: "<image: sl|fl> <j2c>",
            build: |args, ctx| {
                let image = match args.req_str(ctx, "image", 0)?.as_str() {
                    "sl" => ProfileImage::SecondLife,
                    "fl" => ProfileImage::FirstLife,
                    other => {
                        return Err(ReplError::InvalidArg {
                            field: "image".to_owned(),
                            value: other.to_owned(),
                            expected: "sl or fl".to_owned(),
                        });
                    }
                };
                Ok(Command::UploadProfileImage {
                    image,
                    j2c: args.bytes_or_empty(ctx, "j2c", 1)?,
                })
            },
        },
        CommandSpec {
            name: "set_display_name",
            usage: "<old> <new>",
            build: |args, ctx| {
                Ok(Command::SetDisplayName {
                    old: args.req_str(ctx, "old", 0)?,
                    new: args.req_str(ctx, "new", 1)?,
                })
            },
        },
        CommandSpec {
            name: "god_delete_classified",
            usage: "<classified_id> <query_id>",
            build: |args, ctx| {
                Ok(Command::GodDeleteClassified {
                    classified_id: ClassifiedKey::from(args.req_uuid(ctx, "classified_id", 0)?),
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "request_folder_contents",
            usage: "<folder_id>",
            build: |args, ctx| {
                Ok(Command::RequestFolderContents(InventoryFolderKey::from(
                    args.req_uuid(ctx, "folder_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "fetch_inventory_folders",
            usage: "<folder_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::FetchInventoryFolders(
                    args.vec_uuid(ctx, "folder_ids", 0)?
                        .into_iter()
                        .map(InventoryFolderKey::from)
                        .collect(),
                ))
            },
        },
        CommandSpec {
            name: "fetch_inventory_items",
            usage: "<item_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::FetchInventoryItems(
                    args.vec_uuid(ctx, "item_ids", 0)?
                        .into_iter()
                        .map(InventoryKey::from)
                        .collect(),
                ))
            },
        },
        CommandSpec {
            name: "query_inventory_folder",
            usage: "<folder_id> [limit]",
            // The `before` page cursor is opaque (the runtime mints it on a reply),
            // so the REPL always requests the first page; `limit` defaults to 50.
            build: |args, ctx| {
                Ok(Command::QueryInventoryFolder {
                    folder: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    before: None,
                    limit: args.parse_or(ctx, "limit", 1, "usize", 50)?,
                })
            },
        },
        CommandSpec {
            name: "query_inventory_roots",
            usage: "",
            build: |_args, _ctx| Ok(Command::QueryInventoryRoots),
        },
        CommandSpec {
            name: "query_inventory_folders",
            usage: "",
            build: |_args, _ctx| Ok(Command::QueryInventoryFolders),
        },
        CommandSpec {
            name: "create_inventory_folder",
            usage: "<folder_id> <parent_id> <folder_type> <name>",
            build: |args, ctx| {
                Ok(Command::CreateInventoryFolder {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    parent_id: InventoryFolderKey::from(args.req_uuid(ctx, "parent_id", 1)?),
                    folder_type: enum_arg_or(
                        args,
                        ctx,
                        "folder_type",
                        2,
                        parse_folder_type,
                        FolderType::None,
                    )?,
                    name: args.req_str(ctx, "name", 3)?,
                })
            },
        },
        CommandSpec {
            name: "update_inventory_folder",
            usage: "<folder_id> <parent_id> <folder_type> <name>",
            build: |args, ctx| {
                Ok(Command::UpdateInventoryFolder {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    parent_id: InventoryFolderKey::from(args.req_uuid(ctx, "parent_id", 1)?),
                    folder_type: enum_arg_or(
                        args,
                        ctx,
                        "folder_type",
                        2,
                        parse_folder_type,
                        FolderType::None,
                    )?,
                    name: args.req_str(ctx, "name", 3)?,
                })
            },
        },
        CommandSpec {
            name: "move_inventory_folder",
            usage: "<folder_id> <parent_id>",
            build: |args, ctx| {
                Ok(Command::MoveInventoryFolder {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    parent_id: InventoryFolderKey::from(args.req_uuid(ctx, "parent_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "remove_inventory_folders",
            usage: "<folder_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RemoveInventoryFolders(
                    args.vec_uuid(ctx, "folder_ids", 0)?
                        .into_iter()
                        .map(InventoryFolderKey::from)
                        .collect(),
                ))
            },
        },
        CommandSpec {
            name: "create_inventory_item",
            usage: "[folder_id=] [name=] [asset_type=] …",
            build: |args, ctx| {
                Ok(Command::CreateInventoryItem(build_new_inventory_item(
                    args, ctx,
                )?))
            },
        },
        CommandSpec {
            name: "link_inventory_item",
            usage: "<folder_id> <linked_id> [link_type=] [inv_type=] [name=] [folder_link=] [description=]",
            build: |args, ctx| {
                Ok(Command::LinkInventoryItem(build_new_inventory_link(
                    args, ctx,
                )?))
            },
        },
        CommandSpec {
            name: "update_inventory_item",
            usage: "item_id=<id> [transaction_id=] [name=] …",
            build: |args, ctx| {
                Ok(Command::UpdateInventoryItem {
                    item: Box::new(build_inventory_item(args, ctx)?),
                    transaction_id: TransactionId::from(args.uuid_or_nil(
                        ctx,
                        "transaction_id",
                        100,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "move_inventory_item",
            usage: "<item_id> <folder_id> [new_name]",
            build: |args, ctx| {
                Ok(Command::MoveInventoryItem {
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 1)?),
                    new_name: args.str_or(ctx, "new_name", 2, "")?,
                })
            },
        },
        CommandSpec {
            name: "copy_inventory_item",
            usage: "<old_agent_id> <old_item_id> <new_folder_id> <new_name>",
            build: |args, ctx| {
                Ok(Command::CopyInventoryItem {
                    old_agent_id: AgentKey::from(args.req_uuid(ctx, "old_agent_id", 0)?),
                    old_item_id: InventoryKey::from(args.req_uuid(ctx, "old_item_id", 1)?),
                    new_folder_id: InventoryFolderKey::from(args.req_uuid(
                        ctx,
                        "new_folder_id",
                        2,
                    )?),
                    new_name: args.req_str(ctx, "new_name", 3)?,
                })
            },
        },
        CommandSpec {
            name: "remove_inventory_items",
            usage: "<item_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RemoveInventoryItems(
                    args.vec_uuid(ctx, "item_ids", 0)?
                        .into_iter()
                        .map(InventoryKey::from)
                        .collect(),
                ))
            },
        },
        CommandSpec {
            name: "change_inventory_item_flags",
            usage: "<item_id> <flags-u32>",
            build: |args, ctx| {
                Ok(Command::ChangeInventoryItemFlags {
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    flags: args.req_parse(ctx, "flags", 1, "u32")?,
                })
            },
        },
        CommandSpec {
            name: "purge_inventory_descendents",
            usage: "<folder_id>",
            build: |args, ctx| {
                Ok(Command::PurgeInventoryDescendents(
                    InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                ))
            },
        },
        CommandSpec {
            name: "remove_inventory_objects",
            usage: "folder_ids=<…> item_ids=<…>",
            build: |args, ctx| {
                Ok(Command::RemoveInventoryObjects {
                    folder_ids: args
                        .vec_uuid(ctx, "folder_ids", 0)?
                        .into_iter()
                        .map(InventoryFolderKey::from)
                        .collect(),
                    item_ids: args
                        .vec_uuid(ctx, "item_ids", 1)?
                        .into_iter()
                        .map(InventoryKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "create_inventory_category",
            usage: "<parent_id> <folder_type> <name>",
            build: |args, ctx| {
                Ok(Command::CreateInventoryCategory {
                    parent_id: InventoryFolderKey::from(args.req_uuid(ctx, "parent_id", 0)?),
                    folder_type: args.parse_or(ctx, "folder_type", 1, "i32", -1)?,
                    name: args.req_str(ctx, "name", 2)?,
                })
            },
        },
        CommandSpec {
            name: "ais3_create_folder",
            usage: "<parent_id> <folder_type> <name>",
            build: |args, ctx| {
                Ok(Command::Ais3CreateFolder {
                    parent_id: InventoryFolderKey::from(args.req_uuid(ctx, "parent_id", 0)?),
                    folder_type: args.parse_or(ctx, "folder_type", 1, "i32", -1)?,
                    name: args.req_str(ctx, "name", 2)?,
                })
            },
        },
        CommandSpec {
            name: "ais3_rename_folder",
            usage: "<folder_id> <name>",
            build: |args, ctx| {
                Ok(Command::Ais3RenameFolder {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    name: args.req_str(ctx, "name", 1)?,
                })
            },
        },
        // No `ais3_move_folder` / `ais3_move_item`: Second Life's AIS3 refuses
        // a move (`PATCH` of `parent_id`, and `MOVE`), so they moved nothing;
        // `move_inventory_folder` / `move_inventory_item` send the UDP move
        // the reference uses (`book/src/gridspec/inventory.md` § Fetching).
        CommandSpec {
            name: "ais3_remove_folder",
            usage: "<folder_id>",
            build: |args, ctx| {
                Ok(Command::Ais3RemoveFolder(InventoryFolderKey::from(
                    args.req_uuid(ctx, "folder_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "ais3_purge_folder",
            usage: "<folder_id>",
            build: |args, ctx| {
                Ok(Command::Ais3PurgeFolder(InventoryFolderKey::from(
                    args.req_uuid(ctx, "folder_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "ais3_fetch_folder_children",
            usage: "<folder_id> <depth>",
            build: |args, ctx| {
                Ok(Command::Ais3FetchFolderChildren {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    depth: args.parse_or(ctx, "depth", 1, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "ais3_update_item",
            usage: "<item_id> <name> <description>",
            build: |args, ctx| {
                Ok(Command::Ais3UpdateItem {
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    name: args.req_str(ctx, "name", 1)?,
                    description: args.str_or(ctx, "description", 2, "")?,
                })
            },
        },
        CommandSpec {
            name: "ais3_remove_item",
            usage: "<item_id>",
            build: |args, ctx| {
                Ok(Command::Ais3RemoveItem(InventoryKey::from(
                    args.req_uuid(ctx, "item_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "ais3_fetch_item",
            usage: "<item_id>",
            build: |args, ctx| {
                Ok(Command::Ais3FetchItem(InventoryKey::from(
                    args.req_uuid(ctx, "item_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "ais3_copy_library_folder",
            usage: "<source> <destination>",
            build: |args, ctx| {
                Ok(Command::Ais3CopyLibraryFolder {
                    source: InventoryFolderKey::from(args.req_uuid(ctx, "source", 0)?),
                    destination: InventoryFolderKey::from(args.req_uuid(ctx, "destination", 1)?),
                })
            },
        },
        CommandSpec {
            name: "grant_user_rights",
            usage: "<target> <rights-i32>",
            build: |args, ctx| {
                Ok(Command::GrantUserRights {
                    target: FriendKey::from(args.req_uuid(ctx, "target", 0)?),
                    rights: FriendRights(args.req_parse(ctx, "rights", 1, "i32")?),
                })
            },
        },
        CommandSpec {
            name: "offer_friendship",
            usage: "<to_agent_id> [message]",
            build: |args, ctx| {
                Ok(Command::OfferFriendship {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    message: args.str_or(ctx, "message", 1, "")?,
                })
            },
        },
        CommandSpec {
            name: "terminate_friendship",
            usage: "<agent_id>",
            build: |args, ctx| {
                Ok(Command::TerminateFriendship(FriendKey::from(
                    args.req_uuid(ctx, "agent_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "accept_friendship",
            usage: "<transaction_id> <friend_id> <calling_card_folder> [use_offline_cap=false]",
            build: |args, ctx| {
                Ok(Command::AcceptFriendship {
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 0)?),
                    friend_id: FriendKey::from(args.req_uuid(ctx, "friend_id", 1)?),
                    calling_card_folder: InventoryFolderKey::from(args.req_uuid(
                        ctx,
                        "calling_card_folder",
                        2,
                    )?),
                    use_offline_cap: args.bool_or(ctx, "use_offline_cap", 3, false)?,
                })
            },
        },
        CommandSpec {
            name: "decline_friendship",
            usage: "<transaction_id> <friend_id> [use_offline_cap=false]",
            build: |args, ctx| {
                Ok(Command::DeclineFriendship {
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 0)?),
                    friend_id: FriendKey::from(args.req_uuid(ctx, "friend_id", 1)?),
                    use_offline_cap: args.bool_or(ctx, "use_offline_cap", 2, false)?,
                })
            },
        },
        CommandSpec {
            name: "offer_calling_card",
            usage: "<to_agent_id> <transaction_id>",
            build: |args, ctx| {
                Ok(Command::OfferCallingCard {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "accept_calling_card",
            usage: "<transaction_id> <calling_card_folder>",
            build: |args, ctx| {
                Ok(Command::AcceptCallingCard {
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 0)?),
                    calling_card_folder: InventoryFolderKey::from(args.req_uuid(
                        ctx,
                        "calling_card_folder",
                        1,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "decline_calling_card",
            usage: "<transaction_id>",
            build: |args, ctx| {
                Ok(Command::DeclineCallingCard(TransactionId::from(
                    args.req_uuid(ctx, "transaction_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "activate_group",
            usage: "[group_id]",
            build: |args, ctx| {
                Ok(Command::ActivateGroup(
                    args.opt_uuid(ctx, "group_id", 0)?.map(GroupKey::from),
                ))
            },
        },
        CommandSpec {
            name: "request_group_members",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupMembers(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "fetch_group_members",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::FetchGroupMembers(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_group_roles",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupRoles(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_group_role_members",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupRoleMembers(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_group_titles",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupTitles(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_group_profile",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupProfile(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_group_notices",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupNotices(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "request_group_notice",
            usage: "<notice_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupNotice(GroupNoticeKey::from(
                    args.req_uuid(ctx, "notice_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "create_group",
            usage: "name=<name> [charter=] [open_enrollment=] …",
            build: |args, ctx| Ok(Command::CreateGroup(build_create_group_params(args, ctx)?)),
        },
        CommandSpec {
            name: "update_group_info",
            usage: "group_id=<id> [charter=] [show_in_list=] [membership_fee=] …",
            build: |args, ctx| {
                Ok(Command::UpdateGroupInfo(build_update_group_info_params(
                    args, ctx,
                )?))
            },
        },
        CommandSpec {
            name: "update_group_title",
            usage: "<group_id> <title_role_id>",
            build: |args, ctx| {
                Ok(Command::UpdateGroupTitle {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    title_role_id: GroupRoleKey::from(args.req_uuid(ctx, "title_role_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "join_group",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::JoinGroup(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "leave_group",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::LeaveGroup(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "invite_to_group",
            usage: "<group_id> <invitees: invitee:role,…>",
            build: |args, ctx| {
                let mut invitees = Vec::new();
                for record in args.vec_records(ctx, "invitees", 1)? {
                    let invitee =
                        args::literal_uuid("invitees", record_field("invitees", &record, 0)?)?;
                    let role = match record.get(1) {
                        Some(value) => args::literal_uuid("invitees", value)?,
                        None => Uuid::nil(),
                    };
                    invitees.push((AgentKey::from(invitee), GroupRoleKey::from(role)));
                }
                Ok(Command::InviteToGroup {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    invitees,
                })
            },
        },
        CommandSpec {
            name: "accept_group_invitation",
            usage: "<group_id> <transaction_id> [use_offline_cap=false]",
            build: |args, ctx| {
                Ok(Command::AcceptGroupInvitation {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 1)?),
                    use_offline_cap: args.bool_or(ctx, "use_offline_cap", 2, false)?,
                })
            },
        },
        CommandSpec {
            name: "decline_group_invitation",
            usage: "<group_id> <transaction_id> [use_offline_cap=false]",
            build: |args, ctx| {
                Ok(Command::DeclineGroupInvitation {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 1)?),
                    use_offline_cap: args.bool_or(ctx, "use_offline_cap", 2, false)?,
                })
            },
        },
        CommandSpec {
            name: "set_group_accept_notices",
            usage: "<group_id> <accept_notices> <list_in_profile>",
            build: |args, ctx| {
                Ok(Command::SetGroupAcceptNotices {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    accept_notices: args.req_bool(ctx, "accept_notices", 1)?,
                    list_in_profile: args.bool_or(ctx, "list_in_profile", 2, true)?,
                })
            },
        },
        CommandSpec {
            name: "set_group_contribution",
            usage: "<group_id> <contribution>",
            build: |args, ctx| {
                Ok(Command::SetGroupContribution {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    contribution: args.req_parse(ctx, "contribution", 1, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "start_group_session",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::StartGroupSession(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "send_group_message",
            usage: "<group_id> <message>",
            build: |args, ctx| {
                Ok(Command::SendGroupMessage {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    message: args.req_str(ctx, "message", 1)?,
                })
            },
        },
        CommandSpec {
            name: "leave_group_session",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::LeaveGroupSession(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "update_group_roles",
            usage: "<group_id> [role_id=] [name=] [description=] [title=] [powers=] \
                    [update_type=]",
            build: |args, ctx| {
                let update_type = match args.opt_str(ctx, "update_type", 100)? {
                    Some(value) => parse_group_role_update_type("update_type", &value)?,
                    None => sl_proto::GroupRoleUpdateType::UpdateAll,
                };
                let role = GroupRoleEdit {
                    role_id: {
                        let raw = args.uuid_or_nil(ctx, "role_id", 1)?;
                        (!raw.is_nil()).then(|| GroupRoleKey::from(raw))
                    },
                    name: args.str_or(ctx, "name", 2, "")?,
                    description: args.str_or(ctx, "description", 3, "")?,
                    title: args.str_or(ctx, "title", 4, "")?,
                    powers: args.parse_or(ctx, "powers", 5, "u64", 0)?,
                    update_type,
                };
                Ok(Command::UpdateGroupRoles {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    roles: vec![role],
                })
            },
        },
        CommandSpec {
            name: "change_group_role_members",
            usage: "<group_id> <changes: role:member:add|remove,…>",
            build: |args, ctx| {
                let mut changes = Vec::new();
                for record in args.vec_records(ctx, "changes", 1)? {
                    changes.push(GroupRoleMemberChange {
                        role_id: {
                            let raw = args::literal_uuid(
                                "changes",
                                record_field("changes", &record, 0)?,
                            )?;
                            (!raw.is_nil()).then(|| GroupRoleKey::from(raw))
                        },
                        member_id: AgentKey::from(args::literal_uuid(
                            "changes",
                            record_field("changes", &record, 1)?,
                        )?),
                        change: parse_group_role_change(
                            "changes",
                            record_field("changes", &record, 2)?,
                        )?,
                    });
                }
                Ok(Command::ChangeGroupRoleMembers {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    changes,
                })
            },
        },
        CommandSpec {
            name: "eject_group_members",
            usage: "<group_id> <member_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::EjectGroupMembers {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    member_ids: args
                        .vec_uuid(ctx, "member_ids", 1)?
                        .into_iter()
                        .map(AgentKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "request_group_bans",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupBans(GroupKey::from(
                    args.req_uuid(ctx, "group_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "ban_group_members",
            usage: "<group_id> <agent_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::BanGroupMembers {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    agent_ids: args
                        .vec_uuid(ctx, "agent_ids", 1)?
                        .into_iter()
                        .map(AgentKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "unban_group_members",
            usage: "<group_id> <agent_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::UnbanGroupMembers {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    agent_ids: args
                        .vec_uuid(ctx, "agent_ids", 1)?
                        .into_iter()
                        .map(AgentKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "send_group_notice",
            usage: "<group_id> <subject> <message> [attachment_item=] [attachment_owner=]",
            build: |args, ctx| {
                let attachment = match args.opt_str(ctx, "attachment_item", 100)? {
                    Some(item) => Some(GroupNoticeAttachment {
                        item_id: InventoryKey::from(args::literal_uuid("attachment_item", &item)?),
                        owner_id: args.uuid_or_nil(ctx, "attachment_owner", 101)?,
                    }),
                    None => None,
                };
                Ok(Command::SendGroupNotice {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    subject: args.req_str(ctx, "subject", 1)?,
                    message: args.req_str(ctx, "message", 2)?,
                    attachment,
                })
            },
        },
        CommandSpec {
            name: "request_group_account_summary",
            usage: "<group_id> <request_id> <interval_days> <current_interval>",
            build: |args, ctx| {
                Ok(Command::RequestGroupAccountSummary {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    request_id: GroupRequestId::from(args.req_uuid(ctx, "request_id", 1)?),
                    interval_days: args.req_parse(ctx, "interval_days", 2, "i32")?,
                    current_interval: args.req_parse(ctx, "current_interval", 3, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "request_group_account_details",
            usage: "<group_id> <request_id> <interval_days> <current_interval>",
            build: |args, ctx| {
                Ok(Command::RequestGroupAccountDetails {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    request_id: GroupRequestId::from(args.req_uuid(ctx, "request_id", 1)?),
                    interval_days: args.req_parse(ctx, "interval_days", 2, "i32")?,
                    current_interval: args.req_parse(ctx, "current_interval", 3, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "request_group_account_transactions",
            usage: "<group_id> <request_id> <interval_days> <current_interval>",
            build: |args, ctx| {
                Ok(Command::RequestGroupAccountTransactions {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    request_id: GroupRequestId::from(args.req_uuid(ctx, "request_id", 1)?),
                    interval_days: args.req_parse(ctx, "interval_days", 2, "i32")?,
                    current_interval: args.req_parse(ctx, "current_interval", 3, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "request_group_active_proposals",
            usage: "<group_id> <transaction_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupActiveProposals {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "request_group_vote_history",
            usage: "<group_id> <transaction_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupVoteHistory {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "start_group_proposal",
            usage: "<group_id> <quorum> <majority> <duration> <proposal_text>",
            build: |args, ctx| {
                Ok(Command::StartGroupProposal {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                    quorum: args.req_parse(ctx, "quorum", 1, "i32")?,
                    majority: args.req_parse(ctx, "majority", 2, "f32")?,
                    duration: args.req_parse(ctx, "duration", 3, "i32")?,
                    proposal_text: args.req_str(ctx, "proposal_text", 4)?,
                })
            },
        },
        CommandSpec {
            name: "group_proposal_ballot",
            usage: "<proposal_id> <group_id> <vote_cast>",
            build: |args, ctx| {
                Ok(Command::GroupProposalBallot {
                    proposal_id: ProposalVoteId::from(args.req_uuid(ctx, "proposal_id", 0)?),
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 1)?),
                    vote_cast: args.req_str(ctx, "vote_cast", 2)?,
                })
            },
        },
        CommandSpec {
            name: "reply_script_dialog",
            usage: "<object_id> <chat_channel> <button_index> <button_label>",
            build: |args, ctx| {
                Ok(Command::ReplyScriptDialog {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    chat_channel: ChatChannel(args.req_parse(ctx, "chat_channel", 1, "i32")?),
                    button_index: args.req_parse(ctx, "button_index", 2, "i32")?,
                    button_label: args.req_str(ctx, "button_label", 3)?,
                })
            },
        },
        CommandSpec {
            name: "answer_script_permissions",
            usage: "<task_id> <item_id> <permissions-i32> [experience_id]",
            build: |args, ctx| {
                Ok(Command::AnswerScriptPermissions {
                    task_id: args.req_object(ctx, "task_id", 0)?,
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                    permissions: ScriptPermissions(args.parse_or(
                        ctx,
                        "permissions",
                        2,
                        "i32",
                        0,
                    )?),
                    experience_id: args.opt_experience(ctx, "experience_id", 3)?,
                })
            },
        },
        CommandSpec {
            name: "request_mute_list",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestMuteList),
        },
        CommandSpec {
            name: "mute",
            usage: "<id> <name> [mute_type=agent] [flags=0]",
            build: |args, ctx| {
                let mute_type = match args.opt_str(ctx, "mute_type", 2)? {
                    Some(value) => parse_mute_type("mute_type", &value)?,
                    None => MuteType::Agent,
                };
                Ok(Command::Mute {
                    id: args.uuid_or_nil(ctx, "id", 0)?,
                    name: args.str_or(ctx, "name", 1, "")?,
                    mute_type,
                    flags: MuteFlags(args.parse_or(ctx, "flags", 3, "u32", 0)?),
                })
            },
        },
        CommandSpec {
            name: "unmute",
            usage: "<id> <name>",
            build: |args, ctx| {
                Ok(Command::Unmute {
                    id: args.uuid_or_nil(ctx, "id", 0)?,
                    name: args.str_or(ctx, "name", 1, "")?,
                })
            },
        },
        CommandSpec {
            name: "teleport",
            usage: "<region_handle> <position-vec> <look_at-vec>",
            build: |args, ctx| {
                Ok(Command::Teleport {
                    region_handle: RegionHandle(args.req_parse(ctx, "region_handle", 0, "u64")?),
                    position: RegionCoordinates::from(args.req_vector(ctx, "position", 1)?),
                    look_at: args.opt_vector(ctx, "look_at", 2)?.unwrap_or(Vector {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    }),
                })
            },
        },
        CommandSpec {
            name: "teleport_via_landmark",
            usage: "[landmark=<asset-id>]  (omit for home)",
            build: |args, ctx| {
                Ok(Command::TeleportViaLandmark {
                    landmark: args
                        .opt_parse::<Uuid>(ctx, "landmark", 0, "uuid")?
                        .map(AssetKey::from),
                })
            },
        },
        CommandSpec {
            name: "cancel_teleport",
            usage: "",
            build: |_args, _ctx| Ok(Command::CancelTeleport),
        },
        CommandSpec {
            name: "set_start_location",
            usage: "<slot:last|home|direct|parcel|telehub|url> <position-vec> <look_at-vec>",
            build: |args, ctx| {
                Ok(Command::SetStartLocation {
                    slot: enum_arg(args, ctx, "slot", 0, parse_start_location_slot)?,
                    position: RegionCoordinates::from(args.req_vector(ctx, "position", 1)?),
                    look_at: args.req_vector(ctx, "look_at", 2)?,
                })
            },
        },
        CommandSpec {
            name: "request_agent_data_update",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestAgentDataUpdate),
        },
        CommandSpec {
            name: "quit_copy",
            usage: "",
            build: |_args, _ctx| Ok(Command::QuitCopy),
        },
        CommandSpec {
            name: "set_velocity_interpolation",
            usage: "<enabled>",
            build: |args, ctx| {
                Ok(Command::SetVelocityInterpolation {
                    enabled: args.req_bool(ctx, "enabled", 0)?,
                })
            },
        },
        CommandSpec {
            name: "request_user_info",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestUserInfo),
        },
        CommandSpec {
            name: "set_diagnostics",
            usage: "<enabled>",
            build: |args, ctx| Ok(Command::SetDiagnostics(args.req_bool(ctx, "enabled", 0)?)),
        },
        CommandSpec {
            name: "probe_circuits",
            usage: "<level> (off|observe|withhold_acks|silent)",
            build: |args, ctx| {
                let level = args.req_str(ctx, "level", 0)?;
                let probe = match level.as_str() {
                    "off" => CircuitProbe::Off,
                    "observe" => CircuitProbe::Observe,
                    "withhold_acks" => CircuitProbe::WithholdAcks,
                    "silent" => CircuitProbe::Silent,
                    _ => {
                        return Err(ReplError::InvalidArg {
                            field: "level".to_owned(),
                            value: level,
                            expected: "off, observe, withhold_acks or silent".to_owned(),
                        });
                    }
                };
                Ok(Command::ProbeCircuits(probe))
            },
        },
        CommandSpec {
            name: "set_chat_log_config",
            usage: "[enabled=nearby,im,group,conference] [legacy_im_names=] [date_suffix=] \
                    [timestamp=none|time|datetime] [clock=24|12] [seconds=] [recall_window=] \
                    [conversation_log=] [conversation_log_retention_days=] \
                    [swallow_rlv_commands=] [obey_temp_attachments=]",
            build: |args, ctx| {
                Ok(Command::SetChatLogConfig(Box::new(build_chat_log_config(
                    args, ctx,
                )?)))
            },
        },
        CommandSpec {
            name: "update_user_info",
            usage: "<im_via_email:bool> <directory_visibility:default|hidden>",
            build: |args, ctx| {
                Ok(Command::UpdateUserInfo {
                    im_via_email: args.req_bool(ctx, "im_via_email", 0)?,
                    directory_visibility: enum_arg(
                        args,
                        ctx,
                        "directory_visibility",
                        1,
                        parse_directory_visibility,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "trigger_sound",
            usage: "<sound:asset-id> <gain:f32> <region_handle:u64> <position-vec>",
            build: |args, ctx| {
                Ok(Command::TriggerSound {
                    sound: AssetKey::from(args.req_uuid(ctx, "sound", 0)?),
                    gain: args.req_parse(ctx, "gain", 1, "f32")?,
                    region_handle: RegionHandle(args.req_parse(ctx, "region_handle", 2, "u64")?),
                    position: RegionCoordinates::from(args.req_vector(ctx, "position", 3)?),
                })
            },
        },
        CommandSpec {
            name: "request_godlike_powers",
            usage: "<godlike:bool>",
            build: |args, ctx| {
                Ok(Command::RequestGodlikePowers {
                    godlike: args.req_bool(ctx, "godlike", 0)?,
                })
            },
        },
        CommandSpec {
            name: "eject_user",
            usage: "<target> [ban:bool=false] [region-u64]",
            build: |args, ctx| {
                let action = if args.bool_or(ctx, "ban", 1, false)? {
                    EjectAction::EjectAndBan
                } else {
                    EjectAction::Eject
                };
                Ok(Command::EjectUser {
                    target: args.req_agent(ctx, "target", 0)?,
                    action,
                    region: args.opt_region(ctx, "region", 2)?,
                })
            },
        },
        CommandSpec {
            name: "freeze_user",
            usage: "<target> [unfreeze:bool=false] [region-u64]",
            build: |args, ctx| {
                let action = if args.bool_or(ctx, "unfreeze", 1, false)? {
                    FreezeAction::Unfreeze
                } else {
                    FreezeAction::Freeze
                };
                Ok(Command::FreezeUser {
                    target: args.req_agent(ctx, "target", 0)?,
                    action,
                    region: args.opt_region(ctx, "region", 2)?,
                })
            },
        },
        CommandSpec {
            name: "sim_wide_deletes",
            usage: "<owner> [others_land_only:bool=false] [always_return_objects:bool=false] \
                    [scripted_only:bool=false]",
            build: |args, ctx| {
                Ok(Command::SimWideDeletes {
                    owner: args.req_agent(ctx, "owner", 0)?,
                    flags: SimWideDeleteFlags {
                        others_land_only: args.bool_or(ctx, "others_land_only", 1, false)?,
                        always_return_objects: args.bool_or(
                            ctx,
                            "always_return_objects",
                            2,
                            false,
                        )?,
                        scripted_only: args.bool_or(ctx, "scripted_only", 3, false)?,
                    },
                })
            },
        },
        CommandSpec {
            name: "god_update_region_info",
            usage: "<sim_name> <estate_id:u32> <parent_estate_id:u32> <region_flags:u64> \
                    <billable_factor:f32> <price_per_meter:i32> <redirect_grid_x:u32> \
                    <redirect_grid_y:u32>",
            build: |args, ctx| {
                let sim_name_raw = args.req_str(ctx, "sim_name", 0)?;
                let sim_name = RegionName::try_new(&sim_name_raw)
                    .map_err(|_invalid| invalid("sim_name", &sim_name_raw, "region name"))?;
                Ok(Command::GodUpdateRegionInfo {
                    update: GodRegionUpdate {
                        sim_name,
                        estate_id: args.req_parse(ctx, "estate_id", 1, "u32")?,
                        parent_estate_id: args.req_parse(ctx, "parent_estate_id", 2, "u32")?,
                        region_flags: RegionFlags::from_bits(args.req_parse(
                            ctx,
                            "region_flags",
                            3,
                            "u64",
                        )?),
                        billable_factor: args.req_parse(ctx, "billable_factor", 4, "f32")?,
                        price_per_meter: args.req_parse(ctx, "price_per_meter", 5, "i32")?,
                        redirect_grid_x: args.req_parse(ctx, "redirect_grid_x", 6, "i32")?,
                        redirect_grid_y: args.req_parse(ctx, "redirect_grid_y", 7, "i32")?,
                    },
                })
            },
        },
        CommandSpec {
            name: "parcel_god_force_owner",
            usage: "<local_id> <owner>",
            build: |args, ctx| {
                Ok(Command::ParcelGodForceOwner {
                    parcel: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    owner: args.req_owner(ctx, "owner", 1)?,
                })
            },
        },
        CommandSpec {
            name: "parcel_god_mark_as_content",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::ParcelGodMarkAsContent {
                    parcel: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                })
            },
        },
        CommandSpec {
            name: "event_god_delete",
            usage: "<event_id:u32> <query_id> <query_text> <flags-u32> [query_start=0]",
            build: |args, ctx| {
                Ok(Command::EventGodDelete {
                    event: EventId::new(args.req_parse(ctx, "event_id", 0, "u32")?),
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 1)?),
                    query_text: args.req_str(ctx, "query_text", 2)?,
                    flags: DirFindFlags::from_bits(args.req_parse(ctx, "flags", 3, "u32")?),
                    query_start: args.parse_or(ctx, "query_start", 4, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "state_save",
            usage: "[filename=]",
            build: |args, ctx| {
                Ok(Command::StateSave {
                    filename: args.opt_str(ctx, "filename", 0)?.unwrap_or_default(),
                })
            },
        },
        CommandSpec {
            name: "viewer_start_auction",
            usage: "<local_id> [snapshot=]",
            build: |args, ctx| {
                Ok(Command::ViewerStartAuction {
                    parcel: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    snapshot: args.opt_texture(ctx, "snapshot", 1)?,
                })
            },
        },
        CommandSpec {
            name: "request_region_info",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestRegionInfo),
        },
        CommandSpec {
            name: "request_avatar_names",
            usage: "<agent_id> [agent_id...]",
            build: |args, ctx| {
                Ok(Command::RequestAvatarNames(
                    args.req_agent_list(ctx, "agent_id", 0)?,
                ))
            },
        },
        CommandSpec {
            name: "request_group_names",
            usage: "<group_id> [group_id...]",
            build: |args, ctx| {
                Ok(Command::RequestGroupNames(
                    args.req_group_list(ctx, "group_id", 0)?,
                ))
            },
        },
        CommandSpec {
            name: "request_display_names",
            usage: "<agent_id> [agent_id...]",
            build: |args, ctx| {
                Ok(Command::RequestDisplayNames(
                    args.req_agent_list(ctx, "agent_id", 0)?,
                ))
            },
        },
        CommandSpec {
            name: "request_environment",
            usage: "[parcel_id]",
            build: |args, ctx| {
                Ok(Command::RequestEnvironment {
                    parcel_id: args.opt_parse(ctx, "parcel_id", 0, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "set_environment",
            usage: "<day_length> <day_offset> [parcel_id]",
            build: |args, ctx| {
                Ok(Command::SetEnvironment {
                    parcel_id: args.opt_parse(ctx, "parcel_id", 2, "i32")?,
                    track_no: None,
                    update: Box::new(sl_proto::EnvironmentUpdate {
                        day_length: Some(args.req_parse(ctx, "day_length", 0, "i32")?),
                        day_offset: Some(args.req_parse(ctx, "day_offset", 1, "i32")?),
                        ..sl_proto::EnvironmentUpdate::default()
                    }),
                })
            },
        },
        CommandSpec {
            name: "reset_environment",
            usage: "[parcel_id] [track_no]",
            build: |args, ctx| {
                Ok(Command::ResetEnvironment {
                    parcel_id: args.opt_parse(ctx, "parcel_id", 0, "i32")?,
                    track_no: args.opt_parse(ctx, "track_no", 1, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "request_parcel_properties",
            usage: "<west> <south> <east> <north> [sequence_id=0] [snap_selection=false]",
            build: |args, ctx| {
                Ok(Command::RequestParcelProperties {
                    west: args.req_parse(ctx, "west", 0, "f32")?,
                    south: args.req_parse(ctx, "south", 1, "f32")?,
                    east: args.req_parse(ctx, "east", 2, "f32")?,
                    north: args.req_parse(ctx, "north", 3, "f32")?,
                    sequence_id: args.parse_or(ctx, "sequence_id", 4, "i32", 0)?,
                    snap_selection: args.parse_or(ctx, "snap_selection", 5, "bool", false)?,
                })
            },
        },
        CommandSpec {
            name: "request_parcel_properties_by_id",
            usage: "<local_id> [sequence_id=0]",
            build: |args, ctx| {
                Ok(Command::RequestParcelPropertiesById {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    sequence_id: args.parse_or(ctx, "sequence_id", 1, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "set_parcel_other_clean_time",
            usage: "<local_id> <minutes>",
            build: |args, ctx| {
                Ok(Command::SetParcelOtherCleanTime {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    clean_time: std::time::Duration::from_secs(
                        args.req_parse::<u64>(ctx, "minutes", 1, "u64")?
                            .saturating_mul(60),
                    ),
                })
            },
        },
        CommandSpec {
            name: "modify_land",
            usage: "<action> <brush_radius: small|medium|large|metres> <west> <south> <east> \
                    <north> [strength=1.0] [height=0.0] [parcel=]",
            build: |args, ctx| {
                Ok(Command::ModifyLand(LandEdit {
                    action: enum_arg(args, ctx, "action", 0, parse_land_brush_action)?,
                    brush_radius: enum_arg(args, ctx, "brush_radius", 1, parse_land_brush_radius)?,
                    strength: args.parse_or(ctx, "strength", 6, "f32", 1.0)?,
                    height: args.parse_or(ctx, "height", 7, "f32", 0.0)?,
                    parcel: args
                        .opt_parse::<i32>(ctx, "parcel", 8, "i32")?
                        .map(RegionLocalParcelId),
                    area: TerraformArea {
                        west: args.req_parse(ctx, "west", 2, "f32")?,
                        south: args.req_parse(ctx, "south", 3, "f32")?,
                        east: args.req_parse(ctx, "east", 4, "f32")?,
                        north: args.req_parse(ctx, "north", 5, "f32")?,
                    },
                }))
            },
        },
        CommandSpec {
            name: "undo_land",
            usage: "",
            build: |_args, _ctx| Ok(Command::UndoLand),
        },
        CommandSpec {
            name: "update_parcel",
            usage: "local_id=<id> [name=] [sale_price=] …",
            build: |args, ctx| {
                Ok(Command::UpdateParcel(Box::new(build_parcel_update(
                    args, ctx,
                )?)))
            },
        },
        CommandSpec {
            name: "request_parcel_access_list",
            usage: "<local_id> <scope: access|ban>",
            build: |args, ctx| {
                Ok(Command::RequestParcelAccessList {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    scope: enum_arg(args, ctx, "scope", 1, parse_parcel_access_scope)?,
                })
            },
        },
        CommandSpec {
            name: "update_parcel_access_list",
            usage: "<local_id> <scope: access|ban> [entries=<id:time:flags,…>]",
            build: |args, ctx| {
                let mut entries = Vec::new();
                for record in args.vec_records(ctx, "entries", 2)? {
                    entries.push(ParcelAccessEntry {
                        id: args::literal_uuid("entries", record_field("entries", &record, 0)?)?,
                        time: match record.get(1) {
                            Some(value) => args::literal::<i32>("entries", value, "i32")?,
                            None => 0,
                        },
                        flags: ParcelAccessFlags(match record.get(2) {
                            Some(value) => args::literal::<u32>("entries", value, "u32")?,
                            None => 0,
                        }),
                    });
                }
                Ok(Command::UpdateParcelAccessList {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    scope: enum_arg(args, ctx, "scope", 1, parse_parcel_access_scope)?,
                    entries,
                })
            },
        },
        CommandSpec {
            name: "request_parcel_dwell",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::RequestParcelDwell {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                })
            },
        },
        CommandSpec {
            name: "buy_parcel",
            usage: "<local_id> <price> <area> [group_id] [is_group_owned] [remove_contribution]",
            build: |args, ctx| {
                Ok(Command::BuyParcel {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    price: args.req_parse(ctx, "price", 1, "i32")?,
                    area: args.req_parse(ctx, "area", 2, "i32")?,
                    group_id: args.opt_group(ctx, "group_id", 3)?,
                    is_group_owned: args.bool_or(ctx, "is_group_owned", 4, false)?,
                    remove_contribution: args.bool_or(ctx, "remove_contribution", 5, false)?,
                })
            },
        },
        CommandSpec {
            name: "return_parcel_objects",
            usage: "<local_id> <return_type-u32> [owner_ids=] [task_ids=]",
            build: |args, ctx| {
                Ok(Command::ReturnParcelObjects {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    return_type: ParcelReturnType(args.req_parse(ctx, "return_type", 1, "u32")?),
                    owner_ids: args.vec_owner(ctx, "owner_ids", 2)?,
                    task_ids: args.vec_object(ctx, "task_ids", 3)?,
                })
            },
        },
        CommandSpec {
            name: "select_parcel_objects",
            usage: "<local_id> <return_type-u32> [owner_ids=]",
            build: |args, ctx| {
                Ok(Command::SelectParcelObjects {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    return_type: ParcelReturnType(args.req_parse(ctx, "return_type", 1, "u32")?),
                    owner_ids: args.vec_owner(ctx, "owner_ids", 2)?,
                })
            },
        },
        CommandSpec {
            name: "deed_parcel_to_group",
            usage: "<local_id> <group_id>",
            build: |args, ctx| {
                Ok(Command::DeedParcelToGroup {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "reclaim_parcel",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::ReclaimParcel {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                })
            },
        },
        CommandSpec {
            name: "release_parcel",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::ReleaseParcel {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                })
            },
        },
        CommandSpec {
            name: "join_parcels",
            usage: "<west> <south> <east> <north>",
            build: |args, ctx| {
                Ok(Command::JoinParcels {
                    west: args.req_parse(ctx, "west", 0, "f32")?,
                    south: args.req_parse(ctx, "south", 1, "f32")?,
                    east: args.req_parse(ctx, "east", 2, "f32")?,
                    north: args.req_parse(ctx, "north", 3, "f32")?,
                })
            },
        },
        CommandSpec {
            name: "divide_parcel",
            usage: "<west> <south> <east> <north>",
            build: |args, ctx| {
                Ok(Command::DivideParcel {
                    west: args.req_parse(ctx, "west", 0, "f32")?,
                    south: args.req_parse(ctx, "south", 1, "f32")?,
                    east: args.req_parse(ctx, "east", 2, "f32")?,
                    north: args.req_parse(ctx, "north", 3, "f32")?,
                })
            },
        },
        CommandSpec {
            name: "request_parcel_object_owners",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::RequestParcelObjectOwners {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                })
            },
        },
        CommandSpec {
            name: "buy_parcel_pass",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::BuyParcelPass {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                })
            },
        },
        CommandSpec {
            name: "disable_parcel_objects",
            usage: "<local_id> <return_type-u32> [owner_ids=] [task_ids=]",
            build: |args, ctx| {
                Ok(Command::DisableParcelObjects {
                    local_id: scoped_parcel(ctx, args.req_parse(ctx, "local_id", 0, "i32")?)?,
                    return_type: ParcelReturnType(args.req_parse(ctx, "return_type", 1, "u32")?),
                    owner_ids: args.vec_owner(ctx, "owner_ids", 2)?,
                    task_ids: args.vec_object(ctx, "task_ids", 3)?,
                })
            },
        },
        CommandSpec {
            name: "request_parcel_info",
            usage: "<parcel_id>",
            build: |args, ctx| {
                Ok(Command::RequestParcelInfo {
                    parcel_id: ParcelKey::from(args.req_uuid(ctx, "parcel_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "request_remote_parcel_id",
            usage: "<location-x,y,z> [region_id] [region_handle-u64]",
            build: |args, ctx| {
                Ok(Command::RequestRemoteParcelId {
                    location: args.req_vector(ctx, "location", 0)?.into(),
                    region_id: args.uuid_or_nil(ctx, "region_id", 1)?,
                    region_handle: RegionHandle(args.parse_or(
                        ctx,
                        "region_handle",
                        2,
                        "u64",
                        0_u64,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "request_simulator_features",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestSimulatorFeatures),
        },
        CommandSpec {
            name: "request_agent_preferences",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestAgentPreferences),
        },
        CommandSpec {
            name: "set_agent_preferences",
            usage: "[hover_height=] [perm_group=] [perm_everyone=] [perm_next_owner=] \
                    [max_access=PG|M|A] [language=] [language_is_public=]",
            build: |args, ctx| {
                Ok(Command::SetAgentPreferences(Box::new(
                    build_agent_preferences(args, ctx)?,
                )))
            },
        },
        CommandSpec {
            name: "set_maturity_preference",
            usage: "<maturity> (pg|mature|adult)",
            build: |args, ctx| {
                let maturity = args.req_str(ctx, "maturity", 0)?;
                Ok(Command::SetMaturityPreference(parse_maturity(
                    "maturity", &maturity,
                )?))
            },
        },
        CommandSpec {
            name: "set_interest_list_mode",
            usage: "<mode> (default|360)",
            build: |args, ctx| {
                let mode = args.req_str(ctx, "mode", 0)?;
                match mode.as_str() {
                    "default" => Ok(Command::SetInterestListMode(InterestListMode::Default)),
                    "360" => Ok(Command::SetInterestListMode(InterestListMode::Full360)),
                    _other => Err(invalid("mode", &mode, "default or 360")),
                }
            },
        },
        CommandSpec {
            name: "request_object_cost",
            usage: "<object_ids-comma-separated>",
            build: |args, ctx| {
                Ok(Command::RequestObjectCost {
                    object_ids: args.vec_object(ctx, "object_ids", 0)?,
                })
            },
        },
        CommandSpec {
            name: "request_selected_cost",
            usage: "<object_ids-comma-separated> [roots=true]",
            build: |args, ctx| {
                Ok(Command::RequestSelectedCost {
                    object_ids: args.vec_object(ctx, "object_ids", 0)?,
                    roots: args.bool_or(ctx, "roots", 1, true)?,
                })
            },
        },
        CommandSpec {
            name: "request_object_physics_data",
            usage: "<object_ids-comma-separated>",
            build: |args, ctx| {
                Ok(Command::RequestObjectPhysicsData {
                    object_ids: args.vec_object(ctx, "object_ids", 0)?,
                })
            },
        },
        CommandSpec {
            name: "request_attachment_resources",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestAttachmentResources),
        },
        // One avatar's report, or none (clearing it): enough to probe what a
        // region states back.
        CommandSpec {
            name: "set_avatar_render_reports",
            usage: "[agent] [weight] [too_complex]",
            build: |args, ctx| {
                let reports = match args.opt_agent(ctx, "agent", 0)? {
                    Some(agent) => vec![AvatarRenderReport {
                        agent,
                        weight: args.req_parse(ctx, "weight", 1, "u32")?,
                        too_complex: args.bool_or(ctx, "too_complex", 2, false)?,
                    }],
                    None => Vec::new(),
                };
                Ok(Command::SetAvatarRenderReports(reports))
            },
        },
        CommandSpec {
            name: "request_land_resources",
            usage: "<parcel_id>",
            build: |args, ctx| {
                Ok(Command::RequestLandResources {
                    parcel_id: ParcelKey::from(args.req_uuid(ctx, "parcel_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "request_land_stat",
            usage: "[report_type=scripts|colliders] [request_flags-u32] [filter] \
                    [parcel_local_id-i32]",
            build: |args, ctx| {
                Ok(Command::RequestLandStat {
                    report_type: enum_arg_or(
                        args,
                        ctx,
                        "report_type",
                        0,
                        parse_land_stat_report_type,
                        LandStatReportType::TopScripts,
                    )?,
                    request_flags: args.parse_or(ctx, "request_flags", 1, "u32", 0_u32)?,
                    filter: args.opt_str(ctx, "filter", 2)?.unwrap_or_default(),
                    parcel_local_id: scoped_parcel(
                        ctx,
                        args.parse_or(ctx, "parcel_local_id", 3, "i32", 0_i32)?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "request_estate_access_lists",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestEstateAccessLists),
        },
        CommandSpec {
            name: "request_terrain_material_overrides",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestTerrainMaterialOverrides),
        },
        CommandSpec {
            name: "set_terrain_material_overrides",
            usage: "",
            // Clears every slot: an override is a GLTF document no command
            // line spells, and none is what a cleared terrain tab writes.
            build: |_args, _ctx| Ok(Command::SetTerrainMaterialOverrides(Box::default())),
        },
        CommandSpec {
            name: "request_region_schedule",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestRegionSchedule),
        },
        CommandSpec {
            name: "set_region_schedule",
            usage: "[days=SMTWRFA] [daily=false] [time=<seconds after midnight>] [clear=false]",
            build: |args, ctx| {
                let schedule = if args.bool_or(ctx, "clear", 3, false)? {
                    None
                } else {
                    let when = if args.bool_or(ctx, "daily", 1, false)? {
                        RestartWhen::Daily
                    } else {
                        RestartWhen::Weekly(RestartDays::from_letters(
                            &args.opt_str(ctx, "days", 0)?.unwrap_or_default(),
                        ))
                    };
                    Some(RegionSchedule {
                        when,
                        seconds_after_midnight: args.parse_or(ctx, "time", 2, "u32", 0_u32)?,
                    })
                };
                Ok(Command::SetRegionSchedule { schedule })
            },
        },
        CommandSpec {
            name: "request_estate_info",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestEstateInfo),
        },
        CommandSpec {
            name: "update_estate_access",
            usage: "<delta> <target>",
            build: |args, ctx| {
                Ok(Command::UpdateEstateAccess {
                    delta: enum_arg(args, ctx, "delta", 0, parse_estate_access_delta)?,
                    target: args.req_owner(ctx, "target", 1)?,
                })
            },
        },
        CommandSpec {
            name: "ban_from_estate",
            usage: "<scope:this|all|managed> <target> [target...]",
            build: |args, ctx| {
                Ok(Command::BanFromEstate {
                    scope: enum_arg(args, ctx, "scope", 0, parse_estate_access_scope)?,
                    targets: args.req_agent_list(ctx, "target", 1)?,
                })
            },
        },
        CommandSpec {
            name: "kick_estate_user",
            usage: "<target> [region-u64]",
            build: |args, ctx| {
                Ok(Command::KickEstateUser {
                    target: args.req_agent(ctx, "target", 0)?,
                    region: args.opt_region(ctx, "region", 1)?,
                })
            },
        },
        CommandSpec {
            name: "teleport_home_user",
            usage: "<target> [region-u64]",
            build: |args, ctx| {
                Ok(Command::TeleportHomeUser {
                    target: args.req_agent(ctx, "target", 0)?,
                    region: args.opt_region(ctx, "region", 1)?,
                })
            },
        },
        CommandSpec {
            name: "teleport_home_all_users",
            usage: "",
            build: |_args, _ctx| Ok(Command::TeleportHomeAllUsers),
        },
        CommandSpec {
            name: "restart_region",
            usage: "<seconds>",
            build: |args, ctx| {
                Ok(Command::RestartRegion {
                    seconds: args.req_parse(ctx, "seconds", 0, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "send_region_message",
            usage: "<message>",
            build: |args, ctx| {
                Ok(Command::SendRegionMessage {
                    message: args.req_str(ctx, "message", 0)?,
                })
            },
        },
        CommandSpec {
            name: "send_estate_message",
            usage: "<message>",
            build: |args, ctx| {
                Ok(Command::SendEstateMessage {
                    message: args.req_str(ctx, "message", 0)?,
                })
            },
        },
        CommandSpec {
            name: "set_estate_covenant",
            usage: "[covenant]",
            build: |args, ctx| {
                Ok(Command::SetEstateCovenant {
                    covenant: args
                        .opt_uuid(ctx, "covenant", 0)?
                        .filter(|id| !id.is_nil())
                        .map(AssetKey::from),
                })
            },
        },
        CommandSpec {
            name: "set_region_info",
            usage: "[block_fly=] [agent_limit=] [maturity=] …",
            build: |args, ctx| Ok(Command::SetRegionInfo(build_region_info_update(args, ctx)?)),
        },
        CommandSpec {
            name: "set_region_debug",
            usage: "[disable_scripts=false] [disable_collisions=false] [disable_physics=false]",
            build: |args, ctx| {
                Ok(Command::SetRegionDebug(RegionDebugUpdate {
                    disable_scripts: args.bool_or(ctx, "disable_scripts", 0, false)?,
                    disable_collisions: args.bool_or(ctx, "disable_collisions", 1, false)?,
                    disable_physics: args.bool_or(ctx, "disable_physics", 2, false)?,
                }))
            },
        },
        CommandSpec {
            name: "set_region_terrain",
            usage: "[water_height=] [terrain_raise_limit=] [terrain_lower_limit=] \
                    [use_estate_sun=] [fixed_sun=] [sun_hour=] [detail_textures=<id,id,id,id>] \
                    [start_heights=<f,f,f,f>] [height_ranges=<f,f,f,f>]",
            build: |args, ctx| {
                Ok(Command::SetRegionTerrain(build_region_terrain_update(
                    args, ctx,
                )?))
            },
        },
        CommandSpec {
            name: "bake_region_terrain",
            usage: "",
            build: |_args, _ctx| Ok(Command::BakeRegionTerrain),
        },
        CommandSpec {
            name: "set_estate_info",
            usage: "<estate_name> <flags> [sun_hour=0]",
            build: |args, ctx| {
                Ok(Command::SetEstateInfo(EstateInfoUpdate {
                    estate_name: args.req_str(ctx, "estate_name", 0)?,
                    flags: RegionFlags::from_legacy(args.req_parse(ctx, "flags", 1, "u32")?),
                    sun_hour: args.parse_or(ctx, "sun_hour", 2, "f32", 0.0)?,
                }))
            },
        },
        CommandSpec {
            name: "request_region_terrain_download",
            usage: "<viewer_filename>",
            build: |args, ctx| {
                Ok(Command::RequestRegionTerrainDownload {
                    viewer_filename: args.req_str(ctx, "viewer_filename", 0)?,
                })
            },
        },
        CommandSpec {
            name: "request_region_terrain_upload",
            usage: "<viewer_filename> <data-hex>",
            build: |args, ctx| {
                Ok(Command::RequestRegionTerrainUpload {
                    viewer_filename: args.req_str(ctx, "viewer_filename", 0)?,
                    data: args::parse_hex("data", &args.req_str(ctx, "data", 1)?)?,
                })
            },
        },
        CommandSpec {
            name: "request_estate_covenant",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestEstateCovenant),
        },
        CommandSpec {
            name: "request_telehub_info",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestTelehubInfo),
        },
        CommandSpec {
            name: "connect_telehub",
            usage: "<object_local_id>",
            build: |args, ctx| {
                Ok(Command::ConnectTelehub {
                    object_local_id: scoped_object(
                        ctx,
                        args.req_parse(ctx, "object_local_id", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "disconnect_telehub",
            usage: "",
            build: |_args, _ctx| Ok(Command::DisconnectTelehub),
        },
        CommandSpec {
            name: "add_telehub_spawn_point",
            usage: "<object_local_id>",
            build: |args, ctx| {
                Ok(Command::AddTelehubSpawnPoint {
                    object_local_id: scoped_object(
                        ctx,
                        args.req_parse(ctx, "object_local_id", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "remove_telehub_spawn_point",
            usage: "<spawn_index>",
            build: |args, ctx| {
                Ok(Command::RemoveTelehubSpawnPoint {
                    spawn_index: args.req_parse(ctx, "spawn_index", 0, "u32")?,
                })
            },
        },
        CommandSpec {
            name: "god_kick_user",
            usage: "<target|everyone> [action:kick|freeze|unfreeze=kick] [reason]",
            build: |args, ctx| {
                let target = if args.req_str(ctx, "target", 0)? == "everyone" {
                    GodKickTarget::Everyone
                } else {
                    GodKickTarget::Agent(args.req_agent(ctx, "target", 0)?)
                };
                let action = match args.str_or(ctx, "action", 1, "kick")?.as_str() {
                    "kick" => GodKickAction::Kick,
                    "freeze" => GodKickAction::Freeze,
                    "unfreeze" => GodKickAction::Unfreeze,
                    other => {
                        return Err(ReplError::InvalidArg {
                            field: "action".to_owned(),
                            value: other.to_owned(),
                            expected: "kick, freeze or unfreeze".to_owned(),
                        });
                    }
                };
                Ok(Command::GodKickUser {
                    target,
                    action,
                    reason: args.str_or(ctx, "reason", 2, "")?,
                })
            },
        },
        CommandSpec {
            name: "send_godlike_message",
            usage: "<method> [params=a,b,c]",
            build: |args, ctx| {
                Ok(Command::SendGodlikeMessage {
                    method: args.req_str(ctx, "method", 0)?,
                    params: args.vec_parse(ctx, "params", 1, "string")?,
                })
            },
        },
        CommandSpec {
            name: "request_money_balance",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestMoneyBalance),
        },
        CommandSpec {
            name: "request_economy_data",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestEconomyData),
        },
        CommandSpec {
            name: "send_money_transfer",
            usage: "<dest> <amount> [kind=gift] [description] [payee=agent|group|object]",
            build: |args, ctx| {
                let kind = match args.opt_str(ctx, "kind", 2)? {
                    Some(value) => parse_money_tx_type("kind", &value)?,
                    None => MoneyTransactionType::Gift,
                };
                // A payment to an object pays an object unless told otherwise.
                let payee = match args.opt_str(ctx, "payee", 4)? {
                    Some(value) => parse_money_payee("payee", &value)?,
                    None if kind == MoneyTransactionType::PayObject => MoneyPayee::Object,
                    None => MoneyPayee::Agent,
                };
                Ok(Command::SendMoneyTransfer {
                    dest: args.req_uuid(ctx, "dest", 0)?,
                    payee,
                    amount: LindenAmount(args.req_parse(ctx, "amount", 1, "u64")?),
                    kind,
                    description: args.str_or(ctx, "description", 3, "")?,
                })
            },
        },
        CommandSpec {
            name: "set_draw_distance",
            usage: "<metres>",
            build: |args, ctx| {
                Ok(Command::SetDrawDistance(Distance::new(f64::from(
                    args.req_parse::<f32>(ctx, "metres", 0, "f32")?,
                ))))
            },
        },
        CommandSpec {
            name: "set_hide_title",
            usage: "<hide: true|false>",
            build: |args, ctx| Ok(Command::SetHideTitle(args.req_bool(ctx, "hide", 0)?)),
        },
        CommandSpec {
            name: "request_map_blocks",
            usage: "<min_x> <max_x> <min_y> <max_y> [flags]",
            build: |args, ctx| {
                Ok(Command::RequestMapBlocks {
                    min_x: args.req_parse(ctx, "min_x", 0, "u32")?,
                    max_x: args.req_parse(ctx, "max_x", 1, "u32")?,
                    min_y: args.req_parse(ctx, "min_y", 2, "u32")?,
                    max_y: args.req_parse(ctx, "max_y", 3, "u32")?,
                    flags: MapRequestFlags(args.parse_or(
                        ctx,
                        "flags",
                        4,
                        "u32",
                        MapRequestFlags::LAYER,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "request_map_by_name",
            usage: "<name>",
            build: |args, ctx| {
                Ok(Command::RequestMapByName {
                    name: args.req_str(ctx, "name", 0)?,
                })
            },
        },
        CommandSpec {
            name: "request_map_items",
            usage: "<item_type> [region_handle=0]",
            build: |args, ctx| {
                Ok(Command::RequestMapItems {
                    item_type: enum_arg(args, ctx, "item_type", 0, parse_map_item_type)?,
                    region_handle: RegionHandle(args.parse_or(
                        ctx,
                        "region_handle",
                        1,
                        "u64",
                        0_u64,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "request_map_layer",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestMapLayer),
        },
        CommandSpec {
            name: "send_abuse_report",
            usage: "<summary> [abuser_id=nil] [region_name] [category=0] \
                    [report_type=complaint|bug] [object_id=nil] [position=<x,y,z>] \
                    [details=] [version_string=] [screenshot_id=nil] \
                    [abuse_region_id=nil] [check_flags=0]",
            build: |args, ctx| Ok(Command::SendAbuseReport(abuse_report_from_args(args, ctx)?)),
        },
        CommandSpec {
            name: "send_abuse_report_caps",
            usage: "<summary> [abuser_id=nil] [region_name] [category=0] \
                    [report_type=complaint|bug] [object_id=nil] [position=<x,y,z>] \
                    [screenshot=<hex>] [details=] [version_string=] [screenshot_id=nil] \
                    [abuse_region_id=nil] [check_flags=0]",
            build: |args, ctx| {
                Ok(Command::SendAbuseReportViaCaps {
                    report: abuse_report_from_args(args, ctx)?,
                    screenshot: args.opt_bytes(ctx, "screenshot", 7)?,
                })
            },
        },
        CommandSpec {
            name: "send_postcard",
            usage: "<asset_id> <to> [subject] [message] [name] [from] \
                    [position=<x,y,z>] [allow_publish=false] [mature_publish=false]",
            build: |args, ctx| {
                let (pos_x, pos_y, pos_z) = args
                    .opt_str(ctx, "position", 6)?
                    .map(|value| parse_global("position", &value))
                    .transpose()?
                    .unwrap_or((0.0, 0.0, 0.0));
                Ok(Command::SendPostcard(Box::new(Postcard {
                    asset_id: args.req_uuid(ctx, "asset_id", 0)?,
                    pos_global: GlobalCoordinates::new(pos_x, pos_y, pos_z),
                    to: args.req_str(ctx, "to", 1)?,
                    from: args.opt_str(ctx, "from", 5)?.unwrap_or_default(),
                    name: args.opt_str(ctx, "name", 4)?.unwrap_or_default(),
                    subject: args.opt_str(ctx, "subject", 2)?.unwrap_or_default(),
                    message: args.opt_str(ctx, "message", 3)?.unwrap_or_default(),
                    allow_publish: args.bool_or(ctx, "allow_publish", 7, false)?,
                    mature_publish: args.bool_or(ctx, "mature_publish", 8, false)?,
                })))
            },
        },
        CommandSpec {
            name: "request_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RequestObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "resend_cached_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::ResendCachedObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "request_object_properties",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RequestObjectProperties {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "deselect_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::DeselectObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "touch_object",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::TouchObject {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    // The REPL touches an object by id, with no rendered surface to
                    // pick a point on: no `SurfaceInfo` block, so the script's
                    // `llDetectedTouch*` read their "no touch data" values.
                    surface: None,
                })
            },
        },
        CommandSpec {
            name: "grab_object",
            usage: "<local_id> <grab_offset-vec>",
            build: |args, ctx| {
                Ok(Command::GrabObject {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    grab_offset: args.req_vector(ctx, "grab_offset", 1)?,
                    surface: None,
                })
            },
        },
        CommandSpec {
            name: "grab_object_update",
            usage: "<object_id> <grab_offset_initial> <grab_position> <time_since_last>",
            build: |args, ctx| {
                Ok(Command::GrabObjectUpdate {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    grab_offset_initial: args.req_vector(ctx, "grab_offset_initial", 1)?,
                    grab_position: args.req_vector(ctx, "grab_position", 2)?,
                    time_since_last: args.parse_or(ctx, "time_since_last", 3, "u32", 0)?,
                    surface: None,
                })
            },
        },
        CommandSpec {
            name: "degrab_object",
            usage: "<local_id>",
            build: |args, ctx| {
                Ok(Command::DegrabObject {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    surface: None,
                })
            },
        },
        CommandSpec {
            name: "rez_object",
            usage: "<position-vec> [group_id]",
            build: |args, ctx| {
                Ok(Command::RezObject {
                    shape: PrimShape::cube(args.req_vector(ctx, "position", 0)?),
                    group_id: args.opt_group(ctx, "group_id", 1)?,
                })
            },
        },
        CommandSpec {
            name: "duplicate_objects",
            usage: "<local_ids: id,…> <offset-vec> [group_id]",
            build: |args, ctx| {
                Ok(Command::DuplicateObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    offset: args.req_vector(ctx, "offset", 1)?,
                    group_id: args.opt_group(ctx, "group_id", 2)?,
                })
            },
        },
        CommandSpec {
            name: "delete_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::DeleteObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "derez_objects",
            usage: "<local_ids: id,…> <destination> <destination_id> <transaction_id> [group_id]",
            build: |args, ctx| {
                Ok(Command::DerezObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    destination: {
                        let id = args.uuid_or_nil(ctx, "destination_id", 2)?;
                        let value = args.req_str(ctx, "destination", 1)?;
                        parse_derez_destination("destination", &value, id)?
                    },
                    transaction_id: TransactionId::from(args.uuid_or_nil(
                        ctx,
                        "transaction_id",
                        3,
                    )?),
                    group_id: args.opt_group(ctx, "group_id", 4)?,
                })
            },
        },
        CommandSpec {
            name: "update_object",
            usage: "<local_id> [position=<v>] [rotation=<r>] [scale=<v>] [uniform=]",
            build: |args, ctx| {
                Ok(Command::UpdateObject {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    transform: build_object_transform(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_name",
            usage: "<local_id> <name>",
            build: |args, ctx| {
                Ok(Command::SetObjectName {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    name: args.req_str(ctx, "name", 1)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_description",
            usage: "<local_id> <description>",
            build: |args, ctx| {
                Ok(Command::SetObjectDescription {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    description: args.req_str(ctx, "description", 1)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_click_action",
            usage: "<local_id> <action>",
            build: |args, ctx| {
                Ok(Command::SetObjectClickAction {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    action: enum_arg(args, ctx, "action", 1, parse_click_action)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_material",
            usage: "<local_id> <material>",
            build: |args, ctx| {
                Ok(Command::SetObjectMaterial {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    material: enum_arg(args, ctx, "material", 1, parse_material)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_flags",
            usage: "<local_id> [use_physics=] [is_temporary=] [is_phantom=] [casts_shadows=] \
                    [physics_shape=prim|none|convex density= friction= restitution= gravity=]",
            build: |args, ctx| {
                Ok(Command::SetObjectFlags {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    flags: build_object_flag_settings(args, ctx)?,
                    physics: build_object_physics_record(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_shape",
            usage: "<local_id> [path_curve=] [profile_curve=] [path_begin=] [path_end=] \
                    [path_scale_x=] [path_scale_y=] [path_shear_x=] [path_shear_y=] [path_twist=] \
                    [path_twist_begin=] [path_radius_offset=] [path_taper_x=] [path_taper_y=] \
                    [path_revolutions=] [path_skew=] [profile_begin=] [profile_end=] \
                    [profile_hollow=]",
            build: |args, ctx| {
                Ok(Command::SetObjectShape {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    shape: build_prim_shape_params(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_image",
            usage: "<local_id> <texture_id> [media_url] [color=r,g,b,a]",
            build: |args, ctx| {
                let mut face =
                    TextureFace::new(TextureKey::from(args.req_uuid(ctx, "texture_id", 1)?));
                // The face tint, `0..=255` per channel, alpha last — so a whole
                // object can be made transparent (or opaque again) from here. The
                // entry carries one face, which the wire's run-length packing makes
                // the default for **every** face of the prim.
                let color = args.vec_parse::<u8>(ctx, "color", 3, "u8")?;
                if !color.is_empty() {
                    for (channel, value) in face.color.iter_mut().zip(color.iter()) {
                        *channel = *value;
                    }
                }
                Ok(Command::SetObjectImage {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    texture_entry: TextureEntry { faces: vec![face] },
                    media_url: args.opt_str(ctx, "media_url", 2)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_extra_params",
            usage: "<local_id> [flexi=] [flexi_softness=] [flexi_tension=] [flexi_air_friction=] \
                    [flexi_gravity=] [flexi_wind=] [flexi_force=<v>] [light=] [light_color=r,g,b,a] \
                    [light_radius=] [light_cutoff=] [light_falloff=] [sculpt_texture=] \
                    [sculpt_type=] [projector_texture=] [projector_params=<v>] \
                    [extended_mesh_flags=] [reflection_probe=] [probe_ambiance=] \
                    [probe_clip_distance=] [probe_flags=] [material_faces=f,…] \
                    [material_ids=uuid,…]",
            build: |args, ctx| {
                Ok(Command::SetObjectExtraParams {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    params: build_object_extra_params(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_group",
            usage: "<local_ids: id,…> <group_id>",
            build: |args, ctx| {
                Ok(Command::SetObjectGroup {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "force_object_owner",
            usage: "<local_ids: id,…> <owner> [group_id]",
            build: |args, ctx| {
                Ok(Command::ForceObjectOwner {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    owner: args.req_agent(ctx, "owner", 1)?,
                    group_id: args.opt_group(ctx, "group_id", 2)?,
                })
            },
        },
        CommandSpec {
            name: "deed_objects_to_group",
            usage: "<local_ids: id,…> <group_id>",
            build: |args, ctx| {
                Ok(Command::DeedObjectsToGroup {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "set_object_permissions",
            usage: "<local_ids: id,…> <field> <set-bool> <mask-u32>",
            build: |args, ctx| {
                Ok(Command::SetObjectPermissions {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    field: enum_arg(args, ctx, "field", 1, parse_permission_field)?,
                    set: args.req_bool(ctx, "set", 2)?,
                    mask: Permissions::from_bits(args.req_parse(ctx, "mask", 3, "u32")?),
                })
            },
        },
        CommandSpec {
            name: "set_object_for_sale",
            usage: "<local_id> <sale_type> <sale_price>",
            build: |args, ctx| {
                Ok(Command::SetObjectForSale {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    sale_type: enum_arg(args, ctx, "sale_type", 1, parse_sale_type)?,
                    sale_price: Some(LindenAmount(args.req_parse(ctx, "sale_price", 2, "u64")?)),
                })
            },
        },
        CommandSpec {
            name: "set_object_category",
            usage: "<local_id> <category-u32>",
            build: |args, ctx| {
                Ok(Command::SetObjectCategory {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    category: args.req_parse(ctx, "category", 1, "u32")?,
                })
            },
        },
        CommandSpec {
            name: "set_object_include_in_search",
            usage: "<local_id> <include-bool>",
            build: |args, ctx| {
                Ok(Command::SetObjectIncludeInSearch {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    include: args.req_bool(ctx, "include", 1)?,
                })
            },
        },
        CommandSpec {
            name: "link_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::LinkObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "delink_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::DelinkObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "undo_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::UndoObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "redo_objects",
            usage: "<local_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RedoObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "buy_object",
            usage: "<group_id> <category_id> <objects: local_id:sale_type:sale_price,…>",
            build: |args, ctx| {
                let group_id = GroupKey::from(args.uuid_or_nil(ctx, "group_id", 0)?);
                let category_id = args.uuid_or_nil(ctx, "category_id", 1)?;
                let mut objects = Vec::new();
                for record in args.vec_records(ctx, "objects", 2)? {
                    objects.push(ObjectBuyItem {
                        local_id: RegionLocalObjectId(args::literal(
                            "objects",
                            record_field("objects", &record, 0)?,
                            "u32",
                        )?),
                        sale_type: parse_sale_type(
                            "objects",
                            record_field("objects", &record, 1)?,
                        )?,
                        sale_price: LindenAmount(args::literal(
                            "objects",
                            record_field("objects", &record, 2)?,
                            "u64",
                        )?),
                    });
                }
                Ok(Command::BuyObject {
                    scope: None,
                    group_id,
                    category_id,
                    objects,
                })
            },
        },
        CommandSpec {
            name: "buy_object_inventory",
            usage: "<object_id> <item_id> <folder_id>",
            build: |args, ctx| {
                Ok(Command::BuyObjectInventory {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                    folder_id: InventoryFolderKey::from(args.uuid_or_nil(ctx, "folder_id", 2)?),
                })
            },
        },
        CommandSpec {
            name: "request_pay_price",
            usage: "<object_id>",
            build: |args, ctx| {
                Ok(Command::RequestPayPrice {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                })
            },
        },
        CommandSpec {
            name: "request_object_properties_family",
            usage: "<object_id> [request_flags=]",
            build: |args, ctx| {
                Ok(Command::RequestObjectPropertiesFamily {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    request_flags: args.parse_or(ctx, "request_flags", 1, "u32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "spin_object_start",
            usage: "<object_id>",
            build: |args, ctx| {
                Ok(Command::SpinObjectStart {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                })
            },
        },
        CommandSpec {
            name: "spin_object_update",
            usage: "<object_id> <rotation>",
            build: |args, ctx| {
                Ok(Command::SpinObjectUpdate {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    rotation: args.req_rotation(ctx, "rotation", 1)?,
                })
            },
        },
        CommandSpec {
            name: "spin_object_stop",
            usage: "<object_id>",
            build: |args, ctx| {
                Ok(Command::SpinObjectStop {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                })
            },
        },
        CommandSpec {
            name: "duplicate_objects_on_ray",
            usage: "<local_ids: id,…> <ray_start-vec> <ray_end-vec> [group_id=] [ray_target_id=] \
                    [bypass_raycast=] [ray_end_is_intersection=] [copy_centers=] [copy_rotates=] \
                    [duplicate_flags=]",
            build: |args, ctx| {
                Ok(Command::DuplicateObjectsOnRay {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                    ray_start: args.req_vector(ctx, "ray_start", 1)?,
                    ray_end: args.req_vector(ctx, "ray_end", 2)?,
                    group_id: args.opt_group(ctx, "group_id", 100)?,
                    ray_target_id: args.opt_object(ctx, "ray_target_id", 101)?,
                    bypass_raycast: args.bool_or(ctx, "bypass_raycast", 102, false)?,
                    ray_end_is_intersection: args.bool_or(
                        ctx,
                        "ray_end_is_intersection",
                        103,
                        false,
                    )?,
                    copy_centers: args.bool_or(ctx, "copy_centers", 104, true)?,
                    copy_rotates: args.bool_or(ctx, "copy_rotates", 105, true)?,
                    duplicate_flags: args.parse_or(ctx, "duplicate_flags", 106, "u32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "rez_restore_to_world",
            usage: "<item_id> [folder_id=] [creator_id=] [owner_id=] [group_id=] [base_mask=] \
                    [owner_mask=] [group_mask=] [everyone_mask=] [next_owner_mask=] \
                    [group_owned=] [transaction_id=] [asset_type=] [inv_type=] [flags=] \
                    [sale_type=] [sale_price=] [name=] [description=] [creation_date=] [crc=]",
            build: |args, ctx| {
                let item_id = InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?);
                Ok(Command::RezRestoreToWorld {
                    item: restore_item_from_args(args, ctx, item_id, 100)?,
                })
            },
        },
        CommandSpec {
            name: "rez_object_from_notecard",
            usage: "<notecard_item_id> <ray_start-vec> <ray_end-vec> <item_ids: id,…> \
                    [group_id=] [from_task_id=] [object_id=] [ray_target_id=] [bypass_raycast=] \
                    [ray_end_is_intersection=] [rez_selected=] [remove_item=] [item_flags=] \
                    [group_mask=] [everyone_mask=] [next_owner_mask=]",
            build: |args, ctx| {
                Ok(Command::RezObjectFromNotecard {
                    rez: NotecardRez {
                        notecard_item_id: InventoryKey::from(args.req_uuid(
                            ctx,
                            "notecard_item_id",
                            0,
                        )?),
                        ray_start: args.req_vector(ctx, "ray_start", 1)?,
                        ray_end: args.req_vector(ctx, "ray_end", 2)?,
                        item_ids: args
                            .vec_uuid(ctx, "item_ids", 3)?
                            .into_iter()
                            .map(InventoryKey::from)
                            .collect(),
                        group_id: args.opt_group(ctx, "group_id", 100)?,
                        from_task_id: args.opt_object(ctx, "from_task_id", 101)?,
                        object_id: args.object_or_nil(ctx, "object_id", 102)?,
                        ray_target_id: args.opt_object(ctx, "ray_target_id", 103)?,
                        bypass_raycast: args.bool_or(ctx, "bypass_raycast", 104, false)?,
                        ray_end_is_intersection: args.bool_or(
                            ctx,
                            "ray_end_is_intersection",
                            105,
                            false,
                        )?,
                        rez_selected: args.bool_or(ctx, "rez_selected", 106, false)?,
                        remove_item: args.bool_or(ctx, "remove_item", 107, false)?,
                        item_flags: args.parse_or(ctx, "item_flags", 108, "u32", 0)?,
                        group_mask: Permissions::from_bits(args.parse_or(
                            ctx,
                            "group_mask",
                            109,
                            "u32",
                            0,
                        )?),
                        everyone_mask: Permissions::from_bits(args.parse_or(
                            ctx,
                            "everyone_mask",
                            110,
                            "u32",
                            0,
                        )?),
                        next_owner_mask: Permissions::from_bits(args.parse_or(
                            ctx,
                            "next_owner_mask",
                            111,
                            "u32",
                            0,
                        )?),
                    },
                })
            },
        },
        CommandSpec {
            name: "copy_inventory_from_notecard",
            usage: "<notecard_id> <item_id> [object_id=] [folder_id=]",
            build: |args, ctx| {
                Ok(Command::CopyInventoryFromNotecard {
                    notecard_id: InventoryKey::from(args.req_uuid(ctx, "notecard_id", 0)?),
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                    object_id: args.opt_object(ctx, "object_id", 2)?,
                    folder_id: args
                        .opt_uuid(ctx, "folder_id", 3)?
                        .map(InventoryFolderKey::from),
                })
            },
        },
        CommandSpec {
            name: "rez_object_from_inventory",
            usage: "<item_id> <ray_start-vec> <ray_end-vec> [active_group_id=] [from_task_id=] \
                    [ray_target_id=] [bypass_raycast=] [ray_end_is_intersection=] [rez_selected=] \
                    [remove_item=] [item_flags=] [apply_group_mask=] [apply_everyone_mask=] \
                    [apply_next_owner_mask=] [folder_id=] [creator_id=] [owner_id=] [group_id=] \
                    [base_mask=] [owner_mask=] [group_mask=] [everyone_mask=] [next_owner_mask=] \
                    [group_owned=] [transaction_id=] [asset_type=] [inv_type=] [flags=] \
                    [sale_type=] [sale_price=] [name=] [description=] [creation_date=] [crc=]",
            build: |args, ctx| {
                let item_id = InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?);
                Ok(Command::RezObjectFromInventory {
                    params: Box::new(RezObjectParams {
                        group_id: args.opt_group(ctx, "active_group_id", 100)?,
                        from_task_id: args.opt_object(ctx, "from_task_id", 101)?,
                        bypass_raycast: args.bool_or(ctx, "bypass_raycast", 103, false)?,
                        ray_start: args.req_vector(ctx, "ray_start", 1)?,
                        ray_end: args.req_vector(ctx, "ray_end", 2)?,
                        ray_target_id: args.opt_object(ctx, "ray_target_id", 102)?,
                        ray_end_is_intersection: args.bool_or(
                            ctx,
                            "ray_end_is_intersection",
                            104,
                            false,
                        )?,
                        rez_selected: args.bool_or(ctx, "rez_selected", 105, false)?,
                        remove_item: args.bool_or(ctx, "remove_item", 106, false)?,
                        item_flags: args.parse_or(ctx, "item_flags", 107, "u32", 0)?,
                        group_mask: Permissions::from_bits(args.parse_or(
                            ctx,
                            "apply_group_mask",
                            108,
                            "u32",
                            0,
                        )?),
                        everyone_mask: Permissions::from_bits(args.parse_or(
                            ctx,
                            "apply_everyone_mask",
                            109,
                            "u32",
                            0,
                        )?),
                        next_owner_mask: Permissions::from_bits(args.parse_or(
                            ctx,
                            "apply_next_owner_mask",
                            110,
                            "u32",
                            0,
                        )?),
                        item: restore_item_from_args(args, ctx, item_id, 120)?,
                    }),
                })
            },
        },
        CommandSpec {
            name: "rez_script",
            usage: "<target-local_id> <item_id> [enabled=] [active_group_id=] [folder_id=] \
                    [creator_id=] [owner_id=] [group_id=] [base_mask=] [owner_mask=] \
                    [group_mask=] [everyone_mask=] [next_owner_mask=] [group_owned=] \
                    [transaction_id=] [asset_type=] [inv_type=] [flags=] [sale_type=] \
                    [sale_price=] [name=] [description=] [creation_date=] [crc=]",
            build: |args, ctx| {
                let target = scoped_object(ctx, args.req_parse(ctx, "target", 0, "u32")?)?;
                let item_id = InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?);
                Ok(Command::RezScript {
                    target,
                    params: Box::new(RezScriptParams {
                        group_id: args.opt_group(ctx, "active_group_id", 101)?,
                        enabled: args.bool_or(ctx, "enabled", 100, true)?,
                        item: restore_item_from_args(args, ctx, item_id, 120)?,
                    }),
                })
            },
        },
        CommandSpec {
            name: "revoke_script_permissions",
            usage: "<object_id> <permissions-i32>",
            build: |args, ctx| {
                Ok(Command::RevokeScriptPermissions {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    permissions: ScriptPermissions(args.parse_or(
                        ctx,
                        "permissions",
                        1,
                        "i32",
                        0,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "detach_attachment_into_inventory",
            usage: "<item_id>",
            build: |args, ctx| {
                Ok(Command::DetachAttachmentIntoInventory {
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "request_task_inventory",
            usage: "<target-local_id>",
            build: |args, ctx| {
                Ok(Command::RequestTaskInventory {
                    target: scoped_object(ctx, args.req_parse(ctx, "target", 0, "u32")?)?,
                })
            },
        },
        CommandSpec {
            name: "fetch_task_inventory",
            usage: "<target-local_id> [held_serial]",
            build: |args, ctx| {
                Ok(Command::FetchTaskInventory {
                    target: scoped_object(ctx, args.req_parse(ctx, "target", 0, "u32")?)?,
                    held_serial: args.opt_parse::<i16>(ctx, "held_serial", 1, "i16")?,
                })
            },
        },
        CommandSpec {
            name: "request_script_experience",
            usage: "<task_id> <item_id>",
            build: |args, ctx| {
                Ok(Command::RequestScriptExperience {
                    task: ObjectKey::from(args.req_uuid(ctx, "task_id", 0)?),
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "fetch_task_item_asset",
            usage: "<task_id> <item_id> <asset_id> <asset_type>",
            build: |args, ctx| {
                Ok(Command::FetchTaskItemAsset {
                    task: ObjectKey::from(args.req_uuid(ctx, "task_id", 0)?),
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                    asset_id: AssetKey::from(args.req_uuid(ctx, "asset_id", 2)?),
                    asset_type: enum_arg(args, ctx, "asset_type", 3, parse_asset_type)?,
                })
            },
        },
        CommandSpec {
            name: "fetch_inventory_item_asset",
            usage: "<item_id> <asset_id> <asset_type>",
            build: |args, ctx| {
                Ok(Command::FetchInventoryItemAsset {
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    asset_id: AssetKey::from(args.req_uuid(ctx, "asset_id", 1)?),
                    asset_type: enum_arg(args, ctx, "asset_type", 2, parse_asset_type)?,
                })
            },
        },
        CommandSpec {
            name: "fetch_estate_covenant_asset",
            usage: "",
            build: |_args, _ctx| Ok(Command::FetchEstateCovenantAsset),
        },
        CommandSpec {
            name: "request_xfer",
            usage: "<filename>",
            build: |args, ctx| {
                Ok(Command::RequestXfer {
                    filename: args.req_str(ctx, "filename", 0)?,
                })
            },
        },
        CommandSpec {
            name: "update_task_inventory",
            usage: "<target-local_id> <item_id> [key=] [folder_id=] [creator_id=] [owner_id=] \
                    [group_id=] [base_mask=] [owner_mask=] [group_mask=] [everyone_mask=] \
                    [next_owner_mask=] [group_owned=] [transaction_id=] [asset_type=] [inv_type=] \
                    [flags=] [sale_type=] [sale_price=] [name=] [description=] [creation_date=] \
                    [crc=]",
            build: |args, ctx| {
                let target = scoped_object(ctx, args.req_parse(ctx, "target", 0, "u32")?)?;
                let item_id = InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?);
                Ok(Command::UpdateTaskInventory {
                    target,
                    key: enum_arg_or(
                        args,
                        ctx,
                        "key",
                        100,
                        parse_task_inventory_key,
                        TaskInventoryKey::Item,
                    )?,
                    item: Box::new(restore_item_from_args(args, ctx, item_id, 120)?),
                })
            },
        },
        CommandSpec {
            name: "move_task_inventory",
            usage: "<target-local_id> <folder_id> <item_id>",
            build: |args, ctx| {
                Ok(Command::MoveTaskInventory {
                    target: scoped_object(ctx, args.req_parse(ctx, "target", 0, "u32")?)?,
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 1)?),
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 2)?),
                })
            },
        },
        CommandSpec {
            name: "remove_task_inventory",
            usage: "<target-local_id> <item_id>",
            build: |args, ctx| {
                Ok(Command::RemoveTaskInventory {
                    target: scoped_object(ctx, args.req_parse(ctx, "target", 0, "u32")?)?,
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "request_script_running",
            usage: "<object_id> <item_id>",
            build: |args, ctx| {
                Ok(Command::RequestScriptRunning {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "set_script_running",
            usage: "<object_id> <item_id> <running>",
            build: |args, ctx| {
                Ok(Command::SetScriptRunning {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                    running: args.req_bool(ctx, "running", 2)?,
                })
            },
        },
        CommandSpec {
            name: "reset_script",
            usage: "<object_id> <item_id>",
            build: |args, ctx| {
                Ok(Command::ResetScript {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "request_texture",
            usage: "<texture_id> [discard_level=0] [priority=1.0]",
            build: |args, ctx| {
                Ok(Command::RequestTexture {
                    texture_id: TextureKey::from(args.req_uuid(ctx, "texture_id", 0)?),
                    discard_level: args.parse_or(ctx, "discard_level", 1, "i8", 0)?,
                    priority: args.parse_or(ctx, "priority", 2, "f32", 1.0)?,
                })
            },
        },
        CommandSpec {
            name: "fetch_texture",
            usage: "<texture_id> [discard_level=0]",
            build: |args, ctx| {
                Ok(Command::FetchTexture {
                    texture_id: TextureKey::from(args.req_uuid(ctx, "texture_id", 0)?),
                    discard_level: DiscardLevel::from_clamped(args.parse_or(
                        ctx,
                        "discard_level",
                        1,
                        "u8",
                        0,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "fetch_mesh",
            usage: "<mesh_id> [start= end=]",
            build: |args, ctx| {
                Ok(Command::FetchMesh {
                    mesh_id: MeshKey::from(args.req_uuid(ctx, "mesh_id", 0)?),
                    byte_range: byte_range(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "fetch_asset",
            usage: "<asset_id> <asset_type-code> [start= end=]",
            build: |args, ctx| {
                Ok(Command::FetchAsset {
                    asset_id: AssetKey::from(args.req_uuid(ctx, "asset_id", 0)?),
                    asset_type: enum_arg(args, ctx, "asset_type", 1, parse_asset_type)?,
                    byte_range: byte_range(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "request_wearables",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestWearables),
        },
        CommandSpec {
            name: "set_wearing",
            usage: "<wearables: item_id:asset_id:wearable_type,…>",
            build: |args, ctx| {
                let mut wearables = Vec::new();
                for record in args.vec_records(ctx, "wearables", 0)? {
                    wearables.push(Wearable {
                        item_id: InventoryKey::from(args::literal_uuid(
                            "wearables",
                            record_field("wearables", &record, 0)?,
                        )?),
                        asset_id: {
                            let raw = args::literal_uuid(
                                "wearables",
                                record_field("wearables", &record, 1)?,
                            )?;
                            (!raw.is_nil()).then_some(raw)
                        },
                        wearable_type: parse_wearable_type(
                            "wearables",
                            record_field("wearables", &record, 2)?,
                        )?,
                    });
                }
                Ok(Command::SetWearing(wearables))
            },
        },
        CommandSpec {
            name: "attach_object",
            usage: "<local_id> <attachment_point> [mode=add|replace] [rotation=<r>]",
            build: |args, ctx| {
                Ok(Command::AttachObject {
                    local_id: scoped_object(ctx, args.req_parse(ctx, "local_id", 0, "u32")?)?,
                    attachment_point: enum_arg(
                        args,
                        ctx,
                        "attachment_point",
                        1,
                        parse_attachment_point,
                    )?,
                    mode: enum_arg_or(
                        args,
                        ctx,
                        "mode",
                        2,
                        parse_attachment_mode,
                        AttachmentMode::Replace,
                    )?,
                    rotation: args.opt_rotation(ctx, "rotation", 3)?.unwrap_or(Rotation {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        s: 1.0,
                    }),
                })
            },
        },
        CommandSpec {
            name: "detach_objects",
            usage: "<local_ids: id,…>",
            build: |args, ctx| {
                Ok(Command::DetachObjects {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "drop_attachments",
            usage: "<local_ids: id,…>",
            build: |args, ctx| {
                Ok(Command::DropAttachments {
                    local_ids: scoped_objects(
                        ctx,
                        args.vec_parse::<u32>(ctx, "local_ids", 0, "u32")?,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "rez_attachment",
            usage: "<item_id> <attachment_point> [owner_id=] [mode=add|replace] [name=] \
                    [description=]",
            build: |args, ctx| {
                Ok(Command::RezAttachment(RezAttachment {
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    attachment_point: enum_arg(
                        args,
                        ctx,
                        "attachment_point",
                        1,
                        parse_attachment_point,
                    )?,
                    owner_id: args.uuid_or_nil(ctx, "owner_id", 2)?,
                    mode: enum_arg_or(
                        args,
                        ctx,
                        "mode",
                        3,
                        parse_attachment_mode,
                        AttachmentMode::Replace,
                    )?,
                    name: args.opt_str(ctx, "name", 4)?.unwrap_or_default(),
                    description: args.opt_str(ctx, "description", 5)?.unwrap_or_default(),
                }))
            },
        },
        CommandSpec {
            name: "rez_attachments",
            usage: "<compound_id> <attachments: item_id:owner_id:attachment_point[:add|replace],…> \
                    [detach=detach|keep]",
            build: |args, ctx| {
                let compound_id = TransactionId::from(args.uuid_or_nil(ctx, "compound_id", 0)?);
                let detach = enum_arg_or(
                    args,
                    ctx,
                    "detach",
                    100,
                    parse_detach_order,
                    DetachOrder::Keep,
                )?;
                let mut attachments = Vec::new();
                for record in args.vec_records(ctx, "attachments", 1)? {
                    let mode = match record.get(3) {
                        Some(value) => parse_attachment_mode("attachments", value)?,
                        None => AttachmentMode::Replace,
                    };
                    attachments.push(RezAttachment {
                        item_id: InventoryKey::from(args::literal_uuid(
                            "attachments",
                            record_field("attachments", &record, 0)?,
                        )?),
                        owner_id: args::literal_uuid(
                            "attachments",
                            record_field("attachments", &record, 1)?,
                        )?,
                        attachment_point: parse_attachment_point(
                            "attachments",
                            record_field("attachments", &record, 2)?,
                        )?,
                        mode,
                        name: String::new(),
                        description: String::new(),
                    });
                }
                Ok(Command::RezAttachments {
                    compound_id,
                    detach,
                    attachments,
                })
            },
        },
        CommandSpec {
            name: "viewer_effect",
            usage: "<effect_type> [id=] [agent=] [duration=] [color=<hex8>] \
                    [data=lookat|pointat|spiral|resetskeleton|raw] [source=] [target=] \
                    [position=<x,y,z>] [look_at=] [point_at=] [reset_animations=] [raw=<hex>]",
            build: |args, ctx| {
                let effect_type = enum_arg(args, ctx, "effect_type", 0, parse_viewer_effect_type)?;
                Ok(Command::ViewerEffect(vec![ViewerEffect {
                    id: args.uuid_or_nil(ctx, "id", 100)?,
                    agent_id: AgentKey::from(args.uuid_or_nil(ctx, "agent", 101)?),
                    effect_type,
                    duration: args.parse_or(ctx, "duration", 102, "f32", 1.0_f32)?,
                    color: color_or_white(args, ctx, "color", 103)?,
                    data: parse_effect_data(args, ctx, effect_type)?,
                }]))
            },
        },
        CommandSpec {
            name: "track_agent",
            usage: "<prey_id>",
            build: |args, ctx| {
                Ok(Command::TrackAgent {
                    prey_id: AgentKey::from(args.req_uuid(ctx, "prey_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "find_agent",
            usage: "<hunter> <prey>",
            build: |args, ctx| {
                Ok(Command::FindAgent {
                    hunter: args.req_agent(ctx, "hunter", 0)?,
                    prey: args.req_agent(ctx, "prey", 1)?,
                })
            },
        },
        CommandSpec {
            name: "dir_find_query",
            usage: "<query_id> <query_text> <flags-u32> [query_start=0]",
            build: |args, ctx| {
                Ok(Command::DirFindQuery {
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 0)?),
                    query_text: args.req_str(ctx, "query_text", 1)?,
                    flags: DirFindFlags::from_bits(args.req_parse(ctx, "flags", 2, "u32")?),
                    query_start: args.parse_or(ctx, "query_start", 3, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "dir_places_query",
            usage: "<query_id> <query_text> <flags-u32> [category=0] [sim_name=] [query_start=0]",
            build: |args, ctx| {
                Ok(Command::DirPlacesQuery {
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 0)?),
                    query_text: args.req_str(ctx, "query_text", 1)?,
                    flags: DirFindFlags::from_bits(args.req_parse(ctx, "flags", 2, "u32")?),
                    category: ParcelCategory::from_u8(args.parse_or(ctx, "category", 3, "u8", 0)?),
                    sim_name: args.str_or(ctx, "sim_name", 4, "")?,
                    query_start: args.parse_or(ctx, "query_start", 5, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "dir_land_query",
            usage: "<query_id> <flags-u32> [search_type=4294967295] [price=0] [area=0] \
                    [query_start=0]",
            build: |args, ctx| {
                Ok(Command::DirLandQuery {
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 0)?),
                    flags: DirFindFlags::from_bits(args.req_parse(ctx, "flags", 1, "u32")?),
                    search_type: LandSearchType::from_bits(args.parse_or(
                        ctx,
                        "search_type",
                        2,
                        "u32",
                        LandSearchType::ALL.bits(),
                    )?),
                    price: args.parse_or(ctx, "price", 3, "i32", 0)?,
                    area: args.parse_or(ctx, "area", 4, "i32", 0)?,
                    query_start: args.parse_or(ctx, "query_start", 5, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "dir_classified_query",
            usage: "<query_id> <query_text> <flags-u32> [category=0] [query_start=0]",
            build: |args, ctx| {
                Ok(Command::DirClassifiedQuery {
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 0)?),
                    query_text: args.req_str(ctx, "query_text", 1)?,
                    flags: ClassifiedQueryFlags::from_bits(args.req_parse(ctx, "flags", 2, "u32")?),
                    category: ClassifiedCategory::from_u32(
                        args.parse_or(ctx, "category", 3, "u32", 0)?,
                    ),
                    query_start: args.parse_or(ctx, "query_start", 4, "i32", 0)?,
                })
            },
        },
        CommandSpec {
            name: "avatar_picker_request",
            usage: "<query_id> <name>",
            build: |args, ctx| {
                Ok(Command::AvatarPickerRequest {
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 0)?),
                    name: args.req_str(ctx, "name", 1)?,
                })
            },
        },
        CommandSpec {
            name: "places_query",
            usage: "<query_id> <transaction_id> [query_text=] [flags=0] [category=0] [sim_name=]",
            build: |args, ctx| {
                Ok(Command::PlacesQuery {
                    query_id: QueryId::from(args.req_uuid(ctx, "query_id", 0)?),
                    transaction_id: TransactionId::from(args.req_uuid(ctx, "transaction_id", 1)?),
                    query_text: args.str_or(ctx, "query_text", 2, "")?,
                    flags: DirFindFlags::from_bits(args.parse_or(ctx, "flags", 3, "u32", 0)?),
                    category: ParcelCategory::from_u8(args.parse_or(ctx, "category", 4, "u8", 0)?),
                    sim_name: args.str_or(ctx, "sim_name", 5, "")?,
                })
            },
        },
        CommandSpec {
            name: "event_info_request",
            usage: "<event_id-u32>",
            build: |args, ctx| {
                Ok(Command::EventInfoRequest {
                    event_id: EventId::new(args.req_parse(ctx, "event_id", 0, "u32")?),
                })
            },
        },
        CommandSpec {
            name: "event_notification_add_request",
            usage: "<event_id-u32>",
            build: |args, ctx| {
                Ok(Command::EventNotificationAddRequest {
                    event_id: EventId::new(args.req_parse(ctx, "event_id", 0, "u32")?),
                })
            },
        },
        CommandSpec {
            name: "event_notification_remove_request",
            usage: "<event_id-u32>",
            build: |args, ctx| {
                Ok(Command::EventNotificationRemoveRequest {
                    event_id: EventId::new(args.req_parse(ctx, "event_id", 0, "u32")?),
                })
            },
        },
        CommandSpec {
            name: "set_appearance",
            usage: "<serial> <size-vec> texture_entry=<hex> visual_params=<hex> [wearable_cache=id:idx,…]",
            build: |args, ctx| {
                Ok(Command::SetAppearance {
                    serial: args.req_parse(ctx, "serial", 0, "u32")?,
                    size: args.req_vector(ctx, "size", 1)?,
                    texture_entry: args.bytes_or_empty(ctx, "texture_entry", 100)?,
                    visual_params: args.bytes_or_empty(ctx, "visual_params", 101)?,
                    wearable_cache: uuid_u8_pairs(args, ctx, "wearable_cache", 102)?,
                })
            },
        },
        CommandSpec {
            name: "request_cached_textures",
            usage: "<serial> [slots=id:idx,…]",
            build: |args, ctx| {
                Ok(Command::RequestCachedTextures {
                    serial: args.req_parse(ctx, "serial", 0, "i32")?,
                    slots: uuid_u8_pairs(args, ctx, "slots", 1)?,
                })
            },
        },
        CommandSpec {
            name: "request_server_appearance_update",
            usage: "<cof_version>",
            build: |args, ctx| {
                Ok(Command::RequestServerAppearanceUpdate {
                    cof_version: args.req_parse(ctx, "cof_version", 0, "i32")?,
                })
            },
        },
        CommandSpec {
            name: "increment_cof_version",
            usage: "",
            build: |_args, _ctx| Ok(Command::IncrementCofVersion),
        },
        CommandSpec {
            name: "set_animations",
            usage: "<animations: anim_id:start,…>",
            build: |args, ctx| {
                Ok(Command::SetAnimations(
                    uuid_bool_pairs(args, ctx, "animations", 0)?
                        .into_iter()
                        .map(|(id, start)| (AnimationKey::from(id), start))
                        .collect(),
                ))
            },
        },
        CommandSpec {
            name: "play_animation",
            usage: "<anim_id>",
            build: |args, ctx| {
                Ok(Command::PlayAnimation(AnimationKey::from(
                    args.req_uuid(ctx, "anim_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "stop_animation",
            usage: "<anim_id>",
            build: |args, ctx| {
                Ok(Command::StopAnimation(AnimationKey::from(
                    args.req_uuid(ctx, "anim_id", 0)?,
                )))
            },
        },
        CommandSpec {
            name: "activate_gestures",
            usage: "<gestures: item_id:asset_id,…>",
            build: |args, ctx| {
                let mut gestures = Vec::new();
                for record in args.vec_records(ctx, "gestures", 0)? {
                    gestures.push(GestureActivation {
                        item_id: InventoryKey::from(args::literal_uuid(
                            "gestures",
                            record_field("gestures", &record, 0)?,
                        )?),
                        asset_id: args::literal_uuid(
                            "gestures",
                            record_field("gestures", &record, 1)?,
                        )?,
                    });
                }
                Ok(Command::ActivateGestures { gestures })
            },
        },
        CommandSpec {
            name: "deactivate_gestures",
            usage: "<item_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::DeactivateGestures {
                    item_ids: args
                        .vec_uuid(ctx, "item_ids", 0)?
                        .into_iter()
                        .map(InventoryKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "set_always_run",
            usage: "<mode:run|walk>",
            build: |args, ctx| {
                Ok(Command::SetAlwaysRun {
                    mode: enum_arg(args, ctx, "mode", 0, parse_movement_mode)?,
                })
            },
        },
        CommandSpec {
            name: "pause_agent",
            usage: "",
            build: |_args, _ctx| Ok(Command::PauseAgent),
        },
        CommandSpec {
            name: "resume_agent",
            usage: "",
            build: |_args, _ctx| Ok(Command::ResumeAgent),
        },
        CommandSpec {
            name: "set_agent_fov",
            usage: "<vertical_angle:radians>",
            build: |args, ctx| {
                Ok(Command::SetAgentFov {
                    vertical_angle: args.req_parse(ctx, "vertical_angle", 0, "f32")?,
                })
            },
        },
        CommandSpec {
            name: "set_agent_size",
            usage: "<height:px> <width:px>",
            build: |args, ctx| {
                Ok(Command::SetAgentSize {
                    height: args.req_parse(ctx, "height", 0, "u16")?,
                    width: args.req_parse(ctx, "width", 1, "u16")?,
                })
            },
        },
        CommandSpec {
            name: "release_script_controls",
            usage: "",
            build: |_args, _ctx| Ok(Command::ReleaseScriptControls),
        },
        CommandSpec {
            name: "query_script_permissions",
            usage: "",
            build: |_args, _ctx| Ok(Command::QueryScriptPermissions),
        },
        CommandSpec {
            name: "upload_asset",
            usage: "folder_id=<id> asset_type=<code> inventory_type=<code> name=<n> \
                    [description=] [group_mask=] [everyone_mask=] [next_owner_mask=] \
                    [expected_upload_cost=] data=<hex>",
            build: |args, ctx| {
                Ok(Command::UploadAsset {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 100)?),
                    asset_type: enum_arg(args, ctx, "asset_type", 101, parse_asset_type)?,
                    inventory_type: enum_arg(
                        args,
                        ctx,
                        "inventory_type",
                        102,
                        parse_inventory_type,
                    )?,
                    name: args.str_or(ctx, "name", 103, "")?,
                    description: args.str_or(ctx, "description", 104, "")?,
                    next_owner_mask: Permissions::from_bits(args.parse_or(
                        ctx,
                        "next_owner_mask",
                        105,
                        "u32",
                        0,
                    )?),
                    group_mask: Permissions::from_bits(args.parse_or(
                        ctx,
                        "group_mask",
                        106,
                        "u32",
                        0,
                    )?),
                    everyone_mask: Permissions::from_bits(args.parse_or(
                        ctx,
                        "everyone_mask",
                        107,
                        "u32",
                        0,
                    )?),
                    expected_upload_cost: args.parse_or(
                        ctx,
                        "expected_upload_cost",
                        108,
                        "i32",
                        0,
                    )?,
                    data: args.bytes_or_empty(ctx, "data", 109)?,
                })
            },
        },
        CommandSpec {
            name: "request_mesh_upload_flag",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestMeshUploadFlag),
        },
        CommandSpec {
            name: "request_server_release_notes",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestServerReleaseNotes),
        },
        CommandSpec {
            name: "upload_inventory_thumbnail",
            usage: "[item_id=<id>] [category_id=<id>] [task_id=<id>] data=<hex>",
            build: |args, ctx| {
                let item = args.opt_uuid(ctx, "item_id", 100)?.map(InventoryKey::from);
                let task = args.opt_uuid(ctx, "task_id", 102)?.map(ObjectKey::from);
                let folder = args
                    .opt_uuid(ctx, "category_id", 101)?
                    .map(InventoryFolderKey::from);
                let target = match (item, task, folder) {
                    (Some(item), Some(task), _) => ThumbnailTarget::TaskItem { task, item },
                    (Some(item), None, _) => ThumbnailTarget::Item(item),
                    (None, _, Some(folder)) => ThumbnailTarget::Folder(folder),
                    (None, _, None) => {
                        return Err(ReplError::MissingArg {
                            command: "upload_inventory_thumbnail".to_owned(),
                            field: "item_id or category_id".to_owned(),
                        });
                    }
                };
                Ok(Command::UploadInventoryThumbnail {
                    target,
                    data: args.bytes_or_empty(ctx, "data", 103)?,
                })
            },
        },
        CommandSpec {
            name: "send_postcard_via_caps",
            usage: "<to> [subject] [message] [name] [from] [position=<x,y,z>] image=<hex>",
            build: |args, ctx| {
                let (pos_x, pos_y, pos_z) = args
                    .opt_str(ctx, "position", 5)?
                    .map(|value| parse_global("position", &value))
                    .transpose()?
                    .unwrap_or((0.0, 0.0, 0.0));
                Ok(Command::SendPostcardViaCaps {
                    postcard: Box::new(Postcard {
                        pos_global: GlobalCoordinates::new(pos_x, pos_y, pos_z),
                        to: args.req_str(ctx, "to", 0)?,
                        from: args.opt_str(ctx, "from", 4)?.unwrap_or_default(),
                        name: args.opt_str(ctx, "name", 3)?.unwrap_or_default(),
                        subject: args.opt_str(ctx, "subject", 1)?.unwrap_or_default(),
                        message: args.opt_str(ctx, "message", 2)?.unwrap_or_default(),
                        ..Postcard::default()
                    }),
                    image: args.bytes_or_empty(ctx, "image", 100)?,
                })
            },
        },
        CommandSpec {
            name: "upload_baked_texture",
            usage: "data=<hex>",
            build: |args, ctx| {
                Ok(Command::UploadBakedTexture {
                    data: args.bytes_or_empty(ctx, "data", 0)?,
                })
            },
        },
        CommandSpec {
            name: "update_inventory_asset",
            usage: "<item_id> <asset_type-code> data=<hex>",
            build: |args, ctx| {
                Ok(Command::UpdateInventoryAsset {
                    location: AssetUpdateLocation::AgentInventory {
                        item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    },
                    asset_type: enum_arg(args, ctx, "asset_type", 1, parse_updatable_asset_type)?,
                    data: args.bytes_or_empty(ctx, "data", 100)?,
                })
            },
        },
        CommandSpec {
            name: "save_inventory_asset",
            usage: "item_id=<id> asset_type=<code> transaction_id=<id> data=<hex> [name=] …",
            build: |args, ctx| {
                Ok(Command::SaveInventoryAsset {
                    item: Box::new(build_inventory_item(args, ctx)?),
                    asset_type: enum_arg(args, ctx, "asset_type", 100, parse_asset_type)?,
                    transaction_id: TransactionId::from(args.uuid_or_nil(
                        ctx,
                        "transaction_id",
                        101,
                    )?),
                    data: args.bytes_or_empty(ctx, "data", 102)?,
                })
            },
        },
        CommandSpec {
            name: "create_inventory_item_with_asset",
            usage: "transaction_id=<id> [folder_id=] [name=] [asset_type=] … data=<hex>",
            build: |args, ctx| {
                Ok(Command::CreateInventoryItemWithAsset {
                    item: Box::new(build_new_inventory_item(args, ctx)?),
                    data: args.bytes_or_empty(ctx, "data", 100)?,
                })
            },
        },
        CommandSpec {
            name: "create_script",
            usage: "<folder_id> name=<n> description=<d> next_owner_mask=<u32> language=<lsl|luau>",
            build: |args, ctx| {
                Ok(Command::CreateScript {
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 0)?),
                    name: args.req_str(ctx, "name", 1)?,
                    description: args.opt_str(ctx, "description", 2)?.unwrap_or_default(),
                    next_owner_mask: Permissions::from_bits(args.parse_or(
                        ctx,
                        "next_owner_mask",
                        3,
                        "u32",
                        0,
                    )?),
                    language: enum_arg_or(
                        args,
                        ctx,
                        "language",
                        4,
                        parse_script_language,
                        ScriptLanguage::Lsl,
                    )?,
                })
            },
        },
        CommandSpec {
            name: "upload_script_agent",
            usage: "<item_id> target=<mono|lsl2|luau> source=<hex>",
            build: |args, ctx| {
                Ok(Command::UploadScript {
                    location: ScriptUploadLocation::AgentInventory {
                        item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 0)?),
                    },
                    target: enum_arg_or(
                        args,
                        ctx,
                        "target",
                        1,
                        parse_script_target,
                        ScriptTarget::Mono,
                    )?,
                    source: args.bytes_or_empty(ctx, "source", 100)?,
                })
            },
        },
        CommandSpec {
            name: "upload_script_task",
            usage: "<task_id> <item_id> running=<bool> experience=<uuid> \
                    target=<mono|lsl2|luau> source=<hex>",
            build: |args, ctx| {
                Ok(Command::UploadScript {
                    location: ScriptUploadLocation::TaskInventory {
                        task_id: ObjectKey::from(args.req_uuid(ctx, "task_id", 0)?),
                        item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                        running: args.req_bool(ctx, "running", 2)?,
                        experience: args
                            .opt_uuid(ctx, "experience", 3)?
                            .map(ExperienceKey::from),
                    },
                    target: enum_arg_or(
                        args,
                        ctx,
                        "target",
                        4,
                        parse_script_target,
                        ScriptTarget::Mono,
                    )?,
                    source: args.bytes_or_empty(ctx, "source", 100)?,
                })
            },
        },
        CommandSpec {
            name: "request_object_media",
            usage: "<object_id>",
            build: |args, ctx| {
                Ok(Command::RequestObjectMedia {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                })
            },
        },
        CommandSpec {
            name: "set_object_media",
            usage: "<object_id> [clear=N | home_url=<url> …]",
            build: |args, ctx| {
                let faces = if args.has_keyword_other_than(&["object_id", "clear"]) {
                    vec![Some(build_media_entry(args, ctx)?)]
                } else {
                    let count = args.parse_or::<u32>(ctx, "clear", 100, "u32", 0)?;
                    let count = usize::try_from(count)
                        .ok()
                        .ok_or_else(|| invalid("clear", "count", "usize"))?;
                    let mut faces = Vec::new();
                    faces.resize(count, None);
                    faces
                };
                Ok(Command::SetObjectMedia {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    faces,
                })
            },
        },
        CommandSpec {
            name: "navigate_object_media",
            usage: "<object_id> <face> <url>",
            build: |args, ctx| {
                Ok(Command::NavigateObjectMedia {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    face: args.req_parse(ctx, "face", 1, "u8")?,
                    url: args.req_str(ctx, "url", 2)?,
                })
            },
        },
        CommandSpec {
            name: "request_render_materials",
            usage: "<material_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RequestRenderMaterials {
                    material_ids: args.vec_uuid(ctx, "material_ids", 0)?,
                })
            },
        },
        CommandSpec {
            name: "set_render_materials",
            usage: "<local_id> <face> [clear=false] [normal_map=] [normal_offset=<s,t>] \
                    [normal_repeat=<s,t>] [normal_rotation=] [specular_map=] \
                    [specular_offset=<s,t>] [specular_repeat=<s,t>] [specular_rotation=] \
                    [specular_color=<hex8>] [specular_exponent=] [environment_intensity=] \
                    [diffuse_alpha_mode=] [alpha_mask_cutoff=]",
            build: |args, ctx| {
                let material = if args.bool_or(ctx, "clear", 2, false)? {
                    None
                } else {
                    Some(build_legacy_material(args, ctx)?)
                };
                Ok(Command::SetRenderMaterials {
                    updates: vec![FaceMaterialPut {
                        local_id: args.req_parse(ctx, "local_id", 0, "u32")?,
                        face: args.req_parse(ctx, "face", 1, "u8")?,
                        material,
                    }],
                })
            },
        },
        CommandSpec {
            name: "modify_material_params",
            usage: "object_id=<id> [side=-1] [gltf_json=] [asset_id=]",
            build: |args, ctx| {
                let update = MaterialOverrideUpdate {
                    object_id: args.req_object(ctx, "object_id", 0)?,
                    side: args.parse_or(ctx, "side", 1, "i32", -1)?,
                    gltf_json: args.opt_str(ctx, "gltf_json", 2)?,
                    asset_id: match args.opt_str(ctx, "asset_id", 3)? {
                        Some(value) => Some(args::literal_uuid("asset_id", &value)?),
                        None => None,
                    },
                };
                Ok(Command::ModifyMaterialParams {
                    updates: vec![update],
                })
            },
        },
        CommandSpec {
            name: "request_voice_account",
            usage: "[logout=] [jsep_offer_sdp=] [channel_type=] [channel=] [credentials=] …",
            build: |args, ctx| {
                Ok(Command::RequestVoiceAccount {
                    request: build_voice_request(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "request_parcel_voice_info",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestParcelVoiceInfo),
        },
        CommandSpec {
            name: "send_voice_signaling",
            usage: "<viewer_session> [completed=true] [sdp_mid= sdp_mline_index= candidate=]",
            build: |args, ctx| {
                let mut candidates = Vec::new();
                if let Some(candidate) = args.opt_str(ctx, "candidate", 100)? {
                    candidates.push(sl_proto::IceCandidate {
                        sdp_mid: args.str_or(ctx, "sdp_mid", 101, "")?,
                        sdp_mline_index: args.parse_or(ctx, "sdp_mline_index", 102, "i32", 0)?,
                        candidate,
                    });
                }
                Ok(Command::SendVoiceSignaling {
                    viewer_session: args.req_str(ctx, "viewer_session", 0)?,
                    candidates,
                    completed: args.bool_or(ctx, "completed", 1, true)?,
                })
            },
        },
        CommandSpec {
            name: "request_experience_info",
            usage: "<experience_ids: id,id,…>",
            build: |args, ctx| {
                Ok(Command::RequestExperienceInfo {
                    experience_ids: args
                        .vec_uuid(ctx, "experience_ids", 0)?
                        .into_iter()
                        .map(ExperienceKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "find_experiences",
            // One-based, as the reference's picker numbers its pages.
            usage: "<query> [page=1]",
            build: |args, ctx| {
                Ok(Command::FindExperiences {
                    query: args.req_str(ctx, "query", 0)?,
                    page: args.parse_or(ctx, "page", 1, "i32", 1)?,
                })
            },
        },
        CommandSpec {
            name: "request_experience_permissions",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestExperiencePermissions),
        },
        CommandSpec {
            name: "set_experience_permission",
            usage: "<experience_id> <permission: allow|block|forget>",
            build: |args, ctx| {
                Ok(Command::SetExperiencePermission {
                    experience_id: ExperienceKey::from(args.req_uuid(ctx, "experience_id", 0)?),
                    permission: enum_arg(args, ctx, "permission", 1, parse_experience_permission)?,
                })
            },
        },
        CommandSpec {
            name: "request_owned_experiences",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestOwnedExperiences),
        },
        CommandSpec {
            name: "request_admin_experiences",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestAdminExperiences),
        },
        CommandSpec {
            name: "request_creator_experiences",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestCreatorExperiences),
        },
        CommandSpec {
            name: "request_group_experiences",
            usage: "<group_id>",
            build: |args, ctx| {
                Ok(Command::RequestGroupExperiences {
                    group_id: GroupKey::from(args.req_uuid(ctx, "group_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "request_experience_admin",
            usage: "<experience_id>",
            build: |args, ctx| {
                Ok(Command::RequestExperienceAdmin {
                    experience_id: ExperienceKey::from(args.req_uuid(ctx, "experience_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "request_experience_contributor",
            usage: "<experience_id>",
            build: |args, ctx| {
                Ok(Command::RequestExperienceContributor {
                    experience_id: ExperienceKey::from(args.req_uuid(ctx, "experience_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "update_experience",
            usage: "public_id=<id> [name=] [description=] … [group_id=]",
            build: |args, ctx| {
                Ok(Command::UpdateExperience {
                    update: build_experience_update(args, ctx)?,
                })
            },
        },
        CommandSpec {
            name: "request_region_experiences",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestRegionExperiences),
        },
        CommandSpec {
            name: "set_region_experiences",
            usage: "[allowed=…] [blocked=…] [trusted=…]",
            build: |args, ctx| {
                Ok(Command::SetRegionExperiences {
                    allowed: args
                        .vec_uuid(ctx, "allowed", 0)?
                        .into_iter()
                        .map(ExperienceKey::from)
                        .collect(),
                    blocked: args
                        .vec_uuid(ctx, "blocked", 1)?
                        .into_iter()
                        .map(ExperienceKey::from)
                        .collect(),
                    trusted: args
                        .vec_uuid(ctx, "trusted", 2)?
                        .into_iter()
                        .map(ExperienceKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "query_parcel_experiences",
            usage: "<parcel_id> <experiences: id,id,…>",
            build: |args, ctx| {
                Ok(Command::QueryParcelExperiences {
                    parcel_id: args.req_parse(ctx, "parcel_id", 0, "i32")?,
                    experiences: args
                        .vec_uuid(ctx, "experiences", 1)?
                        .into_iter()
                        .map(ExperienceKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "offer_teleport",
            usage: "<targets: id,id,…> [message]",
            build: |args, ctx| {
                Ok(Command::OfferTeleport {
                    targets: args.vec_agent(ctx, "targets", 0)?,
                    message: args.str_or(ctx, "message", 1, "")?,
                })
            },
        },
        CommandSpec {
            name: "accept_teleport_lure",
            usage: "<lure_id>",
            build: |args, ctx| {
                Ok(Command::AcceptTeleportLure {
                    lure_id: LureId::from(args.req_uuid(ctx, "lure_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "decline_teleport_lure",
            usage: "<from_agent_id> <lure_id>",
            build: |args, ctx| {
                Ok(Command::DeclineTeleportLure {
                    from_agent_id: AgentKey::from(args.req_uuid(ctx, "from_agent_id", 0)?),
                    lure_id: LureId::from(args.req_uuid(ctx, "lure_id", 1)?),
                })
            },
        },
        CommandSpec {
            name: "request_teleport",
            usage: "<to_agent_id> [message]",
            build: |args, ctx| {
                Ok(Command::RequestTeleport {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    message: args.str_or(ctx, "message", 1, "")?,
                })
            },
        },
        CommandSpec {
            name: "give_inventory",
            usage: "<to_agent_id> <item_id> <asset_type-code> <item_name> [transaction_id]",
            build: |args, ctx| {
                Ok(Command::GiveInventory {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    item_id: InventoryKey::from(args.req_uuid(ctx, "item_id", 1)?),
                    asset_type: enum_arg(args, ctx, "asset_type", 2, parse_asset_type)?,
                    item_name: args.str_or(ctx, "item_name", 3, "")?,
                    transaction_id: TransactionId::from(args.uuid_or_nil(
                        ctx,
                        "transaction_id",
                        4,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "give_inventory_folder",
            usage: "<to_agent_id> <folder_id> <folder_name> [transaction_id]",
            build: |args, ctx| {
                Ok(Command::GiveInventoryFolder {
                    to_agent_id: AgentKey::from(args.req_uuid(ctx, "to_agent_id", 0)?),
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 1)?),
                    folder_name: args.str_or(ctx, "folder_name", 2, "")?,
                    transaction_id: TransactionId::from(args.uuid_or_nil(
                        ctx,
                        "transaction_id",
                        3,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "accept_inventory_offer",
            usage: "asset_type=<code> item_id=<id> folder_id=<id> …",
            build: |args, ctx| {
                Ok(Command::AcceptInventoryOffer {
                    offer: build_inventory_offer(args, ctx)?,
                    folder_id: InventoryFolderKey::from(args.req_uuid(ctx, "folder_id", 100)?),
                })
            },
        },
        CommandSpec {
            name: "decline_inventory_offer",
            usage: "asset_type=<code> item_id=<id> trash_folder_id=<id> …",
            build: |args, ctx| {
                Ok(Command::DeclineInventoryOffer {
                    offer: build_inventory_offer(args, ctx)?,
                    trash_folder_id: InventoryFolderKey::from(args.req_uuid(
                        ctx,
                        "trash_folder_id",
                        100,
                    )?),
                })
            },
        },
        CommandSpec {
            name: "start_conference",
            usage: "<session_id> <invitees: id,id,…> [message]",
            build: |args, ctx| {
                Ok(Command::StartConference {
                    session_id: ImSessionId::from(args.req_uuid(ctx, "session_id", 0)?),
                    invitees: args
                        .vec_uuid(ctx, "invitees", 1)?
                        .into_iter()
                        .map(AgentKey::from)
                        .collect(),
                    message: args.str_or(ctx, "message", 2, "")?,
                })
            },
        },
        CommandSpec {
            name: "invite_to_chat_session",
            usage: "<session_id> <invitees: id,id,…>",
            build: |args, ctx| {
                Ok(Command::InviteToChatSession {
                    session_id: ImSessionId::from(args.req_uuid(ctx, "session_id", 0)?),
                    invitees: args
                        .vec_uuid(ctx, "invitees", 1)?
                        .into_iter()
                        .map(AgentKey::from)
                        .collect(),
                })
            },
        },
        CommandSpec {
            name: "send_conference_message",
            usage: "<session_id> <message>",
            build: |args, ctx| {
                Ok(Command::SendConferenceMessage {
                    session_id: ImSessionId::from(args.req_uuid(ctx, "session_id", 0)?),
                    message: args.req_str(ctx, "message", 1)?,
                })
            },
        },
        CommandSpec {
            name: "leave_conference",
            usage: "<session_id>",
            build: |args, ctx| {
                Ok(Command::LeaveConference {
                    session_id: ImSessionId::from(args.req_uuid(ctx, "session_id", 0)?),
                })
            },
        },
        CommandSpec {
            name: "mark_session_read",
            usage: "<direct|group|conference> <id>",
            build: |args, ctx| {
                Ok(Command::MarkSessionRead {
                    session: build_chat_session_kind(args, ctx, 0)?,
                })
            },
        },
        CommandSpec {
            name: "accept_chat_invite",
            usage: "<direct|group|conference> <id>",
            build: |args, ctx| {
                Ok(Command::AcceptChatInvite {
                    session: build_chat_session_kind(args, ctx, 0)?,
                })
            },
        },
        CommandSpec {
            name: "decline_chat_invite",
            usage: "<direct|group|conference> <id>",
            build: |args, ctx| {
                Ok(Command::DeclineChatInvite {
                    session: build_chat_session_kind(args, ctx, 0)?,
                })
            },
        },
        CommandSpec {
            name: "join_session_voice",
            usage: "<direct|group|conference> <id>",
            build: |args, ctx| {
                Ok(Command::JoinSessionVoice {
                    session: build_chat_session_kind(args, ctx, 0)?,
                })
            },
        },
        CommandSpec {
            name: "leave_session_voice",
            usage: "<direct|group|conference> <id>",
            build: |args, ctx| {
                Ok(Command::LeaveSessionVoice {
                    session: build_chat_session_kind(args, ctx, 0)?,
                })
            },
        },
        CommandSpec {
            name: "query_chat_sessions",
            usage: "",
            build: |_args, _ctx| Ok(Command::QueryChatSessions),
        },
        CommandSpec {
            name: "query_chat_history_page",
            usage: "<direct|group|conference> <id> [limit]",
            // The `before` page cursor is opaque (the runtime mints it on a reply),
            // so the REPL always requests the newest page; `limit` defaults to 50.
            build: |args, ctx| {
                Ok(Command::QueryChatHistoryPage {
                    session: build_chat_session_kind(args, ctx, 0)?,
                    before: None,
                    limit: args.parse_or(ctx, "limit", 2, "usize", 50)?,
                })
            },
        },
        CommandSpec {
            name: "transcribe_invitation_line",
            usage: "<direct|group|conference> <id> <from_agent_id> <from_name> <message>",
            // Writes a `conference_invited` event's line to the session's
            // transcript, as a viewer does once it shows the line.
            build: |args, ctx| {
                Ok(Command::TranscribeInvitationLine {
                    session: build_chat_session_kind(args, ctx, 0)?,
                    from_agent_id: args.req_agent(ctx, "from_agent_id", 2)?,
                    from_name: args.req_str(ctx, "from_name", 3)?,
                    message: args.req_str(ctx, "message", 4)?,
                })
            },
        },
        CommandSpec {
            name: "fetch_session_history",
            usage: "<group|conference> <id>",
            // Explicit server-backlog fetch (`ChatSessionRequest` "fetch
            // history"); Second-Life only — on a grid without the cap the
            // command silently degrades. A `direct` kind parses but is ignored
            // by the runtimes (1:1 IM has no server backlog).
            build: |args, ctx| {
                Ok(Command::FetchSessionHistory {
                    kind: build_chat_session_kind(args, ctx, 0)?,
                })
            },
        },
        CommandSpec {
            name: "query_nearby_chat_history_page",
            usage: "[already_shown] [limit]",
            // Recall older nearby (local) chat from the on-disk transcript. The
            // `before` cursor is opaque (minted on a reply), so the REPL always
            // requests the newest un-skipped page; `already_shown` (default 0) skips
            // the newest lines already shown live and `limit` defaults to 50.
            build: |args, ctx| {
                Ok(Command::QueryNearbyChatHistoryPage {
                    already_shown: args.parse_or(ctx, "already_shown", 0, "usize", 0)?,
                    before: None,
                    limit: args.parse_or(ctx, "limit", 1, "usize", 50)?,
                })
            },
        },
        CommandSpec {
            name: "query_friends",
            usage: "",
            build: |_args, _ctx| Ok(Command::QueryFriends),
        },
        CommandSpec {
            name: "retrieve_instant_messages",
            usage: "",
            build: |_args, _ctx| Ok(Command::RetrieveInstantMessages),
        },
        CommandSpec {
            name: "request_offline_messages",
            usage: "",
            build: |_args, _ctx| Ok(Command::RequestOfflineMessages),
        },
        CommandSpec {
            name: "marketplace_merchant_status",
            usage: "",
            build: |_args, _ctx| Ok(Command::MarketplaceMerchantStatus),
        },
        CommandSpec {
            name: "marketplace_listings",
            usage: "",
            build: |_args, _ctx| Ok(Command::MarketplaceListings),
        },
        CommandSpec {
            name: "marketplace_listing",
            usage: "<listing_id>",
            build: |args, ctx| {
                Ok(Command::MarketplaceListing(ListingId(
                    args.req_parse::<u32>(ctx, "listing_id", 0, "a numeric listing id")?,
                )))
            },
        },
        CommandSpec {
            name: "marketplace_create_listing",
            usage: "<name> <listing_folder_id> <version_folder_id> [count_on_hand=0]",
            build: |args, ctx| {
                Ok(Command::MarketplaceCreateListing(CreateListing {
                    name: args.req_str(ctx, "name", 0)?,
                    inventory_info: MarketplaceInventoryInfo {
                        listing_folder_id: InventoryFolderKey::from(args.req_uuid(
                            ctx,
                            "listing_folder_id",
                            1,
                        )?),
                        version_folder_id: InventoryFolderKey::from(args.req_uuid(
                            ctx,
                            "version_folder_id",
                            2,
                        )?),
                        count_on_hand: args.parse_or::<i32>(
                            ctx,
                            "count_on_hand",
                            3,
                            "a stock count",
                            0,
                        )?,
                    },
                }))
            },
        },
        CommandSpec {
            name: "marketplace_update_listing",
            usage: "<listing_id> <is_listed> <listing_folder_id> <version_folder_id> [count_on_hand=0]",
            build: |args, ctx| {
                Ok(Command::MarketplaceUpdateListing(UpdateListing {
                    id: ListingId(args.req_parse::<u32>(
                        ctx,
                        "listing_id",
                        0,
                        "a numeric listing id",
                    )?),
                    is_listed: args.req_bool(ctx, "is_listed", 1)?,
                    inventory_info: MarketplaceInventoryInfo {
                        listing_folder_id: InventoryFolderKey::from(args.req_uuid(
                            ctx,
                            "listing_folder_id",
                            2,
                        )?),
                        version_folder_id: InventoryFolderKey::from(args.req_uuid(
                            ctx,
                            "version_folder_id",
                            3,
                        )?),
                        count_on_hand: args.parse_or::<i32>(
                            ctx,
                            "count_on_hand",
                            4,
                            "a stock count",
                            0,
                        )?,
                    },
                }))
            },
        },
        CommandSpec {
            name: "marketplace_associate_listing",
            usage: "<listing_id> <listing_folder_id> <version_folder_id>",
            build: |args, ctx| {
                Ok(Command::MarketplaceAssociateListing(AssociateInventory {
                    id: ListingId(args.req_parse::<u32>(
                        ctx,
                        "listing_id",
                        0,
                        "a numeric listing id",
                    )?),
                    inventory_info: MarketplaceAssociateInventoryInfo {
                        listing_folder_id: InventoryFolderKey::from(args.req_uuid(
                            ctx,
                            "listing_folder_id",
                            1,
                        )?),
                        version_folder_id: InventoryFolderKey::from(args.req_uuid(
                            ctx,
                            "version_folder_id",
                            2,
                        )?),
                    },
                }))
            },
        },
        CommandSpec {
            name: "marketplace_delete_listing",
            usage: "<listing_id>",
            build: |args, ctx| {
                Ok(Command::MarketplaceDeleteListing(ListingId(
                    args.req_parse::<u32>(ctx, "listing_id", 0, "a numeric listing id")?,
                )))
            },
        },
        CommandSpec {
            name: "currency_quote",
            usage: "<amount> [language=en]",
            build: |args, ctx| {
                Ok(Command::EconomyHelper(
                    sl_proto::EconomyCall::CurrencyQuote {
                        amount: args.req_parse::<i32>(ctx, "amount", 0, "an L$ amount")?,
                        language: args.str_or(ctx, "language", 1, "en")?,
                    },
                ))
            },
        },
        CommandSpec {
            name: "buy_currency",
            usage: "<amount> <confirm> [estimated_cost] [password] [language=en]",
            build: |args, ctx| {
                Ok(Command::EconomyHelper(sl_proto::EconomyCall::BuyCurrency {
                    amount: args.req_parse::<i32>(ctx, "amount", 0, "an L$ amount")?,
                    confirm: args.req_str(ctx, "confirm", 1)?,
                    estimated_cost: args.opt_parse::<i32>(
                        ctx,
                        "estimated_cost",
                        2,
                        "a US-cent amount",
                    )?,
                    estimated_local_cost: None,
                    password: args.opt_str(ctx, "password", 3)?,
                    language: args.str_or(ctx, "language", 4, "en")?,
                }))
            },
        },
        CommandSpec {
            name: "preflight_buy_land",
            usage: "<billable_area> [currency_buy=0] [language=en]",
            build: |args, ctx| {
                Ok(Command::EconomyHelper(
                    sl_proto::EconomyCall::PreflightBuyLand {
                        billable_area: args.req_parse::<i32>(
                            ctx,
                            "billable_area",
                            0,
                            "square metres",
                        )?,
                        currency_buy: args.parse_or::<i32>(
                            ctx,
                            "currency_buy",
                            1,
                            "an L$ amount",
                            0,
                        )?,
                        language: args.str_or(ctx, "language", 2, "en")?,
                    },
                ))
            },
        },
        CommandSpec {
            name: "buy_land_prep",
            usage: "<billable_area> <confirm> [currency_buy=0] [level_id] [password] [language=en]",
            build: |args, ctx| {
                Ok(Command::EconomyHelper(sl_proto::EconomyCall::BuyLandPrep {
                    billable_area: args.req_parse::<i32>(
                        ctx,
                        "billable_area",
                        0,
                        "square metres",
                    )?,
                    confirm: Some(args.req_str(ctx, "confirm", 1)?),
                    currency_buy: args.parse_or::<i32>(
                        ctx,
                        "currency_buy",
                        2,
                        "an L$ amount",
                        0,
                    )?,
                    level_id: args.opt_str(ctx, "level_id", 3)?,
                    estimated_cost: None,
                    estimated_local_cost: None,
                    password: args.opt_str(ctx, "password", 4)?,
                    language: args.str_or(ctx, "language", 5, "en")?,
                }))
            },
        },
        CommandSpec {
            name: "logout",
            usage: "",
            build: |_args, _ctx| Ok(Command::Logout),
        },
    ]
}

/// Parse a [`GroupRoleUpdateType`](sl_proto::GroupRoleUpdateType) from its name
/// or wire code.
fn parse_group_role_update_type(
    field: &str,
    value: &str,
) -> Result<sl_proto::GroupRoleUpdateType, ReplError> {
    use sl_proto::GroupRoleUpdateType;
    Ok(match norm(value).as_str() {
        "noupdate" | "0" => GroupRoleUpdateType::NoUpdate,
        "updatedata" | "1" => GroupRoleUpdateType::UpdateData,
        "updatepowers" | "2" => GroupRoleUpdateType::UpdatePowers,
        "updateall" | "3" => GroupRoleUpdateType::UpdateAll,
        "create" | "4" => GroupRoleUpdateType::Create,
        "delete" | "5" => GroupRoleUpdateType::Delete,
        _ => return Err(invalid(field, value, "role update type")),
    })
}

/// Parse a [`ClickAction`](sl_proto::ClickAction) from its name or wire code.
fn parse_click_action(field: &str, value: &str) -> Result<sl_proto::ClickAction, ReplError> {
    use sl_proto::ClickAction;
    Ok(match norm(value).as_str() {
        "touch" => ClickAction::Touch,
        "sit" => ClickAction::Sit,
        "buy" => ClickAction::Buy,
        "pay" => ClickAction::Pay,
        "open" => ClickAction::Open,
        "play" => ClickAction::Play,
        "openmedia" => ClickAction::OpenMedia,
        "zoom" => ClickAction::Zoom,
        "disabled" => ClickAction::Disabled,
        "ignore" => ClickAction::Ignore,
        _ => ClickAction::from_code(
            value
                .parse::<u8>()
                .ok()
                .ok_or_else(|| invalid(field, value, "click action"))?,
        ),
    })
}

/// Parse an optional `(start, end)` byte range from the `start`/`end` keywords.
fn byte_range(args: &Args, ctx: &dyn ReplContext) -> Result<Option<(u32, u32)>, ReplError> {
    match (
        args.opt_str(ctx, "start", 200)?,
        args.opt_str(ctx, "end", 201)?,
    ) {
        (Some(start), Some(end)) => Ok(Some((
            args::literal::<u32>("start", &start, "u32")?,
            args::literal::<u32>("end", &end, "u32")?,
        ))),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use sl_proto::CircuitProbe;
    use sl_proto::{
        AbuseReportType, AgentKey, AgentPreferences, AssetKey, AssetType, AvatarRenderReport,
        ChatChannel, ChatType, CircuitId, ClockStyle, Command, ControlFlags, DirFindFlags,
        DirectoryVisibility, EjectAction, EstateAccessScope, EventId, FolderType, FreezeAction,
        FriendRights, GroupKey, InventoryFolderKey, InventoryItemOrFolderKey, InventoryKey,
        InventoryType, LandBrushAction, LandBrushSize, LandEdit, LandStatReportType, LindenAmount,
        MapItemType, Maturity, MovementMode, ObjectBuyItem, ObjectKey, OwnerKey,
        ReflectionProbeFlags, RegionDebugUpdate, RegionHandle, RegionLocalObjectId,
        RegionLocalParcelId, RegionTerrainUpdate, RenderMaterialRef, SaleType, ScopedObjectId,
        ScopedParcelId, ScriptPermissions, SimWideDeleteFlags, StartLocationSlot, TaskInventoryKey,
        TerraformArea, TextureKey, TimestampFormat, TransactionId, Uuid,
    };

    use pretty_assertions::assert_eq;

    use super::Registry;
    use crate::context::{NoContext, ReplContext};
    use crate::error::ReplError;
    use crate::parse::{ReplAction, parse_line};

    /// A [`ReplContext`] backed by a fixed placeholder map.
    struct MapContext(BTreeMap<String, String>);

    impl ReplContext for MapContext {
        fn resolve_placeholder(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
    }

    /// A test UUID (nil on a malformed literal, which the tests never pass).
    fn uuid(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap_or_else(|_unused| Uuid::nil())
    }

    /// Whether two `f32` slices agree elementwise within one epsilon — the
    /// float comparison the terrain-array tests need without an exact `==`.
    fn close(left: &[f32], right: &[f32]) -> bool {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(one, other)| (one - other).abs() <= f32::EPSILON)
    }

    /// Parse and build a command line against `ctx`.
    fn build_ctx(line: &str, ctx: &dyn ReplContext) -> Result<Command, ReplError> {
        match parse_line(line) {
            Ok(Some(ReplAction::Command(pending))) => Registry::new().build(&pending, ctx),
            Ok(_) => Err(ReplError::UnknownCommand("not-a-command".to_owned())),
            Err(error) => Err(error),
        }
    }

    /// Parse and build a command line with no placeholder context.
    fn build(line: &str) -> Result<Command, ReplError> {
        build_ctx(line, &NoContext)
    }

    /// The fixed circuit the scoped-id tests build their commands against.
    const TEST_CIRCUIT: CircuitId = CircuitId::new(7);

    /// A [`ReplContext`] that resolves no placeholders but reports a fixed
    /// [`CircuitId`], so object/parcel commands scope their region-local ids.
    struct CircuitContext;

    impl ReplContext for CircuitContext {
        fn resolve_placeholder(&self, _name: &str) -> Option<String> {
            None
        }

        fn current_circuit_id(&self) -> Option<CircuitId> {
            Some(TEST_CIRCUIT)
        }
    }

    /// Parse and build a command line against a fixed-circuit context.
    fn build_scoped(line: &str) -> Result<Command, ReplError> {
        build_ctx(line, &CircuitContext)
    }

    const ONE: &str = "11111111-1111-1111-1111-111111111111";
    const TWO: &str = "22222222-2222-2222-2222-222222222222";

    #[test]
    fn every_spec_name_is_unique_and_resolvable() {
        let registry = Registry::new();
        let mut seen = std::collections::BTreeSet::new();
        for spec in registry.specs() {
            assert!(
                seen.insert(spec.name),
                "duplicate command name {}",
                spec.name
            );
            assert!(registry.spec(spec.name).is_some());
        }
    }

    /// The error a line with arguments its command never reads must give.
    fn unread(command: &str, unread: &[&str]) -> Option<ReplError> {
        Some(ReplError::UnreadArgs {
            command: command.to_owned(),
            unread: unread.iter().map(|arg| (*arg).to_owned()).collect(),
        })
    }

    /// A misspelled keyword is refused, not ignored: `knd=` used to send the
    /// default `kind`, a **gift**, instead of the payment the line asked for.
    #[test]
    fn a_misspelled_keyword_is_refused() {
        let dest = "11111111-1111-1111-1111-111111111111";
        assert_eq!(
            build(&format!("send_money_transfer {dest} 10 knd=payobject")).err(),
            unread("send_money_transfer", &["knd=payobject"])
        );
        assert!(matches!(
            build(&format!("send_money_transfer {dest} 10 kind=payobject")),
            Ok(Command::SendMoneyTransfer {
                kind: sl_proto::MoneyTransactionType::PayObject,
                payee: sl_proto::MoneyPayee::Object,
                ..
            })
        ));
        assert!(matches!(
            build(&format!("send_money_transfer {dest} 10 payee=group")),
            Ok(Command::SendMoneyTransfer {
                kind: sl_proto::MoneyTransactionType::Gift,
                payee: sl_proto::MoneyPayee::Group,
                ..
            })
        ));
    }

    /// A key that picks a branch it then does not read is refused too:
    /// `cleared=3` used to take the "any other key" branch and set a default
    /// media entry on face 0 instead of clearing three faces.
    #[test]
    fn a_keyword_no_branch_reads_is_refused() {
        let object = "11111111-1111-1111-1111-111111111111";
        assert_eq!(
            build(&format!("set_object_media {object} cleared=3")).err(),
            unread("set_object_media", &["cleared=3"])
        );
        assert!(matches!(
            build(&format!("set_object_media {object} clear=3")),
            Ok(Command::SetObjectMedia { faces, .. }) if faces == vec![None, None, None]
        ));
    }

    /// More positionals than a command takes are refused, named as typed.
    #[test]
    fn a_surplus_positional_is_refused() {
        assert_eq!(
            build("request_parcel_properties 0 0 256 256 0 false extra").err(),
            unread("request_parcel_properties", &["extra"])
        );
        assert_eq!(
            build("request_region_info now").err(),
            unread("request_region_info", &["now"])
        );
    }

    /// A variadic positional list reads every token from its start on, so a
    /// long list is not mistaken for surplus.
    #[test]
    fn a_variadic_list_reads_every_token() {
        let ids = [
            "11111111-1111-1111-1111-111111111111",
            "22222222-2222-2222-2222-222222222222",
            "33333333-3333-3333-3333-333333333333",
        ];
        assert!(matches!(
            build(&format!("request_avatar_names {}", ids.join(" "))),
            Ok(Command::RequestAvatarNames(names)) if names.len() == 3
        ));
    }

    #[test]
    fn string_and_enum_by_name_and_i32() {
        assert!(matches!(
            build(r#"chat "hi there" shout 5"#),
            Ok(Command::Chat { message, chat_type: ChatType::Shout, channel: ChatChannel(5) }) if message == "hi there"
        ));
    }

    #[test]
    fn bool_argument() {
        assert!(matches!(build("typing true"), Ok(Command::Typing(true))));
    }

    #[test]
    fn signed_integer_argument() {
        assert!(matches!(
            build("restart_region -1"),
            Ok(Command::RestartRegion { seconds: -1 })
        ));
    }

    #[test]
    fn unsigned_integer_argument() {
        assert!(matches!(
            build_scoped("touch_object 42"),
            Ok(Command::TouchObject {
                local_id: ScopedObjectId {
                    circuit: TEST_CIRCUIT,
                    id: RegionLocalObjectId(42)
                },
                surface: None,
            })
        ));
    }

    #[test]
    fn u64_argument() {
        assert!(matches!(
            build("teleport 123456789 <1,2,3> <0,0,0>"),
            Ok(Command::Teleport {
                region_handle: RegionHandle(123_456_789),
                ..
            })
        ));
    }

    #[test]
    fn f32_argument() {
        assert!(matches!(
            build("set_draw_distance 128.5"),
            Ok(Command::SetDrawDistance(d)) if d.meters().to_bits() == f64::from(128.5_f32).to_bits()
        ));
    }

    #[test]
    fn f64_argument() {
        assert!(matches!(
            build("autopilot 1.5 2.0 3.0"),
            Ok(Command::Autopilot { global_x, .. }) if global_x.to_bits() == 1.5_f64.to_bits()
        ));
    }

    #[test]
    fn i8_argument() {
        assert!(matches!(
            build(&format!("create_inventory_folder {ONE} {TWO} -1 Stuff")),
            Ok(Command::CreateInventoryFolder {
                folder_type: FolderType::None,
                ..
            })
        ));
    }

    #[test]
    fn u8_argument() {
        assert!(matches!(
            build(&format!(
                "navigate_object_media {ONE} 3 http://example.test"
            )),
            Ok(Command::NavigateObjectMedia { face: 3, .. })
        ));
    }

    #[test]
    fn uuid_argument() {
        assert!(matches!(
            build(&format!("delete_pick {ONE}")),
            Ok(Command::DeletePick(id)) if id.uuid() == uuid(ONE)
        ));
    }

    #[test]
    fn vector_argument() {
        assert!(matches!(
            build(&format!("sit {ONE} <1,2,3>")),
            Ok(Command::Sit { offset, .. })
                if offset.x.to_bits() == 1.0_f32.to_bits() && offset.z.to_bits() == 3.0_f32.to_bits()
        ));
    }

    #[test]
    fn rotation_argument() {
        assert!(matches!(
            build("set_rotation <0,0,0,1> <0,0,0,1>"),
            Ok(Command::SetRotation { body, .. }) if body.s.to_bits() == 1.0_f32.to_bits()
        ));
    }

    #[test]
    fn vec_uuid_argument() {
        assert!(matches!(
            build(&format!("fetch_inventory_folders {ONE},{TWO}")),
            Ok(Command::FetchInventoryFolders(ids)) if ids.len() == 2
        ));
    }

    #[test]
    fn vec_u32_argument() {
        assert!(matches!(
            build_scoped("request_objects 1,2,3"),
            Ok(Command::RequestObjects { local_ids }) if local_ids.len() == 3
        ));
    }

    #[test]
    fn enum_by_numeric_code() {
        assert!(matches!(
            build("request_map_items 7"),
            Ok(Command::RequestMapItems {
                item_type: MapItemType::LandForSale,
                ..
            })
        ));
    }

    #[test]
    fn request_map_layer_takes_no_args() {
        assert!(matches!(
            build("request_map_layer"),
            Ok(Command::RequestMapLayer)
        ));
    }

    #[test]
    fn abuse_report_parses_summary_and_abuser() {
        assert!(matches!(
            build(&format!("send_abuse_report Griefing {ONE} TestRegion 66 bug")),
            Ok(Command::SendAbuseReport(report))
                if report.summary == "Griefing"
                    && report.abuser_id == uuid(ONE)
                    && report.abuse_region_name
                        == sl_proto::region_name_from_wire("region_name", "TestRegion").ok().flatten()
                    && report.category == 66
                    && report.report_type == AbuseReportType::Bug
        ));
    }

    #[test]
    fn abuse_report_caps_uses_caps_command() {
        assert!(matches!(
            build("send_abuse_report_caps Griefing"),
            Ok(Command::SendAbuseReportViaCaps { report, screenshot: None })
                if report.summary == "Griefing"
        ));
    }

    #[test]
    fn abuse_report_caps_parses_screenshot() {
        assert!(matches!(
            build("send_abuse_report_caps Griefing screenshot=deadbeef"),
            Ok(Command::SendAbuseReportViaCaps { report, screenshot: Some(bytes) })
                if report.summary == "Griefing" && bytes == [0xde, 0xad, 0xbe, 0xef]
        ));
    }

    /// The five fields the reference viewer fills in for the reporter are
    /// keyword-only: reachable by name, never by position (a report whose
    /// summary happens to be the hundredth token must not set `details`).
    #[test]
    fn abuse_report_parses_the_keyword_only_fields() {
        assert!(matches!(
            build(&format!(
                "send_abuse_report Griefing details=he+kept+pushing+me \
                 version_string=sl-repl/0.1 screenshot_id={ONE} \
                 abuse_region_id={TWO} check_flags=3"
            )),
            Ok(Command::SendAbuseReport(report))
                if report.summary == "Griefing"
                    && report.details == "he+kept+pushing+me"
                    && report.version_string == "sl-repl/0.1"
                    && report.screenshot_id == uuid(ONE)
                    && report.abuse_region_id == uuid(TWO)
                    && report.check_flags == 3
        ));
        // Unset, they keep the empty/nil defaults the grid expects.
        assert!(matches!(
            build("send_abuse_report_caps Griefing"),
            Ok(Command::SendAbuseReportViaCaps { report, .. })
                if report.details.is_empty()
                    && report.version_string.is_empty()
                    && report.screenshot_id.is_nil()
                    && report.abuse_region_id.is_nil()
                    && report.check_flags == 0
        ));
    }

    #[test]
    fn postcard_parses_asset_and_recipient() {
        assert!(matches!(
            build(&format!("send_postcard {ONE} friend@example.com Subject")),
            Ok(Command::SendPostcard(postcard))
                if postcard.asset_id == uuid(ONE)
                    && postcard.to == "friend@example.com"
                    && postcard.subject == "Subject"
        ));
    }

    #[test]
    fn code_enum_accepts_name() {
        // `asset_type` was a code-only enum; it now also accepts its name
        // (underscores optional), with the numeric code still working.
        assert!(matches!(
            build(&format!("fetch_asset {ONE} texture")),
            Ok(Command::FetchAsset {
                asset_type: AssetType::Texture,
                ..
            })
        ));
        assert!(matches!(
            build(&format!("fetch_asset {ONE} lsl_text")),
            Ok(Command::FetchAsset {
                asset_type: AssetType::ScriptText,
                ..
            })
        ));
        assert!(matches!(
            build(&format!("fetch_asset {ONE} 0")),
            Ok(Command::FetchAsset {
                asset_type: AssetType::Texture,
                ..
            })
        ));
    }

    #[test]
    fn flag_newtype_argument() {
        assert!(matches!(
            build(&format!("grant_user_rights {ONE} 3")),
            Ok(Command::GrantUserRights {
                rights: FriendRights(3),
                ..
            })
        ));
    }

    #[test]
    fn control_flags_from_bits() {
        assert!(matches!(
            build("set_controls 8192"),
            Ok(Command::SetControls(flags)) if flags.bits() == ControlFlags::FLY.bits()
        ));
    }

    #[test]
    fn hex_bytes_argument() {
        assert!(matches!(
            build("upload_baked_texture data=deadbeef"),
            Ok(Command::UploadBakedTexture { data }) if data == vec![0xde, 0xad, 0xbe, 0xef]
        ));
    }

    #[test]
    fn record_list_argument() {
        assert!(matches!(
            build(&format!("set_animations {ONE}:true,{TWO}:false")),
            Ok(Command::SetAnimations(pairs)) if pairs.len() == 2
        ));
    }

    #[test]
    fn activate_gestures_pairs() {
        let one = Uuid::parse_str(ONE).ok();
        let two = Uuid::parse_str(TWO).ok();
        assert!(matches!(
            build(&format!("activate_gestures {ONE}:{TWO}")),
            Ok(Command::ActivateGestures { gestures })
                if gestures.first().map(|g| g.item_id) == one.map(InventoryKey::from)
                    && gestures.first().map(|g| g.asset_id) == two
        ));
    }

    #[test]
    fn deactivate_gestures_uuid_list() {
        assert!(matches!(
            build(&format!("deactivate_gestures {ONE},{TWO}")),
            Ok(Command::DeactivateGestures { item_ids }) if item_ids.len() == 2
        ));
    }

    #[test]
    fn set_always_run_mode() {
        assert!(matches!(
            build("set_always_run run"),
            Ok(Command::SetAlwaysRun {
                mode: MovementMode::AlwaysRun
            })
        ));
        assert!(matches!(
            build("set_always_run walk"),
            Ok(Command::SetAlwaysRun {
                mode: MovementMode::Walk
            })
        ));
        // The legacy boolean spelling still parses.
        assert!(matches!(
            build("set_always_run true"),
            Ok(Command::SetAlwaysRun {
                mode: MovementMode::AlwaysRun
            })
        ));
    }

    #[test]
    fn pause_resume_agent_no_args() {
        assert!(matches!(build("pause_agent"), Ok(Command::PauseAgent)));
        assert!(matches!(build("resume_agent"), Ok(Command::ResumeAgent)));
    }

    #[test]
    fn release_script_controls_no_args() {
        assert!(matches!(
            build("release_script_controls"),
            Ok(Command::ReleaseScriptControls)
        ));
    }

    #[test]
    fn query_script_permissions_no_args() {
        assert!(matches!(
            build("query_script_permissions"),
            Ok(Command::QueryScriptPermissions)
        ));
    }

    #[test]
    fn set_agent_fov_radians() {
        assert!(matches!(
            build("set_agent_fov 1.25"),
            Ok(Command::SetAgentFov { vertical_angle }) if vertical_angle.to_bits() == 1.25_f32.to_bits()
        ));
    }

    #[test]
    fn set_agent_size_dimensions() {
        assert!(matches!(
            build("set_agent_size 768 1024"),
            Ok(Command::SetAgentSize {
                height: 768,
                width: 1024
            })
        ));
    }

    #[test]
    fn keyword_struct_fields() {
        assert!(matches!(
            build(r#"create_group name="My Group" open_enrollment=true"#),
            Ok(Command::CreateGroup(params))
                if params.name == "My Group" && params.open_enrollment
        ));
    }

    #[test]
    fn link_inventory_item_parses_item_link() {
        assert!(matches!(
            build(&format!("link_inventory_item {ONE} {TWO} link_type=24 inv_type=10 name=Link")),
            Ok(Command::LinkInventoryItem(link))
                if link.folder_id.uuid() == uuid(ONE)
                    && matches!(link.linked_id, InventoryItemOrFolderKey::Item(item) if item.uuid() == uuid(TWO))
                    && link.link_type == AssetType::Other(24)
                    && link.inv_type == InventoryType::Script
                    && link.name == "Link"
        ));
    }

    #[test]
    fn link_inventory_item_parses_folder_link() {
        assert!(matches!(
            build(&format!("link_inventory_item {ONE} {TWO} folder_link=true")),
            Ok(Command::LinkInventoryItem(link))
                if matches!(link.linked_id, InventoryItemOrFolderKey::Folder(folder) if folder.uuid() == uuid(TWO))
        ));
    }

    #[test]
    fn update_group_info_parses() {
        assert!(matches!(
            build(&format!("update_group_info group_id={ONE} charter=hi membership_fee=42 mature_publish=true")),
            Ok(Command::UpdateGroupInfo(params))
                if params.group_id.uuid() == uuid(ONE)
                    && params.charter == "hi"
                    && params.membership_fee == LindenAmount(42)
                    && params.mature_publish
        ));
    }

    #[test]
    fn update_group_title_parses() {
        assert!(matches!(
            build(&format!("update_group_title {ONE} {TWO}")),
            Ok(Command::UpdateGroupTitle { group_id, title_role_id })
                if group_id.uuid() == uuid(ONE) && title_role_id.uuid() == uuid(TWO)
        ));
    }

    #[test]
    fn teleport_via_landmark_parses_asset_and_home() {
        assert!(matches!(
            build(&format!("teleport_via_landmark {ONE}")),
            Ok(Command::TeleportViaLandmark { landmark: Some(id) }) if id == AssetKey::from(uuid(ONE))
        ));
        // No argument means a home teleport (nil landmark).
        assert!(matches!(
            build("teleport_via_landmark"),
            Ok(Command::TeleportViaLandmark { landmark: None })
        ));
    }

    #[test]
    fn set_start_location_parses_slot_and_vectors() {
        assert!(matches!(
            build("set_start_location home <64,96,25> <1,0,0>"),
            Ok(Command::SetStartLocation { slot, position, look_at })
                if slot == StartLocationSlot::Home
                    && position.x().to_bits() == 64.0_f32.to_bits()
                    && position.y().to_bits() == 96.0_f32.to_bits()
                    && look_at.x.to_bits() == 1.0_f32.to_bits()
        ));
    }

    #[test]
    fn set_velocity_interpolation_parses() {
        assert!(matches!(
            build("set_velocity_interpolation true"),
            Ok(Command::SetVelocityInterpolation { enabled: true })
        ));
        assert!(matches!(
            build("set_velocity_interpolation false"),
            Ok(Command::SetVelocityInterpolation { enabled: false })
        ));
    }

    #[test]
    fn update_user_info_parses_flag_and_visibility() {
        assert!(matches!(
            build("update_user_info true hidden"),
            Ok(Command::UpdateUserInfo {
                im_via_email: true,
                directory_visibility: DirectoryVisibility::Hidden,
            })
        ));
    }

    #[test]
    fn trigger_sound_parses_asset_gain_handle_and_position() {
        assert!(matches!(
            build(&format!("trigger_sound {ONE} 0.5 1000 <64,96,25>")),
            Ok(Command::TriggerSound { sound, gain, region_handle, position })
                if sound == AssetKey::from(uuid(ONE))
                    && gain.to_bits() == 0.5_f32.to_bits()
                    && region_handle == RegionHandle(1000)
                    && position.x().to_bits() == 64.0_f32.to_bits()
        ));
    }

    #[test]
    fn eject_user_parses_target_and_ban_flag() {
        assert!(matches!(
            build(&format!("eject_user {ONE} true")),
            Ok(Command::EjectUser { target, action: EjectAction::EjectAndBan, region: None })
                if target == AgentKey::from(uuid(ONE))
        ));
        assert!(matches!(
            build(&format!("eject_user {ONE} region=1000")),
            Ok(Command::EjectUser {
                action: EjectAction::Eject,
                region: Some(RegionHandle(1000)),
                ..
            })
        ));
        // The ban flag defaults to a plain eject.
        assert!(matches!(
            build(&format!("eject_user {ONE}")),
            Ok(Command::EjectUser {
                action: EjectAction::Eject,
                ..
            })
        ));
    }

    #[test]
    fn ban_from_estate_parses_scope_and_targets() {
        assert!(matches!(
            build(&format!("ban_from_estate managed {ONE}")),
            Ok(Command::BanFromEstate { targets, scope: EstateAccessScope::ManagedEstates })
                if targets == vec![AgentKey::from(uuid(ONE))]
        ));
    }

    #[test]
    fn freeze_user_parses_target_and_unfreeze_flag() {
        assert!(matches!(
            build(&format!("freeze_user {ONE}")),
            Ok(Command::FreezeUser { target, action: FreezeAction::Freeze, region: None })
                if target == AgentKey::from(uuid(ONE))
        ));
        assert!(matches!(
            build(&format!("freeze_user {ONE} true")),
            Ok(Command::FreezeUser {
                action: FreezeAction::Unfreeze,
                ..
            })
        ));
    }

    #[test]
    fn sim_wide_deletes_parses_owner_and_flags() {
        assert!(matches!(
            build(&format!("sim_wide_deletes {ONE} true false true")),
            Ok(Command::SimWideDeletes {
                owner,
                flags: SimWideDeleteFlags {
                    others_land_only: true,
                    always_return_objects: false,
                    scripted_only: true,
                },
            }) if owner == AgentKey::from(uuid(ONE))
        ));
    }

    #[test]
    fn god_update_region_info_parses_region_params() {
        assert!(matches!(
            build("god_update_region_info \"Da Boom\" 1 1 7 1.0 5 -1 1001"),
            Ok(Command::GodUpdateRegionInfo { update })
                if update.sim_name.as_ref() == "Da Boom"
                    && update.estate_id == 1
                    && update.region_flags == sl_proto::RegionFlags::from_bits(7)
                    && update.price_per_meter == 5
                    && update.redirect_grid_x == -1
                    && update.redirect_grid_y == 1001
        ));
    }

    #[test]
    fn request_godlike_powers_parses_flag() {
        assert!(matches!(
            build("request_godlike_powers true"),
            Ok(Command::RequestGodlikePowers { godlike: true })
        ));
    }

    #[test]
    fn parcel_god_force_owner_parses_parcel_and_owner() {
        assert!(matches!(
            build_scoped(&format!("parcel_god_force_owner 12 {ONE}")),
            Ok(Command::ParcelGodForceOwner {
                parcel: ScopedParcelId { circuit: TEST_CIRCUIT, id: RegionLocalParcelId(12) },
                owner,
            }) if owner == OwnerKey::Agent(AgentKey::from(uuid(ONE)))
        ));
    }

    #[test]
    fn parcel_god_mark_as_content_parses_parcel() {
        assert!(matches!(
            build_scoped("parcel_god_mark_as_content 7"),
            Ok(Command::ParcelGodMarkAsContent {
                parcel: ScopedParcelId {
                    circuit: TEST_CIRCUIT,
                    id: RegionLocalParcelId(7)
                },
            })
        ));
    }

    #[test]
    fn event_god_delete_parses_event_and_query() {
        assert!(matches!(
            build(&format!("event_god_delete 99 {ONE} \"music fest\" 32 10")),
            Ok(Command::EventGodDelete { event, query_text, flags, query_start, .. })
                if event == EventId::new(99)
                    && query_text == "music fest"
                    && flags == DirFindFlags::from_bits(32)
                    && query_start == 10
        ));
    }

    #[test]
    fn state_save_defaults_to_empty_filename() {
        assert!(matches!(
            build("state_save"),
            Ok(Command::StateSave { filename }) if filename.is_empty()
        ));
    }

    #[test]
    fn viewer_start_auction_parses_parcel_and_snapshot() {
        assert!(matches!(
            build_scoped(&format!("viewer_start_auction 5 {ONE}")),
            Ok(Command::ViewerStartAuction {
                parcel: ScopedParcelId { circuit: TEST_CIRCUIT, id: RegionLocalParcelId(5) },
                snapshot: Some(snapshot),
            }) if snapshot == TextureKey::from(uuid(ONE))
        ));
        // No snapshot argument leaves it unset (the wire sentinel is a nil id).
        assert!(matches!(
            build_scoped("viewer_start_auction 5"),
            Ok(Command::ViewerStartAuction { snapshot: None, .. })
        ));
    }

    #[test]
    fn set_object_extra_params_parses_remaining_subtypes() {
        assert!(matches!(
            build_scoped(&format!(
                "set_object_extra_params 9 projector_texture={ONE} projector_params=<1,2,3> \
                 extended_mesh_flags=1 reflection_probe=true probe_ambiance=0.5 \
                 probe_clip_distance=4 probe_flags=1 material_faces=0,2 material_ids={ONE},{TWO}"
            )),
            Ok(Command::SetObjectExtraParams { params, .. })
                if params.light_image.as_ref().is_some_and(|image|
                        image.texture == TextureKey::from(uuid(ONE))
                            && image.params.x.to_bits() == 1.0_f32.to_bits())
                    && params.extended_mesh.is_some_and(|mesh| mesh.flags == 1)
                    && params.reflection_probe.is_some_and(|probe|
                        probe.clip_distance.to_bits() == 4.0_f32.to_bits()
                            && probe.flags == ReflectionProbeFlags::from_bits(1))
                    && params.render_material == [
                        RenderMaterialRef { face: 0, material_id: uuid(ONE) },
                        RenderMaterialRef { face: 2, material_id: uuid(TWO) },
                    ]
        ));
    }

    #[test]
    fn set_object_extra_params_rejects_mismatched_material_lists() {
        assert!(matches!(
            build_scoped(&format!(
                "set_object_extra_params 9 material_faces=0,1 material_ids={ONE}"
            )),
            Err(ReplError::InvalidArg { .. })
        ));
    }

    #[test]
    fn placeholder_resolution_at_build_time() {
        let mut map = BTreeMap::new();
        drop(map.insert("self".to_owned(), ONE.to_owned()));
        let ctx = MapContext(map);
        assert!(matches!(
            build_ctx("delete_pick $self", &ctx),
            Ok(Command::DeletePick(id)) if id.uuid() == uuid(ONE)
        ));
    }

    #[test]
    fn unknown_command_errors() {
        assert!(matches!(
            build("frobnicate"),
            Err(ReplError::UnknownCommand(_))
        ));
    }

    #[test]
    fn send_is_not_supported() {
        assert!(matches!(
            build("send"),
            Err(ReplError::NotSupported("send", _))
        ));
    }

    #[test]
    fn missing_required_argument_errors() {
        assert!(matches!(build("sit"), Err(ReplError::MissingArg { .. })));
    }

    #[test]
    fn buy_object_parses_records() {
        assert!(matches!(
            build(&format!("buy_object {ONE} {TWO} 99:copy:250")),
            Ok(Command::BuyObject { objects, .. })
                if matches!(
                    objects.first(),
                    Some(ObjectBuyItem { local_id: RegionLocalObjectId(99), sale_type: SaleType::Copy, sale_price: LindenAmount(250) })
                )
        ));
    }

    #[test]
    fn request_object_properties_family_keyword_flags() {
        assert!(matches!(
            build(&format!("request_object_properties_family {ONE} request_flags=4")),
            Ok(Command::RequestObjectPropertiesFamily { request_flags: 4, object_id })
                if object_id == ObjectKey::from(uuid(ONE))
        ));
    }

    #[test]
    fn spin_object_update_parses_rotation() {
        assert!(matches!(
            build(&format!("spin_object_update {ONE} <0,0,0,1>")),
            Ok(Command::SpinObjectUpdate { object_id, .. }) if object_id == ObjectKey::from(uuid(ONE))
        ));
    }

    #[test]
    fn rez_object_from_notecard_parses() {
        assert!(matches!(
            build(&format!("rez_object_from_notecard {ONE} <1,2,3> <4,5,6> {TWO}")),
            Ok(Command::RezObjectFromNotecard { rez })
                if rez.notecard_item_id == InventoryKey::from(uuid(ONE))
                    && rez.item_ids == vec![InventoryKey::from(uuid(TWO))]
        ));
    }

    #[test]
    fn rez_object_from_inventory_parses() {
        assert!(matches!(
            build(&format!(
                "rez_object_from_inventory {ONE} <1,2,3> <4,5,6> \
                 ray_end_is_intersection=true apply_next_owner_mask=581632 asset_type=6"
            )),
            Ok(Command::RezObjectFromInventory { params })
                if params.item.item_id == InventoryKey::from(uuid(ONE))
                    && params.ray_end_is_intersection
                    && params.next_owner_mask == sl_proto::Permissions::from_bits(581_632)
                    && params.item.asset_type == 6
        ));
    }

    #[test]
    fn rez_script_parses_scope() {
        assert!(matches!(
            build_scoped(&format!("rez_script 77 {ONE} enabled=false")),
            Ok(Command::RezScript {
                target: ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(77) },
                params,
            })
                if params.item.item_id == InventoryKey::from(uuid(ONE)) && !params.enabled
        ));
    }

    #[test]
    fn revoke_script_permissions_parses() {
        assert!(matches!(
            build(&format!("revoke_script_permissions {ONE} 4")),
            Ok(Command::RevokeScriptPermissions { object_id, permissions })
                if object_id == ObjectKey::from(uuid(ONE))
                    && permissions == ScriptPermissions(ScriptPermissions::TAKE_CONTROLS)
        ));
    }

    #[test]
    fn detach_attachment_into_inventory_parses() {
        assert!(matches!(
            build(&format!("detach_attachment_into_inventory {ONE}")),
            Ok(Command::DetachAttachmentIntoInventory { item_id })
                if item_id == InventoryKey::from(uuid(ONE))
        ));
    }

    #[test]
    fn request_task_inventory_parses_scope() {
        assert!(matches!(
            build_scoped("request_task_inventory 42"),
            Ok(Command::RequestTaskInventory {
                target: ScopedObjectId {
                    circuit: TEST_CIRCUIT,
                    id: RegionLocalObjectId(42)
                },
            })
        ));
    }

    #[test]
    fn update_task_inventory_parses_scope_and_key() {
        assert!(matches!(
            build_scoped(&format!("update_task_inventory 7 {ONE} key=asset asset_type=10")),
            Ok(Command::UpdateTaskInventory {
                target: ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(7) },
                key: TaskInventoryKey::Asset,
                item,
            })
                if item.item_id == InventoryKey::from(uuid(ONE)) && item.asset_type == 10
        ));
    }

    #[test]
    fn move_task_inventory_parses_scope() {
        assert!(matches!(
            build_scoped(&format!("move_task_inventory 9 {ONE} {TWO}")),
            Ok(Command::MoveTaskInventory {
                target: ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(9) },
                folder_id,
                item_id,
            })
                if folder_id == InventoryFolderKey::from(uuid(ONE))
                    && item_id == InventoryKey::from(uuid(TWO))
        ));
    }

    #[test]
    fn remove_task_inventory_parses_scope() {
        assert!(matches!(
            build_scoped(&format!("remove_task_inventory 3 {ONE}")),
            Ok(Command::RemoveTaskInventory {
                target: ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(3) },
                item_id,
            })
                if item_id == InventoryKey::from(uuid(ONE))
        ));
    }

    #[test]
    fn request_parcel_properties_by_id_parses_scope() {
        assert!(matches!(
            build_scoped("request_parcel_properties_by_id 12 sequence_id=3"),
            Ok(Command::RequestParcelPropertiesById {
                local_id: ScopedParcelId {
                    circuit: TEST_CIRCUIT,
                    id: RegionLocalParcelId(12)
                },
                sequence_id: 3,
            })
        ));
    }

    #[test]
    fn set_parcel_other_clean_time_parses_minutes() {
        assert!(matches!(
            build_scoped("set_parcel_other_clean_time 5 30"),
            Ok(Command::SetParcelOtherCleanTime {
                local_id: ScopedParcelId { circuit: TEST_CIRCUIT, id: RegionLocalParcelId(5) },
                clean_time,
            })
                if clean_time == std::time::Duration::from_secs(30 * 60)
        ));
    }

    #[test]
    fn modify_land_parses_action_brush_and_area() {
        assert!(matches!(
            build("modify_land raise large 16 32 48 64 strength=2.5 height=21 parcel=7"),
            Ok(Command::ModifyLand(LandEdit {
                action: LandBrushAction::Raise,
                brush_radius,
                strength,
                height,
                parcel: Some(RegionLocalParcelId(7)),
                area: TerraformArea { west, south, east, north },
            }))
                if brush_radius == LandBrushSize::Large.into()
                    && strength.to_bits() == 2.5_f32.to_bits()
                    && height.to_bits() == 21.0_f32.to_bits()
                    && west.to_bits() == 16.0_f32.to_bits()
                    && south.to_bits() == 32.0_f32.to_bits()
                    && east.to_bits() == 48.0_f32.to_bits()
                    && north.to_bits() == 64.0_f32.to_bits()
        ));
    }

    /// The brush argument also takes a radius in metres — the continuous form
    /// the reference's bulldozer slider sends — and rejects one outside the
    /// slider's travel rather than quietly clamping it to the nearest end.
    #[test]
    fn modify_land_takes_a_brush_radius_in_metres() {
        assert!(matches!(
            build("modify_land smooth 7.5 16 32 48 64"),
            Ok(Command::ModifyLand(LandEdit { brush_radius, .. }))
                if brush_radius.to_metres().to_bits() == 7.5_f32.to_bits()
        ));
        // Out of the slider's travel at either end: refused by name, so the
        // failure says which argument and what was expected.
        assert!(matches!(
            build("modify_land smooth 0 16 32 48 64"),
            Err(ReplError::InvalidArg { ref field, .. }) if field == "brush_radius"
        ));
        assert!(matches!(
            build("modify_land smooth 12 16 32 48 64"),
            Err(ReplError::InvalidArg { ref field, .. }) if field == "brush_radius"
        ));
    }

    #[test]
    fn undo_land_parses() {
        assert!(matches!(build("undo_land"), Ok(Command::UndoLand)));
    }

    #[test]
    fn undo_objects_parses_scoped_list() {
        assert!(matches!(
            build_scoped("undo_objects 3,4,5"),
            Ok(Command::UndoObjects { local_ids })
                if local_ids == vec![
                    ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(3) },
                    ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(4) },
                    ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(5) },
                ]
        ));
    }

    #[test]
    fn redo_objects_parses_scoped_list() {
        assert!(matches!(
            build_scoped("redo_objects 9"),
            Ok(Command::RedoObjects { local_ids })
                if local_ids == vec![
                    ScopedObjectId { circuit: TEST_CIRCUIT, id: RegionLocalObjectId(9) },
                ]
        ));
    }

    #[test]
    fn join_parcels_parses_rectangle() {
        assert!(matches!(
            build("join_parcels 16 32 48 64"),
            Ok(Command::JoinParcels { west, south, east, north })
                if west.to_bits() == 16.0_f32.to_bits()
                    && south.to_bits() == 32.0_f32.to_bits()
                    && east.to_bits() == 48.0_f32.to_bits()
                    && north.to_bits() == 64.0_f32.to_bits()
        ));
    }

    #[test]
    fn disable_parcel_objects_parses_scope() {
        assert!(matches!(
            build_scoped(&format!("disable_parcel_objects 7 8 owner_ids={ONE} task_ids={TWO}")),
            Ok(Command::DisableParcelObjects { local_id: ScopedParcelId { circuit: TEST_CIRCUIT, id: RegionLocalParcelId(7) }, return_type, owner_ids, task_ids })
                if return_type.0 == 8 && owner_ids == vec![OwnerKey::Agent(AgentKey::from(uuid(ONE)))] && task_ids == vec![ObjectKey::from(uuid(TWO))]
        ));
    }

    #[test]
    fn request_parcel_info_parses_id() {
        assert!(matches!(
            build(&format!("request_parcel_info {ONE}")),
            Ok(Command::RequestParcelInfo { parcel_id }) if parcel_id.uuid() == uuid(ONE)
        ));
    }

    #[test]
    fn request_remote_parcel_id_parses_location_and_handle() {
        assert!(matches!(
            build("request_remote_parcel_id <128,64,22> 00000000-0000-0000-0000-000000000000 281483566841976"),
            Ok(Command::RequestRemoteParcelId { location, region_id, region_handle })
                if location.x().to_bits() == 128.0_f32.to_bits()
                    && region_id == Uuid::nil()
                    && region_handle == RegionHandle(281_483_566_841_976)
        ));
    }

    #[test]
    fn request_simulator_features_parses() {
        assert!(matches!(
            build("request_simulator_features"),
            Ok(Command::RequestSimulatorFeatures)
        ));
    }

    #[test]
    fn request_agent_preferences_parses() {
        assert!(matches!(
            build("request_agent_preferences"),
            Ok(Command::RequestAgentPreferences)
        ));
    }

    #[test]
    fn set_maturity_preference_parses() {
        assert!(matches!(
            build("set_maturity_preference mature"),
            Ok(Command::SetMaturityPreference(Maturity::Mature))
        ));
        assert!(matches!(
            build("set_maturity_preference sideways"),
            Err(ReplError::InvalidArg { .. })
        ));
    }

    #[test]
    fn set_agent_preferences_parses_keyword_fields() {
        assert!(matches!(
            build(
                "set_agent_preferences hover_height=0.5 perm_next_owner=532480 \
                 max_access=M language=en-us language_is_public=true",
            ),
            Ok(Command::SetAgentPreferences(prefs))
                if prefs.hover_height.map(f64::to_bits) == Some(0.5_f64.to_bits())
                    && prefs.default_object_perm_masks.map(|masks| masks.next_owner)
                        == Some(532_480)
                    && prefs.max_access_pref.as_deref() == Some("M")
                    && prefs.language.as_deref() == Some("en-us")
                    && prefs.language_is_public == Some(true)
        ));
    }

    #[test]
    fn set_interest_list_mode_takes_the_two_modes_and_no_other() {
        assert!(matches!(
            build("set_interest_list_mode 360"),
            Ok(Command::SetInterestListMode(
                sl_proto::InterestListMode::Full360
            ))
        ));
        assert!(matches!(
            build("set_interest_list_mode default"),
            Ok(Command::SetInterestListMode(
                sl_proto::InterestListMode::Default
            ))
        ));
        assert!(matches!(
            build("set_interest_list_mode sideways"),
            Err(ReplError::InvalidArg { .. })
        ));
    }

    #[test]
    fn set_agent_preferences_empty_is_a_get() {
        assert!(matches!(
            build("set_agent_preferences"),
            Ok(Command::SetAgentPreferences(prefs)) if *prefs == AgentPreferences::default()
        ));
    }

    #[test]
    fn request_object_cost_parses_ids() {
        assert!(matches!(
            build(&format!("request_object_cost {ONE}")),
            Ok(Command::RequestObjectCost { object_ids }) if object_ids == vec![ObjectKey::from(uuid(ONE))]
        ));
    }

    #[test]
    fn request_selected_cost_parses_ids_and_roots() {
        assert!(matches!(
            build(&format!("request_selected_cost {ONE} false")),
            Ok(Command::RequestSelectedCost { object_ids, roots })
                if object_ids == vec![ObjectKey::from(uuid(ONE))] && !roots
        ));
    }

    #[test]
    fn request_selected_cost_defaults_to_roots() {
        assert!(matches!(
            build(&format!("request_selected_cost {ONE}")),
            Ok(Command::RequestSelectedCost { roots, .. }) if roots
        ));
    }

    #[test]
    fn request_object_physics_data_parses_ids() {
        assert!(matches!(
            build(&format!("request_object_physics_data {ONE}")),
            Ok(Command::RequestObjectPhysicsData { object_ids }) if object_ids == vec![ObjectKey::from(uuid(ONE))]
        ));
    }

    /// Without `physics_shape=` the flags go alone; with it, the whole
    /// physics record is read, and a missing field of it is refused rather
    /// than defaulted.
    #[test]
    fn set_object_flags_takes_a_whole_physics_record_or_none() {
        assert!(matches!(
            build_scoped("set_object_flags 7 use_physics=true"),
            Ok(Command::SetObjectFlags { flags, physics: None, .. }) if flags.use_physics
        ));
        assert!(matches!(
            build_scoped(
                "set_object_flags 7 physics_shape=convex_hull density=500 friction=0.5 \
                 restitution=0.25 gravity=2"
            ),
            Ok(Command::SetObjectFlags { physics: Some(physics), .. })
                if physics.physics_shape_type == sl_proto::PhysicsShapeType::ConvexHull
                    && physics.density.to_bits() == 500.0_f32.to_bits()
                    && physics.gravity_multiplier.to_bits() == 2.0_f32.to_bits()
        ));
        assert!(matches!(
            build_scoped("set_object_flags 7 physics_shape=none density=500"),
            Err(ReplError::MissingArg { .. })
        ));
    }

    #[test]
    fn request_attachment_resources_parses() {
        assert!(matches!(
            build("request_attachment_resources"),
            Ok(Command::RequestAttachmentResources)
        ));
    }

    #[test]
    fn set_avatar_render_reports_parses_one_report_or_none() {
        assert!(matches!(
            build(&format!("set_avatar_render_reports {ONE} 123457 true")),
            Ok(Command::SetAvatarRenderReports(reports)) if reports == vec![AvatarRenderReport {
                agent: AgentKey::from(uuid(ONE)),
                weight: 123_457,
                too_complex: true,
            }]
        ));
        assert!(matches!(
            build("set_avatar_render_reports"),
            Ok(Command::SetAvatarRenderReports(reports)) if reports.is_empty()
        ));
    }

    #[test]
    fn request_land_resources_parses_parcel_id() {
        assert!(matches!(
            build(&format!("request_land_resources {ONE}")),
            Ok(Command::RequestLandResources { parcel_id }) if parcel_id.uuid() == uuid(ONE)
        ));
    }

    #[test]
    fn request_land_stat_parses_report_type_and_scope() {
        assert!(matches!(
            build_scoped("request_land_stat colliders 0 spammer 3"),
            Ok(Command::RequestLandStat { report_type, filter, parcel_local_id, .. })
                if report_type == LandStatReportType::TopColliders
                    && filter == "spammer"
                    && parcel_local_id == ScopedParcelId::new(TEST_CIRCUIT, RegionLocalParcelId(3))
        ));
    }

    #[test]
    fn request_land_stat_defaults_to_top_scripts() {
        assert!(matches!(
            build_scoped("request_land_stat"),
            Ok(Command::RequestLandStat { report_type, parcel_local_id, .. })
                if report_type == LandStatReportType::TopScripts
                    && parcel_local_id == ScopedParcelId::new(TEST_CIRCUIT, RegionLocalParcelId(0))
        ));
    }

    #[test]
    fn request_estate_covenant_parses() {
        assert!(matches!(
            build("request_estate_covenant"),
            Ok(Command::RequestEstateCovenant)
        ));
    }

    #[test]
    fn telehub_info_request_parses() {
        assert!(matches!(
            build("request_telehub_info"),
            Ok(Command::RequestTelehubInfo)
        ));
    }

    #[test]
    fn connect_telehub_parses_local_id() {
        assert!(matches!(
            build_scoped("connect_telehub 42"),
            Ok(Command::ConnectTelehub {
                object_local_id: ScopedObjectId {
                    circuit: TEST_CIRCUIT,
                    id: RegionLocalObjectId(42)
                }
            })
        ));
    }

    #[test]
    fn remove_telehub_spawn_point_parses_index() {
        assert!(matches!(
            build("remove_telehub_spawn_point 2"),
            Ok(Command::RemoveTelehubSpawnPoint { spawn_index: 2 })
        ));
    }

    #[test]
    fn request_script_running_parses() {
        assert!(matches!(
            build(
                "request_script_running \
                 11111111-1111-1111-1111-111111111111 \
                 22222222-2222-2222-2222-222222222222"
            ),
            Ok(Command::RequestScriptRunning { object_id, item_id })
                if object_id == ObjectKey::from(Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111))
                    && item_id == InventoryKey::from(Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222))
        ));
    }

    #[test]
    fn set_script_running_parses_running_flag() {
        assert!(matches!(
            build(
                "set_script_running \
                 11111111-1111-1111-1111-111111111111 \
                 22222222-2222-2222-2222-222222222222 true"
            ),
            Ok(Command::SetScriptRunning { running: true, .. })
        ));
    }

    #[test]
    fn reset_script_parses() {
        assert!(matches!(
            build(
                "reset_script \
                 11111111-1111-1111-1111-111111111111 \
                 22222222-2222-2222-2222-222222222222"
            ),
            Ok(Command::ResetScript { object_id, item_id })
                if object_id == ObjectKey::from(Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111))
                    && item_id == InventoryKey::from(Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222))
        ));
    }

    #[test]
    fn request_group_account_summary_parses() {
        assert!(matches!(
            build(
                "request_group_account_summary \
                 11111111-1111-1111-1111-111111111111 \
                 22222222-2222-2222-2222-222222222222 60 1"
            ),
            Ok(Command::RequestGroupAccountSummary {
                group_id,
                interval_days: 60,
                current_interval: 1,
                ..
            }) if group_id == GroupKey::from(Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111))
        ));
    }

    #[test]
    fn request_group_active_proposals_parses() {
        assert!(matches!(
            build(
                "request_group_active_proposals \
                 11111111-1111-1111-1111-111111111111 \
                 22222222-2222-2222-2222-222222222222"
            ),
            Ok(Command::RequestGroupActiveProposals { group_id, transaction_id })
                if group_id == GroupKey::from(Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111))
                    && transaction_id == TransactionId::from(Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222))
        ));
    }

    #[test]
    fn start_group_proposal_parses() {
        assert!(matches!(
            build(
                "start_group_proposal \
                 11111111-1111-1111-1111-111111111111 \
                 3 0.5 86400 \"Adopt the bylaws?\""
            ),
            Ok(Command::StartGroupProposal {
                quorum: 3,
                duration: 86_400,
                proposal_text,
                ..
            }) if proposal_text == "Adopt the bylaws?"
        ));
    }

    #[test]
    fn group_proposal_ballot_parses() {
        assert!(matches!(
            build(
                "group_proposal_ballot \
                 11111111-1111-1111-1111-111111111111 \
                 22222222-2222-2222-2222-222222222222 yes"
            ),
            Ok(Command::GroupProposalBallot { proposal_id, group_id, vote_cast })
                if proposal_id.uuid() == Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111)
                    && group_id == GroupKey::from(Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222))
                    && vote_cast == "yes"
        ));
    }

    // ---- the commands the formatter could print but nothing could parse ----

    #[test]
    fn query_inventory_folders_parses() {
        assert!(matches!(
            build("query_inventory_folders"),
            Ok(Command::QueryInventoryFolders)
        ));
    }

    #[test]
    fn group_invitation_replies_parse_both_ways() {
        assert!(matches!(
            build(&format!("accept_group_invitation {ONE} {TWO}")),
            Ok(Command::AcceptGroupInvitation {
                use_offline_cap: false,
                ..
            })
        ));
        assert!(matches!(
            build(&format!(
                "decline_group_invitation {ONE} {TWO} use_offline_cap=true"
            )),
            Ok(Command::DeclineGroupInvitation {
                use_offline_cap: true,
                ..
            })
        ));
    }

    #[test]
    fn resend_cached_objects_scopes_its_ids() {
        assert!(matches!(
            build_scoped("resend_cached_objects 7,8"),
            Ok(Command::ResendCachedObjects { local_ids })
                if local_ids == vec![
                    ScopedObjectId::new(TEST_CIRCUIT, RegionLocalObjectId(7)),
                    ScopedObjectId::new(TEST_CIRCUIT, RegionLocalObjectId(8)),
                ]
        ));
    }

    #[test]
    fn deed_objects_to_group_parses() {
        assert!(matches!(
            build_scoped(&format!("deed_objects_to_group 7 {ONE}")),
            Ok(Command::DeedObjectsToGroup { local_ids, .. }) if local_ids.len() == 1
        ));
    }

    #[test]
    fn copy_inventory_from_notecard_defaults_its_optional_ids() {
        assert!(matches!(
            build(&format!("copy_inventory_from_notecard {ONE} {TWO}")),
            Ok(Command::CopyInventoryFromNotecard {
                object_id: None,
                folder_id: None,
                ..
            })
        ));
    }

    #[test]
    fn region_terrain_transfer_parses() {
        assert!(matches!(
            build("request_region_terrain_download region.raw"),
            Ok(Command::RequestRegionTerrainDownload { viewer_filename })
                if viewer_filename == "region.raw"
        ));
        assert!(matches!(
            build("request_region_terrain_upload region.raw deadbeef"),
            Ok(Command::RequestRegionTerrainUpload { data, .. })
                if data == vec![0xde, 0xad, 0xbe, 0xef]
        ));
    }

    #[test]
    fn set_region_debug_defaults_to_disabling_nothing() {
        assert!(matches!(
            build("set_region_debug"),
            Ok(Command::SetRegionDebug(update)) if update == RegionDebugUpdate::default()
        ));
        assert!(matches!(
            build("set_region_debug disable_scripts=true"),
            Ok(Command::SetRegionDebug(RegionDebugUpdate {
                disable_scripts: true,
                disable_collisions: false,
                disable_physics: false,
            }))
        ));
    }

    #[test]
    fn set_region_terrain_keeps_the_defaults_it_is_not_given() -> Result<(), String> {
        let built = build("set_region_terrain water_height=25 start_heights=1,2,3,4");
        let Ok(Command::SetRegionTerrain(update)) = built else {
            return Err(format!("set_region_terrain should build: {built:?}"));
        };
        let defaults = RegionTerrainUpdate::default();
        assert!(
            close(&update.start_heights, &[1.0, 2.0, 3.0, 4.0]),
            "the four given corner heights land in order: {:?}",
            update.start_heights
        );
        assert!(
            close(&update.height_ranges, &defaults.height_ranges),
            "an unmentioned per-corner array keeps its default: {:?}",
            update.height_ranges
        );
        assert_eq!(update.detail_textures, defaults.detail_textures);
        assert!(
            close(&[update.water_height], &[25.0]),
            "water_height should be the given 25, got {}",
            update.water_height
        );
        Ok(())
    }

    #[test]
    fn a_short_fixed_width_terrain_list_is_rejected() {
        assert!(matches!(
            build("set_region_terrain start_heights=1,2,3"),
            Err(ReplError::InvalidArg { ref field, .. }) if field == "start_heights"
        ));
    }

    #[test]
    fn set_estate_info_parses() {
        assert!(matches!(
            build(r#"set_estate_info "Test Estate" 16 sun_hour=6"#),
            Ok(Command::SetEstateInfo(update))
                if update.estate_name == "Test Estate" && update.flags == sl_proto::RegionFlags::from_bits(16)
        ));
    }

    #[test]
    fn save_inventory_asset_reuses_the_inventory_item_grammar() {
        assert!(matches!(
            build(&format!(
                "save_inventory_asset item_id={ONE} name=shirt asset_type=5 \
                 transaction_id={TWO} data=00ff"
            )),
            Ok(Command::SaveInventoryAsset { item, data, .. })
                if item.name == "shirt" && data == vec![0x00, 0xff]
        ));
    }

    #[test]
    fn create_inventory_item_with_asset_reuses_the_new_item_grammar() {
        assert!(matches!(
            build(&format!(
                "create_inventory_item_with_asset transaction_id={TWO} name=shirt \
                 asset_type=5 data=00ff"
            )),
            Ok(Command::CreateInventoryItemWithAsset { item, data })
                if item.name == "shirt"
                    && item.transaction_id.to_string() == TWO
                    && data == vec![0x00, 0xff]
        ));
    }

    #[test]
    fn set_render_materials_can_set_and_clear_a_face() {
        assert!(matches!(
            build(&format!("set_render_materials 7 2 normal_map={ONE}")),
            Ok(Command::SetRenderMaterials { updates })
                if updates.len() == 1 && updates.first().is_some_and(|put| {
                    put.local_id == 7 && put.face == 2 && put.material.is_some()
                })
        ));
        assert!(matches!(
            build("set_render_materials 7 2 clear=true"),
            Ok(Command::SetRenderMaterials { updates })
                if updates.first().is_some_and(|put| put.material.is_none())
        ));
    }

    #[test]
    fn probe_circuits_parses_each_level_and_refuses_another() {
        assert!(matches!(
            build("probe_circuits silent"),
            Ok(Command::ProbeCircuits(CircuitProbe::Silent))
        ));
        assert!(matches!(
            build("probe_circuits withhold_acks"),
            Ok(Command::ProbeCircuits(CircuitProbe::WithholdAcks))
        ));
        assert!(matches!(
            build("probe_circuits observe"),
            Ok(Command::ProbeCircuits(CircuitProbe::Observe))
        ));
        assert!(matches!(
            build("probe_circuits off"),
            Ok(Command::ProbeCircuits(CircuitProbe::Off))
        ));
        assert!(matches!(
            build("probe_circuits loud"),
            Err(ReplError::InvalidArg { .. })
        ));
    }

    #[test]
    fn set_diagnostics_parses() {
        assert!(matches!(
            build("set_diagnostics on"),
            Ok(Command::SetDiagnostics(true))
        ));
    }

    #[test]
    fn set_chat_log_config_collects_the_enabled_kinds() -> Result<(), String> {
        let built = build("set_chat_log_config enabled=nearby,im timestamp=time seconds=false");
        let Ok(Command::SetChatLogConfig(config)) = built else {
            return Err(format!("set_chat_log_config should build: {built:?}"));
        };
        assert_eq!(config.enabled.len(), 2, "nearby and im are enabled");
        assert!(config.logs_nearby());
        assert_eq!(
            config.timestamp,
            Some(TimestampFormat {
                date: false,
                seconds: false,
                clock: ClockStyle::TwentyFourHour,
            })
        );
        Ok(())
    }

    #[test]
    fn set_chat_log_config_can_switch_the_timestamp_off() {
        assert!(matches!(
            build("set_chat_log_config timestamp=none"),
            Ok(Command::SetChatLogConfig(config)) if config.timestamp.is_none()
        ));
    }

    // ---- the argument grammars that used to have several spellings ----

    #[test]
    fn a_colour_reads_as_hex_or_as_channels() {
        let from_hex = build("viewer_effect beam color=ff800040");
        let from_channels = build("viewer_effect beam color=255,128,0,64");
        let effect_colour = |built: &Result<Command, ReplError>| match built {
            Ok(Command::ViewerEffect(effects)) => effects.first().map(|effect| effect.color),
            _ => None,
        };
        assert_eq!(effect_colour(&from_hex), Some([255, 128, 0, 64]));
        assert_eq!(
            effect_colour(&from_channels),
            effect_colour(&from_hex),
            "the two colour spellings must mean the same thing"
        );
    }

    #[test]
    fn a_colour_channel_list_may_be_short() {
        assert!(matches!(
            build("viewer_effect beam color=255,0,0"),
            Ok(Command::ViewerEffect(ref effects))
                if effects.first().map(|effect| effect.color) == Some([255, 0, 0, 255])
        ));
    }

    #[test]
    fn a_labelled_boolean_accepts_every_boolean_spelling() {
        for (spelling, expected) in [("run", true), ("on", true), ("1", true), ("off", false)] {
            let built = build(&format!("set_always_run {spelling}"));
            assert!(
                matches!(
                    built,
                    Ok(Command::SetAlwaysRun { mode })
                        if (mode == MovementMode::AlwaysRun) == expected
                ),
                "`set_always_run {spelling}` should mean always-run = {expected}"
            );
        }
        assert!(matches!(
            build("set_always_run sideways"),
            Err(ReplError::InvalidArg { .. })
        ));
    }

    #[test]
    fn a_bracketed_tuple_rejects_the_wrong_width() {
        assert!(matches!(
            build_scoped("update_object 7 position=<1,2>"),
            Err(ReplError::InvalidArg { ref field, .. }) if field == "position"
        ));
        assert!(matches!(
            build_scoped("update_object 7 position=<1,2,3,4>"),
            Err(ReplError::InvalidArg { ref field, .. }) if field == "position"
        ));
    }

    #[test]
    fn a_keyword_only_field_has_no_positional_spelling() {
        // `transaction_id` sits at a keyword-only index, so a bare positional
        // token can never land in it however many are supplied.
        let positional = build(&format!("update_inventory_item {ONE} {TWO}"));
        assert!(
            matches!(
                positional,
                Ok(Command::UpdateInventoryItem { ref transaction_id, .. })
                    if transaction_id.get().is_nil()
            ),
            "a second positional token must not become the transaction id: {positional:?}"
        );
        assert!(matches!(
            build(&format!("update_inventory_item {ONE} transaction_id={TWO}")),
            Ok(Command::UpdateInventoryItem { transaction_id, .. })
                if !transaction_id.get().is_nil()
        ));
    }

    // ---- the reader that keeps the usage hints honest ----

    #[test]
    fn help_renders_one_line_per_command() {
        let registry = Registry::new();
        let all = registry.help(None).unwrap_or_default();
        assert_eq!(all.len(), registry.specs().len());
        assert_eq!(
            registry.help(Some("chat")).ok(),
            Some(vec![
                "chat — <message> [chat_type=normal] [channel=0]".to_owned()
            ])
        );
    }

    #[test]
    fn help_for_an_argumentless_command_is_just_its_name() {
        assert_eq!(
            Registry::new().help(Some("logout")).ok(),
            Some(vec!["logout".to_owned()])
        );
    }

    #[test]
    fn help_for_an_unknown_command_says_so() {
        assert!(matches!(
            Registry::new().help(Some("not_a_command")),
            Err(ReplError::UnknownCommand(ref name)) if name == "not_a_command"
        ));
    }
}
