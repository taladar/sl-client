//! **Appearance To XML**: an avatar's shape written out as a `linden_genepool`
//! archetype file — Develop ▸ Avatar ▸ Character Tests ▸ *Appearance To
//! XML* for our own avatar, and the avatar pie's *Dump XML* for anyone's (the
//! reference's `LLVOAvatar::dumpArchetypeXML`, FIRE-8893's save chooser).
//!
//! The file is the reference's, line for line where this viewer has what the
//! line reports:
//!
//! - one `<param>` per visual parameter of `avatar_lad.xml`, in id order,
//!   with its weight in the avatar's appearance (after drivers), the wire
//!   byte that weight is sent as, its kind, wearable and group;
//! - one `<texture>` per avatar texture slot — the nil id unless the agent is
//!   a god, as in the reference (an id is what it takes to copy someone's
//!   work);
//! - the root, every bone, every collision volume and every attachment point
//!   with its local position and scale as the shape deforms them, sorted by
//!   name within each kind;
//! - a `<joint_offset>` per joint a worn rigged mesh moves, naming the mesh
//!   that wins, how many meshes move it and to how many distinct places, and
//!   the `<pelvis_fixup>` a rig asks for.
//!
//! Left out: the reference's `<joint_scale>` lines (this viewer models no
//! per-joint scale override, only the rig's scale lock) and its
//! `<joint_rig_info>` extents (the rigged bounding boxes it keeps for its own
//! culling).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use bevy::prelude::*;
use sl_avatar::{ParamEffect, ParamGroup, ResolvedParams, VisualParam, VisualParams};
use sl_client_bevy::{
    AgentKey, BevySkeleton, JointOverrides, SkeletalDeformations, SlIdentity, Uuid,
    VolumeDeformations,
};
use sl_viewer_intents::DumpAppearanceXml;
use sl_viewer_kit::avatar_assets::AvatarAssetLibrary;
use sl_viewer_notifications::ShowNotification;
use sl_viewer_platform::file_dialog::{
    FileDialogClosed, FileDialogFilter, FileDialogOutcome, FileDialogSelection, OpenFileDialog,
};
use sl_viewer_ui_core::i18n::Translator;
use sl_viewer_world_api::AvatarState;
use sl_viewer_world_avatar::bake_inputs::OwnBakeInputs;

use crate::textures::avatar_texture_ids;

/// The file chooser's purpose for an appearance dump.
pub const APPEARANCE_XML_PURPOSE: &str = "avatar-debug-appearance-xml";

/// The dump waiting for its chooser.
#[derive(Resource, Debug, Default)]
pub(crate) struct PendingAppearanceXml {
    /// Whose appearance the open chooser is for.
    agent: Option<AgentKey>,
}

/// What an archetype file is written from.
#[derive(Debug, Clone, Copy)]
pub struct ArchetypeSource<'a> {
    /// The visual-parameter table.
    pub params: &'a VisualParams,
    /// The avatar's `AvatarAppearance` visual-param bytes.
    pub appearance: &'a [u8],
    /// The avatar skeleton (bones, collision volumes, `mRoot`, attachment
    /// points), at rest.
    pub skeleton: &'a BevySkeleton,
    /// Each body attachment point's name, parent joint and local offset.
    pub attachment_points: &'a [(&'a str, usize, [f32; 3])],
    /// The shape's bone deformations.
    pub deformations: Option<&'a SkeletalDeformations>,
    /// The shape's collision-volume deformations.
    pub volumes: Option<&'a VolumeDeformations>,
    /// Each worn rigged mesh's joint overrides, by mesh id.
    pub overrides: Option<&'a HashMap<Uuid, JointOverrides>>,
    /// The id written for each avatar texture slot, in slot order.
    pub textures: &'a [Uuid],
}

/// The reference's kind name for a parameter (`dump_visual_param`'s
/// `type_string`).
const fn param_kind(param: &VisualParam) -> &'static str {
    match param.effect {
        ParamEffect::Morph(_) => "param_morph",
        ParamEffect::Skeleton(_) => "param_skeleton",
        ParamEffect::Driver(_) => "param_driver",
        ParamEffect::Color(_) => "param_color",
        ParamEffect::Alpha => "param_alpha",
        // `None`, and an effect a later sl-avatar adds (the enum is
        // non-exhaustive): the reference's own fallback.
        _ => "unknown",
    }
}

/// A parameter group's `avatar_lad.xml` code.
const fn group_code(group: ParamGroup) -> u8 {
    match group {
        ParamGroup::Tweakable => 0,
        ParamGroup::Animatable => 1,
        ParamGroup::TweakableNoTransmit => 2,
        ParamGroup::TransmitNotTweakable => 3,
    }
}

/// `text` with the characters XML gives a meaning to escaped.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Three floats in the reference's `%f %f %f`.
fn triple(values: [f32; 3]) -> String {
    format!("{:.6} {:.6} {:.6}", values[0], values[1], values[2])
}

/// The local position and scale of the skeleton joint at `index`, as the
/// shape deforms it: a bone's rest plus its deformation, a collision volume's
/// rest plus its volume morph, or — where a worn rig moves it — the rig's
/// position.
fn deformed_joint(source: &ArchetypeSource<'_>, index: usize) -> Option<([f32; 3], [f32; 3])> {
    let rest = source.skeleton.local_transforms().get(index)?;
    let name = source.skeleton.joint_name(index)?;
    let (offset, scale) = if source.skeleton.is_collision_volume(index) {
        source
            .volumes
            .and_then(|volumes| volumes.get(name))
            .map_or(([0.0; 3], [0.0; 3]), |deform| {
                (deform.position, deform.scale)
            })
    } else {
        source.deformations.map_or(([0.0; 3], [0.0; 3]), |deform| {
            (deform.offset(name), deform.scale(name))
        })
    };
    let position = winning_override(source, index).map_or_else(
        || add3(rest.translation.to_array(), offset),
        |(_mesh, position)| position.to_array(),
    );
    let scale = add3(rest.scale.to_array(), scale);
    Some((position, scale))
}

/// The component-wise sum of two vectors.
const fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax + bx, ay + by, az + bz]
}

/// The rig override of the joint at `index` that wins — the highest mesh id
/// moving it, as `findActiveOverride` picks — with that mesh.
fn winning_override(source: &ArchetypeSource<'_>, index: usize) -> Option<(Uuid, Vec3)> {
    source
        .overrides?
        .iter()
        .filter_map(|(&mesh, overrides)| Some((mesh, overrides.position(index)?)))
        .max_by_key(|&(mesh, _position)| mesh)
}

/// The `linden_genepool` archetype file for `source`.
#[must_use]
pub fn archetype_xml(source: &ArchetypeSource<'_>) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"US-ASCII\" standalone=\"yes\"?>\n");
    out.push_str("<linden_genepool version=\"1.0\">\n");
    out.push_str("\n\t<archetype name=\"???\">\n");
    write_params(&mut out, source);
    for (slot, texture) in source.textures.iter().enumerate() {
        let _written = writeln!(out, "\t\t<texture te=\"{slot}\" uuid=\"{texture}\"/>");
    }
    write_joints(&mut out, source);
    out.push_str("\t</archetype>\n");
    out.push_str("\n</linden_genepool>\n");
    out
}

/// The `<param>` lines, in id order.
fn write_params(out: &mut String, source: &ArchetypeSource<'_>) {
    let resolved = ResolvedParams::from_appearance(source.params, source.appearance);
    let mut params: Vec<&VisualParam> = source.params.all().iter().collect();
    params.sort_by_key(|param| param.id);
    for param in params {
        let value = resolved.weight(param.id).unwrap_or(param.default);
        let _written = writeln!(
            out,
            "\t\t<param id=\"{}\" name=\"{}\" display=\"{}\" value=\"{value:.3}\" u8=\"{}\" \
             type=\"{}\" wearable=\"{}\" group=\"{}\"/>",
            param.id,
            escaped(&param.name),
            escaped(param.label.as_deref().unwrap_or_default()),
            param.byte_from_weight(value),
            param_kind(param),
            escaped(param.wearable.as_deref().unwrap_or("invalid")),
            group_code(param.group),
        );
    }
}

/// The joint lines: the root, the bones, the collision volumes, the
/// attachment points, then the rig overrides and pelvis fixup.
fn write_joints(out: &mut String, source: &ArchetypeSource<'_>) {
    let skeleton = source.skeleton;
    let point_names: HashSet<&str> = source
        .attachment_points
        .iter()
        .map(|&(name, _joint, _offset)| name)
        .collect();
    let mut bones: Vec<(&str, usize)> = Vec::new();
    let mut volumes: Vec<(&str, usize)> = Vec::new();
    let mut root = None;
    for index in 0..skeleton.len() {
        let Some(name) = skeleton.joint_name(index) else {
            continue;
        };
        if name == "mRoot" {
            root = Some(index);
        } else if skeleton.is_collision_volume(index) {
            volumes.push((name, index));
        } else if !point_names.contains(name) {
            bones.push((name, index));
        }
    }
    bones.sort_unstable();
    volumes.sort_unstable();
    let mut points: Vec<(&str, [f32; 3])> = source
        .attachment_points
        .iter()
        .map(|&(name, _joint, offset)| (name, offset))
        .collect();
    points.sort_by(|left, right| left.0.cmp(right.0));

    let (root_position, root_scale) = root
        .and_then(|index| deformed_joint(source, index))
        .unwrap_or(([0.0; 3], [1.0; 3]));
    let _written = writeln!(
        out,
        "\t\t<root name=\"mRoot\" position=\"{}\" scale=\"{}\"/>",
        triple(root_position),
        triple(root_scale)
    );
    for (element, joints) in [("bone", &bones), ("collision_volume", &volumes)] {
        for &(name, index) in joints {
            if let Some((position, scale)) = deformed_joint(source, index) {
                let _written = writeln!(
                    out,
                    "\t\t<{element} name=\"{}\" position=\"{}\" scale=\"{}\"/>",
                    escaped(name),
                    triple(position),
                    triple(scale)
                );
            }
        }
    }
    for &(name, offset) in &points {
        let _written = writeln!(
            out,
            "\t\t<attachment_point name=\"{}\" position=\"{}\" scale=\"{}\"/>",
            escaped(name),
            triple(offset),
            triple([1.0; 3])
        );
    }
    let all: Vec<(&str, usize)> = bones
        .iter()
        .chain(volumes.iter())
        .copied()
        .chain(
            points
                .iter()
                .filter_map(|&(name, _offset)| Some((name, skeleton.find(name)?))),
        )
        .collect();
    write_overrides(out, source, &all);
}

/// The `<joint_offset>` lines and the `<pelvis_fixup>`.
fn write_overrides(out: &mut String, source: &ArchetypeSource<'_>, joints: &[(&str, usize)]) {
    let Some(overrides) = source.overrides else {
        return;
    };
    for &(name, index) in joints {
        let Some((mesh, position)) = winning_override(source, index) else {
            continue;
        };
        let moves: Vec<Vec3> = overrides
            .values()
            .filter_map(|rig| rig.position(index))
            .collect();
        let distinct: HashSet<[u32; 3]> = moves
            .iter()
            .map(|position| position.to_array().map(f32::to_bits))
            .collect();
        let _written = writeln!(
            out,
            "\t\t<joint_offset name=\"{}\" position=\"{}\" mesh_id=\"{mesh}\" count=\"{}\" \
             distinct=\"{}\"/>",
            escaped(name),
            triple(position.to_array()),
            moves.len(),
            distinct.len()
        );
    }
    let mut meshes: Vec<(&Uuid, &JointOverrides)> = overrides.iter().collect();
    meshes.sort_by_key(|&(mesh, _rig)| *mesh);
    if let Some((mesh, rig)) = meshes
        .into_iter()
        .rev()
        .find(|(_mesh, rig)| rig.pelvis_fixup() != 0.0)
    {
        let _written = writeln!(
            out,
            "\t\t<pelvis_fixup z=\"{:.6}\" mesh_id=\"{mesh}\"/>",
            rig.pelvis_fixup()
        );
    }
}

/// The file name the chooser suggests: the avatar's name with `_s` for our
/// own avatar and `_o` for anyone else's, as the reference names it.
fn suggested_file_name(name: &str, own: bool) -> String {
    let stem: String = name
        .chars()
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!("{stem}{}.xml", if own { "_s" } else { "_o" })
}

/// Open the save chooser for each dump asked for.
pub(crate) fn ask_where_to_dump(
    mut requests: MessageReader<DumpAppearanceXml>,
    identity: Res<SlIdentity>,
    avatars: Res<AvatarState>,
    translator: Translator,
    mut pending: ResMut<PendingAppearanceXml>,
    mut dialogs: MessageWriter<OpenFileDialog>,
) {
    let Some(&DumpAppearanceXml { agent }) = requests.read().last() else {
        return;
    };
    pending.agent = Some(agent);
    let text = |key: &str| translator.get(key);
    dialogs.write(OpenFileDialog {
        purpose: APPEARANCE_XML_PURPOSE.into(),
        title: text("avatar-debug-appearance-xml-title"),
        filters: vec![FileDialogFilter {
            label: text("avatar-debug-xml-filter"),
            extensions: vec!["xml".to_owned()],
        }],
        start_dir: None,
        selection: FileDialogSelection::Save {
            file_name: suggested_file_name(
                &avatars.label_text(agent),
                identity.agent_id == Some(agent),
            )
            .into(),
        },
    });
}

/// What a dump is written from, besides the chooser's answer.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DumpFacts<'w> {
    /// The avatars, their appearances, deformations and rig overrides.
    avatars: Res<'w, AvatarState>,
    /// The avatar assets.
    library: Option<Res<'w, AvatarAssetLibrary>>,
    /// Our own worn wearables, for our own avatar's local textures.
    inputs: Option<Res<'w, OwnBakeInputs>>,
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// Whether we are a god, who sees texture ids.
    god_level: Option<Res<'w, sl_viewer_social::AgentGodLevel>>,
}

impl DumpFacts<'_> {
    /// The archetype file of `agent`, or `None` without avatar assets or an
    /// appearance for it.
    fn archetype(&self, agent: AgentKey) -> Option<String> {
        let library = self.library.as_deref()?;
        let appearance = self.avatars.appearances.get(&agent)?;
        let god = self.god_level.as_ref().is_some_and(|level| level.is_god());
        let own = self.identity.agent_id == Some(agent);
        let textures = avatar_texture_ids(
            &self.avatars,
            self.inputs.as_deref().filter(|_inputs| own),
            agent,
        );
        let shown: Vec<Uuid> = textures
            .iter()
            .map(|&texture| if god { texture } else { Uuid::nil() })
            .collect();
        let points = library.named_attachment_points();
        Some(archetype_xml(&ArchetypeSource {
            params: library.params(),
            appearance,
            skeleton: library.skeleton(),
            attachment_points: &points,
            deformations: self.avatars.deformations(agent),
            volumes: self.avatars.volume_deformations(agent),
            overrides: self.avatars.joint_overrides_by_mesh(agent),
            textures: &shown,
        }))
    }
}

/// Write the dump to the file chosen for it, and say how it went.
pub(crate) fn write_chosen_dump(
    mut closed: MessageReader<FileDialogClosed>,
    mut pending: ResMut<PendingAppearanceXml>,
    facts: DumpFacts,
    mut notifications: MessageWriter<ShowNotification>,
) {
    for answer in closed.read() {
        if &*answer.purpose != APPEARANCE_XML_PURPOSE {
            continue;
        }
        let Some(agent) = pending.agent.take() else {
            continue;
        };
        let FileDialogOutcome::Picked(path) = &answer.outcome else {
            continue;
        };
        notifications.write(write_dump(facts.archetype(agent), path.clone()));
    }
}

/// Write `archetype` to `path`: the notice saying where it went, or that it
/// could not be written.
fn write_dump(archetype: Option<String>, path: PathBuf) -> ShowNotification {
    let Some(archetype) = archetype else {
        warn!("Appearance To XML: no avatar assets, or no appearance for that avatar yet");
        return ShowNotification::new("AppearanceToXMLFailed");
    };
    match fs_err::write(&path, archetype) {
        Ok(()) => {
            info!("wrote the appearance to {}", path.display());
            ShowNotification::new("AppearanceToXMLSaved").arg("PATH", path.display().to_string())
        }
        Err(error) => {
            warn!(
                "could not write the appearance to {}: {error}",
                path.display()
            );
            ShowNotification::new("AppearanceToXMLFailed")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ArchetypeSource, archetype_xml, suggested_file_name};
    use pretty_assertions::assert_eq;
    use sl_avatar::{Skeleton, VisualParams};
    use sl_client_bevy::{BevySkeleton, JointOverrides, Uuid};
    use std::collections::HashMap;

    /// A two-bone skeleton with one collision volume.
    const SKELETON: &str = r#"<linden_skeleton version="2.0" num_bones="2" num_collision_volumes="1">
<bone name="mPelvis" pos="0.000 0.000 1.067" rot="0 0 0" scale="1 1 1" pivot="0 0 1.067" end="0 0 0.084" support="base">
<collision_volume name="PELVIS" pos="-0.01 0 -0.02" rot="0 0 0" scale="0.12 0.16 0.17" end="0 0 0.1"/>
<bone name="mTorso" pos="0.000 0.000 0.084" rot="0 0 0" scale="1 1 1" pivot="0 0 0.084" end="0 0 0.2" support="base"/>
</bone>
</linden_skeleton>"#;

    /// One transmitted shape parameter.
    const PARAMS: &str = r#"<linden_avatar version="2.0">
<skeleton file_name="avatar_skeleton.xml">
<param id="33" group="0" wearable="shape" name="Height" label="Height" value_min="-2.3" value_max="2.0" value_default="0">
<param_skeleton/>
</param>
</skeleton>
</linden_avatar>"#;

    /// The archetype names every parameter with its weight and byte, every
    /// texture slot, the bones and volume by name, the attachment points, and
    /// the rig override that wins with the count of rigs moving the joint.
    #[test]
    fn the_archetype_lists_params_textures_joints_and_overrides() -> Result<(), String> {
        let skeleton = Skeleton::from_xml(SKELETON).map_err(|error| error.to_string())?;
        let mut skeleton = BevySkeleton::from_skeleton(&skeleton);
        skeleton.insert_synthetic_root("mRoot");
        let params = VisualParams::from_xml(PARAMS).map_err(|error| error.to_string())?;
        let torso = skeleton.find("mTorso").ok_or("mTorso is a bone")?;
        let mut low = JointOverrides::default();
        low.set_position(torso, bevy::math::Vec3::new(0.0, 0.0, 0.1));
        let mut high = JointOverrides::default();
        high.set_position(torso, bevy::math::Vec3::new(0.0, 0.0, 0.2));
        high.set_pelvis_fixup(0.05);
        let overrides = HashMap::from([(Uuid::from_u128(1), low), (Uuid::from_u128(2), high)]);
        let textures = [Uuid::nil(); 2];
        let xml = archetype_xml(&ArchetypeSource {
            params: &params,
            appearance: &[128],
            skeleton: &skeleton,
            attachment_points: &[("Chest", torso, [0.1, 0.0, 0.2])],
            deformations: None,
            volumes: None,
            overrides: Some(&overrides),
            textures: &textures,
        });
        let lines: Vec<&str> = xml.lines().map(str::trim).collect();
        for expected in [
            "<param id=\"33\" name=\"Height\" display=\"Height\" value=\"-0.142\" u8=\"128\" \
             type=\"param_skeleton\" wearable=\"shape\" group=\"0\"/>",
            "<texture te=\"1\" uuid=\"00000000-0000-0000-0000-000000000000\"/>",
            "<bone name=\"mPelvis\" position=\"0.000000 0.000000 1.067000\" \
             scale=\"1.000000 1.000000 1.000000\"/>",
            "<collision_volume name=\"PELVIS\" position=\"-0.010000 0.000000 -0.020000\" \
             scale=\"0.120000 0.160000 0.170000\"/>",
            "<attachment_point name=\"Chest\" position=\"0.100000 0.000000 0.200000\" \
             scale=\"1.000000 1.000000 1.000000\"/>",
            "<joint_offset name=\"mTorso\" position=\"0.000000 0.000000 0.200000\" \
             mesh_id=\"00000000-0000-0000-0000-000000000002\" count=\"2\" distinct=\"2\"/>",
            "<pelvis_fixup z=\"0.050000\" mesh_id=\"00000000-0000-0000-0000-000000000002\"/>",
        ] {
            assert!(lines.contains(&expected), "missing {expected} in\n{xml}");
        }
        Ok(())
    }

    /// The suggested name marks our own avatar and anyone else's apart.
    #[test]
    fn the_suggested_name_marks_own_and_other() {
        assert_eq!(suggested_file_name("Avatar One", true), "Avatar_One_s.xml");
        assert_eq!(suggested_file_name("Avatar One", false), "Avatar_One_o.xml");
    }
}
