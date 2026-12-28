//! **Animation Info**: what every avatar is playing, written above it —
//! Develop ▸ Avatar ▸ *Animation Info* in the reference
//! (`LLVOAvatar::sShowAnimationDebug`, `updateAnimationDebugText`).
//!
//! While it is on, each avatar's tag carries one extra line per animation it
//! is playing, most recently started first, in the reference's form
//! `name* - priority`:
//!
//! - **name** is the built-in's name where the animation is one (`walk`,
//!   `dance1`), and otherwise its id — but only on the own avatar, or for a
//!   god. Anyone else's uploaded animations read as the nil id, as the
//!   reference's do: an id is what it takes to play somebody's animation
//!   yourself.
//! - **`*`** marks an animation the simulator is signalling, as against one
//!   that is easing out after a stop, or one this viewer plays by itself (the
//!   own avatar's locomotion and typing).
//! - **priority** is the motion's base priority, or `?` while its asset has
//!   not decoded — or never will, for a procedural built-in such as `walk`,
//!   which the reference plays from code at a priority this viewer does not
//!   model.
//!
//! The lines go on the name tag rather than on a text of their own, as the
//! complexity lines do, so a hidden tag hides them too. The reference also
//! names an uploaded animation's source (`(inventory)`, `(att:…)`,
//! `(in-world)`) on the own avatar, and leaves out motions too small on screen
//! to matter; neither is done here.

use bevy::prelude::*;
use sl_client_bevy::Uuid;

use crate::animations::PlayingAnimation;

/// Whether Animation Info is on.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AnimationInfo {
    /// Whether the lines are shown.
    pub shown: bool,
}

/// Turn Animation Info on or off (the menu's check item).
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToggleAnimationInfo;

/// Carry out this frame's toggles.
pub(crate) fn toggle_animation_info(
    mut toggles: MessageReader<ToggleAnimationInfo>,
    mut info: ResMut<AnimationInfo>,
) {
    for ToggleAnimationInfo in toggles.read() {
        info.shown = !info.shown;
    }
}

/// The plugin for Animation Info: the switch and its toggle.
#[derive(Debug, Default)]
pub struct AnimationInfoPlugin;

impl Plugin for AnimationInfoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AnimationInfo>()
            .add_message::<ToggleAnimationInfo>()
            .add_systems(Update, toggle_animation_info);
    }
}

/// The Animation Info lines of one avatar playing `playing` (most recently
/// started first), with the simulator signalling `signalled`. `reveal_ids`
/// is whether an uploaded animation may be named by its id: the own avatar,
/// or a god looking.
#[must_use]
pub fn animation_info_lines(
    playing: &[PlayingAnimation],
    signalled: &[Uuid],
    reveal_ids: bool,
) -> Vec<String> {
    playing
        .iter()
        .map(|animation| {
            let name = sl_anim::builtin_animation(animation.id).map_or_else(
                || {
                    if reveal_ids {
                        animation.id.to_string()
                    } else {
                        Uuid::nil().to_string()
                    }
                },
                |builtin| builtin.name.to_owned(),
            );
            let tag = if signalled.contains(&animation.id) && !animation.stopping {
                "*"
            } else {
                ""
            };
            let priority = animation
                .priority
                .map_or_else(|| "?".to_owned(), |priority| priority.to_string());
            format!("{name}{tag} - {priority}")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::animation_info_lines;
    use crate::animations::PlayingAnimation;
    use pretty_assertions::assert_eq;
    use sl_client_bevy::Uuid;

    /// A playing animation with `priority`, still signalled unless `stopping`.
    fn playing(id: Uuid, priority: Option<i32>, stopping: bool) -> PlayingAnimation {
        PlayingAnimation {
            id,
            sequence: 1,
            time: 0.0,
            duration: None,
            loops: None,
            priority,
            stopping,
        }
    }

    /// A built-in reads by name, an uploaded one by its id only where ids are
    /// revealed, and the star marks what the simulator still signals.
    #[test]
    fn the_lines_name_the_signalled_animations_and_their_priorities() -> Result<(), String> {
        let dance = sl_anim::builtin_animation_by_name("dance1")
            .map(|builtin| builtin.id)
            .ok_or("dance1 is a built-in")?;
        let uploaded = Uuid::from_u128(0xabc);
        let set = [
            playing(uploaded, Some(4), false),
            playing(dance, None, true),
        ];
        assert_eq!(
            animation_info_lines(&set, &[uploaded, dance], true),
            vec![format!("{uploaded}* - 4"), "dance1 - ?".to_owned()]
        );
        assert_eq!(
            animation_info_lines(&set, &[uploaded], false),
            vec![format!("{}* - 4", Uuid::nil()), "dance1 - ?".to_owned()]
        );
        Ok(())
    }
}
