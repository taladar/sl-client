//! The **Avatar Textures** window: every texture slot of one avatar, grouped
//! by body region — Develop ▸ Avatar ▸ *Debug Avatar Textures* for our own
//! avatar and the avatar pie's *Textures* for anyone's (the reference's
//! `LLFloaterAvatarTextures`, `floater_avatar_textures.xml`).
//!
//! Each slot shows its texture's thumbnail and, under it, the reference's
//! tooltip text: the slot's name and the first seven characters of the
//! texture id, or `IMG_DEFAULT_AVATAR` for a slot nothing fills. As in
//! Firestorm the swatches are masked (a grey veil over the thumbnail) and
//! open nothing, and a baked slot is known for any avatar while a layer slot
//! is known only for our own. The title names the avatar — its anonym while
//! RLV's `@shownames` hides it (FIRE-16224). *Dump IDs to Console*, shown to
//! a god only, logs every slot's full id.

use bevy::prelude::*;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::Activate;
use sl_client_bevy::{AgentKey, SlIdentity, TextureKey, Uuid};
use sl_viewer_intents::OpenAvatarTextures;
use sl_viewer_pickers::ui_texture_picker::{TextureSwatchValue, spawn_texture_swatch};
use sl_viewer_ui_core::i18n::{Translated, Translator};
use sl_viewer_ui_core::scrollbar::{ScrollTarget, spawn_scrollbar};
use sl_viewer_ui_core::semantic::LabelledBy;
use sl_viewer_ui_core::skin::text_role;
use sl_viewer_ui_core::skin_palette::SkinPalette;
use sl_viewer_ui_core::ui::{UiPanelShown, UiRoot, UiScaffoldSystems, column, row};
use sl_viewer_ui_core::ui_element::ElementCx;
use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_ui_core::ui_spawn::{self, ButtonKind, ButtonSpec, UiLabel};
use sl_viewer_ui_widgets::floater::{
    DeferredFloaterContent, Floater, FloaterCaps, FloaterHandle, FloaterSpec, floater_shown,
    show_floater, spawn_floater,
};
use sl_viewer_world_api::AvatarState;
use sl_viewer_world_api::rlv_display::RlvDisplayFilter;
use sl_viewer_world_avatar::bake_inputs::OwnBakeInputs;

use crate::textures::{IMG_DEFAULT_AVATAR, TEXTURE_GROUPS, TextureSlot, avatar_texture_ids};

/// The window's stable id.
pub const AVATAR_TEXTURES_FLOATER_ID: &str = "avatar-textures";

/// The window's text size, in logical pixels.
const FONT_SIZE: f32 = 11.0;

/// The ordinary text colour.
const LABEL_COLOR: Color = SkinPalette::FALLBACK.text_primary;

/// The muted text colour (the captions).
const DIM_LABEL_COLOR: Color = SkinPalette::FALLBACK.text_muted;

/// The buttons' background.
const ACTION_BACKGROUND: Color = Color::srgb(0.24, 0.29, 0.38);

/// The veil over a masked swatch (the reference's `0.5, 0.5, 0.5, 0.44`).
const MASK_COLOR: Color = Color::srgba(0.5, 0.5, 0.5, 0.44);

/// The width of one slot's cell, in logical pixels.
const CELL_WIDTH: f32 = 150.0;

/// Whose textures the window shows.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AvatarTexturesTarget {
    /// The avatar, once the window was opened for one.
    pub agent: Option<AgentKey>,
}

/// The window's live parts.
#[derive(Resource, Debug)]
struct AvatarTexturesUi {
    /// The title text.
    title: Entity,
    /// Per slot: the slot, its swatch and its caption.
    slots: Vec<(TextureSlot, Entity, Entity)>,
    /// The god-only dump button.
    dump: Entity,
}

/// The window's spec, shared with the floater registry.
#[must_use]
pub fn avatar_textures_floater_spec() -> FloaterSpec {
    FloaterSpec {
        id: AVATAR_TEXTURES_FLOATER_ID,
        title: "Avatar Textures".to_owned(),
        position: Vec2::new(380.0, 120.0),
        default_size: Some(Vec2::new(540.0, 560.0)),
        min_size: Some(Vec2::new(320.0, 240.0)),
        dock_host: None,
        caps: FloaterCaps {
            resizable: true,
            minimizable: true,
            closable: true,
            dockable: false,
        },
    }
}

/// Start-up: the chrome only; the content is built on the first open.
fn spawn_avatar_textures_floater(mut commands: Commands, root: Res<UiRoot>) {
    let handle = spawn_floater(&mut commands, root.0, avatar_textures_floater_spec());
    let builder = commands.register_system(build_avatar_textures_content);
    commands
        .entity(handle.root)
        .insert(DeferredFloaterContent { builder, handle });
}

/// First-open content build.
fn build_avatar_textures_content(In(handle): In<FloaterHandle>, mut commands: Commands) {
    let (slots, dump) = spawn_avatar_textures_content(&mut commands, handle.content, FONT_SIZE);
    commands.insert_resource(AvatarTexturesUi {
        title: handle.title_text,
        slots,
        dump,
    });
}

/// The content: a scrolling column of regions, each a row of slots, with the
/// dump button at the top. Shared by the live window and its specimen.
fn spawn_avatar_textures_content(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
) -> (Vec<(TextureSlot, Entity, Entity)>, Entity) {
    let frame = commands
        .spawn((
            Node {
                display: Display::Grid,
                grid_template_columns: vec![GridTrack::flex(1.0)],
                grid_template_rows: vec![GridTrack::flex(1.0)],
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                ..default()
            },
            Name::new("avatar-textures:frame"),
            ChildOf(parent),
        ))
        .id();
    let content = commands
        .spawn((
            Node {
                grid_column: GridPlacement::start(1),
                grid_row: GridPlacement::start(1),
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                padding: UiRect::all(Val::Px(6.0)),
                overflow: Overflow::scroll_y(),
                ..column(Val::Px(6.0))
            },
            ScrollPosition::default(),
            Name::new("avatar-textures:content"),
            ChildOf(frame),
        ))
        .id();
    spawn_scrollbar(
        commands,
        frame,
        ScrollTarget::Container(content),
        Node {
            grid_column: GridPlacement::start(1),
            grid_row: GridPlacement::start(1),
            justify_self: JustifySelf::End,
            ..default()
        },
        "avatar-textures:scrollbar",
    );

    let dump = ui_spawn::spawn_button(
        commands,
        content,
        ButtonSpec::flat(UiLabel::key("avatar-textures-dump"), "avatar-textures-dump")
            .kind(ButtonKind::Headless)
            .tab_index(0)
            .colors(ACTION_BACKGROUND, ACTION_BACKGROUND)
            .label_color(LABEL_COLOR)
            .font_size(font_size),
    )
    .button;
    commands.entity(dump).insert(Node {
        display: Display::None,
        align_self: AlignSelf::Start,
        ..default()
    });
    commands.entity(dump).observe(dump_texture_ids);

    let mut slots = Vec::new();
    for group in TEXTURE_GROUPS {
        let group_row = commands
            .spawn((
                Node {
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(4.0),
                    ..row(Val::Px(4.0))
                },
                Name::new("avatar-textures:group"),
                ChildOf(content),
            ))
            .id();
        for &slot in group.slots {
            let cell = commands
                .spawn((
                    Node {
                        width: Val::Px(CELL_WIDTH),
                        align_items: AlignItems::Center,
                        ..column(Val::Px(2.0))
                    },
                    Name::new(format!("avatar-textures:{}", slot.name)),
                    ChildOf(group_row),
                ))
                .id();
            let label = commands
                .spawn((
                    Text::default(),
                    UiFont::Sans.at(font_size),
                    text_role(LABEL_COLOR),
                    Translated::new(slot.label_key),
                    Node {
                        max_width: Val::Percent(100.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                    ChildOf(cell),
                ))
                .id();
            let swatch =
                spawn_texture_swatch(commands, cell, slot.name, -1, TextureKey::from(Uuid::nil()));
            commands
                .entity(swatch)
                .insert((InteractionDisabled, LabelledBy(label)));
            commands.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(MASK_COLOR),
                Pickable::IGNORE,
                ChildOf(swatch),
            ));
            let caption = commands
                .spawn((
                    Text::default(),
                    UiFont::Sans.at(font_size),
                    text_role(DIM_LABEL_COLOR),
                    Node {
                        max_width: Val::Percent(100.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                    ChildOf(cell),
                ))
                .id();
            slots.push((slot, swatch, caption));
        }
    }
    (slots, dump)
}

/// A slot's caption: its name and the first seven characters of its texture
/// id, or `IMG_DEFAULT_AVATAR` when nothing fills it.
#[must_use]
pub fn slot_caption(slot: &TextureSlot, texture: Uuid) -> String {
    // The reference's tooltip, `name : id`, on two lines so the cell stays
    // narrow.
    if texture == IMG_DEFAULT_AVATAR {
        format!("{} :\nIMG_DEFAULT_AVATAR", slot.name)
    } else {
        let id = texture.to_string();
        format!("{} :\n{}", slot.name, id.get(..7).unwrap_or(&id))
    }
}

/// Open the window on the avatar asked for.
fn open_avatar_textures(
    mut requests: MessageReader<OpenAvatarTextures>,
    mut target: ResMut<AvatarTexturesTarget>,
    floaters: Query<(Entity, &Floater)>,
    mut panels: Query<&mut UiPanelShown>,
) {
    let Some(&OpenAvatarTextures { agent }) = requests.read().last() else {
        return;
    };
    target.agent = Some(agent);
    show_floater(&floaters, &mut panels, AVATAR_TEXTURES_FLOATER_ID);
}

/// What the window shows, bundled as one system parameter.
#[derive(bevy::ecs::system::SystemParam)]
struct TexturesView<'w, 's> {
    /// Whose textures.
    target: Res<'w, AvatarTexturesTarget>,
    /// The avatars, their bakes and names.
    avatars: Res<'w, AvatarState>,
    /// Our own worn wearables.
    inputs: Option<Res<'w, OwnBakeInputs>>,
    /// Our own agent.
    identity: Res<'w, SlIdentity>,
    /// Whether we are a god.
    god_level: Option<Res<'w, sl_viewer_social::AgentGodLevel>>,
    /// RLV's name hiding.
    rlv: RlvDisplayFilter<'w, 's>,
    /// The window's strings.
    translator: Translator<'w>,
}

/// Keep the open window in step with its avatar.
fn refresh_avatar_textures(
    view: TexturesView,
    ui: Option<Res<AvatarTexturesUi>>,
    mut texts: Query<&mut Text>,
    mut swatches: Query<&mut TextureSwatchValue>,
    mut nodes: Query<&mut Node>,
) {
    let Some(ui) = ui else {
        return;
    };
    let Some(agent) = view.target.agent else {
        return;
    };
    let base = view.translator.get("avatar-textures-title");
    let present =
        view.avatars.body_root_of(agent).is_some() || view.avatars.appearances.contains_key(&agent);
    let title = if present {
        let name = view.avatars.label_text(agent);
        format!(
            "{base}: {}",
            view.rlv.avatar_name(&view.avatars, agent, &name)
        )
    } else {
        let invalid = view.translator.get("avatar-textures-invalid");
        format!("{base}: {invalid} ({agent})")
    };
    set_text(&mut texts, ui.title, &title);

    let own = view.identity.agent_id == Some(agent);
    let ids = avatar_texture_ids(
        &view.avatars,
        view.inputs.as_deref().filter(|_inputs| own),
        agent,
    );
    for &(slot, swatch, caption) in &ui.slots {
        let texture = ids.get(slot.slot).copied().unwrap_or(IMG_DEFAULT_AVATAR);
        let shown = TextureKey::from(if texture == IMG_DEFAULT_AVATAR {
            Uuid::nil()
        } else {
            texture
        });
        if let Ok(mut value) = swatches.get_mut(swatch)
            && value.0 != shown
        {
            value.0 = shown;
        }
        set_text(&mut texts, caption, &slot_caption(&slot, texture));
    }
    let god = view.god_level.as_ref().is_some_and(|level| level.is_god());
    if let Ok(mut node) = nodes.get_mut(ui.dump) {
        let display = if god { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

/// Set `entity`'s text to `text`, when it differs.
fn set_text(texts: &mut Query<&mut Text>, entity: Entity, text: &str) {
    if let Ok(mut current) = texts.get_mut(entity)
        && current.0 != text
    {
        text.clone_into(&mut current.0);
    }
}

/// *Dump IDs to Console*: log every slot's full texture id — for a god only,
/// as in the reference.
fn dump_texture_ids(
    _activate: On<Activate>,
    target: Option<Res<AvatarTexturesTarget>>,
    avatars: Option<Res<AvatarState>>,
    inputs: Option<Res<OwnBakeInputs>>,
    identity: Option<Res<SlIdentity>>,
    god_level: Option<Res<sl_viewer_social::AgentGodLevel>>,
) {
    if !god_level.as_ref().is_some_and(|level| level.is_god()) {
        return;
    }
    let (Some(agent), Some(avatars)) = (target.and_then(|target| target.agent), avatars) else {
        return;
    };
    let own = identity.and_then(|identity| identity.agent_id) == Some(agent);
    let ids = avatar_texture_ids(&avatars, inputs.as_deref().filter(|_inputs| own), agent);
    for group in TEXTURE_GROUPS {
        for slot in group.slots {
            let texture = ids.get(slot.slot).copied().unwrap_or(IMG_DEFAULT_AVATAR);
            info!("Avatar textures: {} {texture}", slot.name);
        }
    }
}

/// The window's gallery specimen: the chrome's content with sample captions.
pub fn spawn_avatar_textures_specimen(
    commands: &mut Commands,
    parent: Entity,
    cx: ElementCx,
) -> Entity {
    let (slots, _dump) = spawn_avatar_textures_content(commands, parent, cx.font_size);
    for (index, &(slot, _swatch, caption)) in slots.iter().enumerate() {
        let texture = if index % 3 == 0 {
            Uuid::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0)
        } else {
            IMG_DEFAULT_AVATAR
        };
        commands
            .entity(caption)
            .insert(Text::new(slot_caption(&slot, texture)));
    }
    parent
}

/// The plugin for the Avatar Textures window.
#[derive(Debug, Clone, Copy, Default)]
pub struct AvatarTexturesFloaterPlugin;

impl Plugin for AvatarTexturesFloaterPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AvatarTexturesTarget>()
            .add_message::<OpenAvatarTextures>()
            .add_systems(
                Startup,
                spawn_avatar_textures_floater.after(UiScaffoldSystems::SpawnRoot),
            )
            .add_systems(
                Update,
                (
                    open_avatar_textures,
                    refresh_avatar_textures.run_if(floater_shown(AVATAR_TEXTURES_FLOATER_ID)),
                )
                    .chain(),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::slot_caption;
    use crate::textures::{IMG_DEFAULT_AVATAR, TEXTURE_GROUPS};
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    /// A caption names the slot and the start of its id, or the default
    /// texture's name.
    #[test]
    fn a_caption_names_the_slot_and_its_short_id() -> Result<(), String> {
        let slot = TEXTURE_GROUPS
            .first()
            .and_then(|group| group.slots.first())
            .ok_or("the hair group comes first")?;
        assert_eq!(
            slot_caption(slot, IMG_DEFAULT_AVATAR),
            "hair-baked :\nIMG_DEFAULT_AVATAR"
        );
        assert_eq!(
            slot_caption(
                slot,
                Uuid::from_u128(0xabcd_ef01_2345_6789_abcd_ef01_2345_6789)
            ),
            "hair-baked :\nabcdef0"
        );
        Ok(())
    }
}
