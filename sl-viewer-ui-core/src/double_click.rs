//! The app's one double-click window.
//!
//! Every surface that tells a double click from two single clicks by timing
//! the presses itself — an inventory row, a radar row, a friend, a group, a
//! world click — asks this window how far apart two presses may be. It is the
//! picking plugin's [`PickingSettings::multi_click_interval`], the same one
//! picking counts
//! [`PointerPress::count`](bevy::picking::events::PointerPress::count) with, so a list and a widget never disagree about one gesture.
//!
//! The interval is the user's: the `DoubleClickInterval` preference
//! ([`SETTING_DOUBLE_CLICK_INTERVAL`], Preferences ▸ General ▸ Interface)
//! drives the picking settings through [`apply_double_click_interval`]. The
//! reference viewer has no such preference because it takes the operating
//! system's double-click time; the windowing layer here does not expose one, so
//! the preference stands in for the desktop setting and defaults to the
//! half-second desktops commonly ship with.
//!
//! It is also what the synthetic input pins while it plays a click
//! ([`crate::synthetic_input`]): a double click played two frames apart is
//! one however long those frames took, which a constant measured on the frame
//! clock is not — at a few frames a second each frame can advance the clock by
//! a quarter of a second, and a 0.35 s window then misses a double click that
//! is two frames long.
//!
//! The surfaces that also judge where the two presses landed (the world, the
//! minimap, the world map) share one travel limit,
//! [`DOUBLE_CLICK_SLOP_PX`], through [`DoubleClickWindow::holds_at`].

use core::time::Duration;

use bevy::ecs::system::SystemParam;
use bevy::picking::PickingSettings;
use bevy::prelude::*;
use sl_settings::SettingValue;
use sl_viewer_settings::ViewerSettings;

use crate::synthetic_input::SyntheticInput;

/// The window, in seconds, in a host with no picking settings to say (a
/// headless fixture): picking's own default, which is also the preference's.
pub const FALLBACK_DOUBLE_CLICK_SECS: f64 = 0.5;

/// The preference holding the double-click window, in seconds.
pub const SETTING_DOUBLE_CLICK_INTERVAL: &str = "DoubleClickInterval";

/// The shortest window the preference accepts, in seconds: below it two
/// deliberate presses are hard to get in.
pub const DOUBLE_CLICK_INTERVAL_MIN: f32 = 0.15;

/// The longest window the preference accepts, in seconds: above it two
/// separate single clicks start to read as one double click.
pub const DOUBLE_CLICK_INTERVAL_MAX: f32 = 1.5;

/// How far, in logical pixels, the cursor may travel between the two presses
/// of a double click on a surface that checks it (the world, the minimap, the
/// world map).
pub const DOUBLE_CLICK_SLOP_PX: f32 = 6.0;

/// The settings section the preference lives in, beside the UI scale.
const UI_SECTION: &[&str] = &["ui"];

/// Register the double-click preference. Its default is
/// [`FALLBACK_DOUBLE_CLICK_SECS`], picking's own, so an untouched store
/// changes nothing.
pub fn register_settings(settings: &mut ViewerSettings) {
    settings.register_in(
        UI_SECTION,
        SETTING_DOUBLE_CLICK_INTERVAL,
        SettingValue::F32(default_interval_secs()),
        "setting-desc-DoubleClickInterval",
    );
}

/// [`FALLBACK_DOUBLE_CLICK_SECS`] as the preference's `f32`.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a half-second is exact in f32"
)]
const fn default_interval_secs() -> f32 {
    FALLBACK_DOUBLE_CLICK_SECS as f32
}

/// Drive the picking settings' multi-click interval from the
/// [`SETTING_DOUBLE_CLICK_INTERVAL`] preference, clamped to
/// [`DOUBLE_CLICK_INTERVAL_MIN`]..=[`DOUBLE_CLICK_INTERVAL_MAX`].
///
/// It writes only when the *preference* changes (the first frame counts), not
/// whenever the picking settings disagree with it, because those have a second
/// owner: a synthetic click pins the interval while it plays and puts the old
/// one back afterwards. A change that arrives while such a pin holds waits for
/// it to end, so the pin's restore cannot undo it.
pub fn apply_double_click_interval(
    settings: Option<Res<ViewerSettings>>,
    synthetic: Option<Res<SyntheticInput>>,
    picking: Option<ResMut<PickingSettings>>,
    mut applied: Local<Option<f32>>,
) {
    let (Some(settings), Some(mut picking)) = (settings, picking) else {
        return;
    };
    let Ok(stored) = settings.store().get_f32(SETTING_DOUBLE_CLICK_INTERVAL) else {
        return;
    };
    if applied.is_some_and(|applied| applied.to_bits() == stored.to_bits()) {
        return;
    }
    if synthetic.is_some_and(|synthetic| synthetic.pins_the_interval()) {
        return;
    }
    let want =
        Duration::from_secs_f32(stored.clamp(DOUBLE_CLICK_INTERVAL_MIN, DOUBLE_CLICK_INTERVAL_MAX));
    if picking.multi_click_interval != want {
        picking.multi_click_interval = want;
    }
    *applied = Some(stored);
}

/// The app's double-click window, read from its picking settings, and the
/// clock presses are timed on. See the [module documentation](self).
#[derive(Debug, SystemParam)]
pub struct DoubleClickWindow<'w> {
    /// The clock presses are timed on: the app's [`Time`], whose elapsed
    /// seconds every tracker stores.
    time: Option<Res<'w, Time>>,
    /// The picking settings whose multi-click interval is the window. Absent
    /// in a host without picking, which then uses
    /// [`FALLBACK_DOUBLE_CLICK_SECS`].
    picking: Option<Res<'w, PickingSettings>>,
}

impl DoubleClickWindow<'_> {
    /// The time, in seconds since startup, to stamp a press with — zero in a
    /// host with no clock, where nothing is ever a double click's second half
    /// by timing alone.
    #[must_use]
    pub fn now_secs(&self) -> f64 {
        self.time
            .as_ref()
            .map_or(0.0, |time| time.elapsed_secs_f64())
    }

    /// How far apart, in seconds, two presses may be and still be one double
    /// click.
    #[must_use]
    pub fn interval_secs(&self) -> f64 {
        self.picking
            .as_ref()
            .map_or(FALLBACK_DOUBLE_CLICK_SECS, |picking| {
                picking.multi_click_interval.as_secs_f64()
            })
    }

    /// Whether a press `elapsed_secs` after the one before completes a double
    /// click with it.
    #[must_use]
    pub fn holds(&self, elapsed_secs: f64) -> bool {
        elapsed_secs <= self.interval_secs()
    }

    /// Whether a press `elapsed_secs` after the one before, and
    /// `travel_px` logical pixels away from it, completes a double click with
    /// it: within the window, and within [`DOUBLE_CLICK_SLOP_PX`].
    #[must_use]
    pub fn holds_at(&self, elapsed_secs: f64, travel_px: f32) -> bool {
        self.holds(elapsed_secs) && travel_px <= DOUBLE_CLICK_SLOP_PX
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use bevy::ecs::system::SystemState;
    use bevy::picking::PickingSettings;
    use bevy::prelude::*;
    use pretty_assertions::{assert_eq, assert_ne};
    use sl_settings::{Scope, SettingValue, SettingsStore};
    use sl_viewer_settings::ViewerSettings;

    use super::{
        DOUBLE_CLICK_INTERVAL_MAX, DOUBLE_CLICK_INTERVAL_MIN, DOUBLE_CLICK_SLOP_PX,
        DoubleClickWindow, FALLBACK_DOUBLE_CLICK_SECS, SETTING_DOUBLE_CLICK_INTERVAL,
        apply_double_click_interval, register_settings,
    };
    use crate::synthetic_input::{InputAction, SyntheticInput, SyntheticInputPlugin};

    /// The window is the picking settings' multi-click interval — so a pinned
    /// interval (the synthetic input's two-frame double click) holds however
    /// long the frames took — and picking's own default without them.
    #[test]
    fn the_window_is_the_picking_interval() -> Result<(), Box<dyn core::error::Error>> {
        let mut world = World::new();
        let mut state = SystemState::<DoubleClickWindow>::new(&mut world);
        {
            let window = state.get(&world)?;
            assert!((window.interval_secs() - FALLBACK_DOUBLE_CLICK_SECS).abs() < f64::EPSILON);
            assert!(window.holds(0.45));
            assert!(!window.holds(0.6));
            assert!(
                window.now_secs().abs() < f64::EPSILON,
                "no clock reads zero"
            );
        }

        world.insert_resource(PickingSettings {
            multi_click_interval: Duration::MAX,
            ..PickingSettings::default()
        });
        world.insert_resource(Time::<()>::default());
        let mut state = SystemState::<DoubleClickWindow>::new(&mut world);
        let window = state.get(&world)?;
        assert!(
            window.holds(0.5),
            "two starved frames apart is still one double click"
        );
        assert!(window.holds(3600.0));
        Ok(())
    }

    /// A press is a double click's second half only within both the window
    /// and the shared travel limit.
    #[test]
    fn holds_at_checks_time_and_travel() -> Result<(), Box<dyn core::error::Error>> {
        let mut world = World::new();
        let mut state = SystemState::<DoubleClickWindow>::new(&mut world);
        let window = state.get(&world)?;
        assert!(window.holds_at(0.2, DOUBLE_CLICK_SLOP_PX));
        assert!(!window.holds_at(0.2, DOUBLE_CLICK_SLOP_PX + 0.5));
        assert!(!window.holds_at(0.6, 0.0));
        Ok(())
    }

    /// A headless app running the applier over a registered store, with
    /// picking settings and the synthetic input.
    fn applier_app() -> App {
        let mut settings = ViewerSettings::from_store_for_test(SettingsStore::new());
        register_settings(&mut settings);
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::input::InputPlugin,
            bevy::window::WindowPlugin {
                primary_window: Some(Window::default()),
                primary_cursor_options: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
            },
            SyntheticInputPlugin,
        ))
        .insert_resource(settings)
        .init_resource::<PickingSettings>()
        .add_systems(Update, apply_double_click_interval);
        app
    }

    /// The picking interval the app is running with.
    fn interval(app: &App) -> Duration {
        app.world()
            .resource::<PickingSettings>()
            .multi_click_interval
    }

    /// Store a preference value.
    fn set_preference(app: &mut App, secs: f32) {
        app.world_mut().resource_mut::<ViewerSettings>().set(
            Scope::Global,
            SETTING_DOUBLE_CLICK_INTERVAL,
            SettingValue::F32(secs),
        );
    }

    /// An untouched store keeps picking's default; an edited preference
    /// reaches the picking settings, clamped to its range at both ends.
    #[test]
    fn the_preference_drives_the_picking_interval() {
        let mut app = applier_app();
        app.update();
        assert_eq!(
            interval(&app),
            PickingSettings::default().multi_click_interval
        );

        set_preference(&mut app, 0.3);
        app.update();
        assert_eq!(interval(&app), Duration::from_secs_f32(0.3));

        set_preference(&mut app, 0.0);
        app.update();
        assert_eq!(
            interval(&app),
            Duration::from_secs_f32(DOUBLE_CLICK_INTERVAL_MIN)
        );

        set_preference(&mut app, 60.0);
        app.update();
        assert_eq!(
            interval(&app),
            Duration::from_secs_f32(DOUBLE_CLICK_INTERVAL_MAX)
        );
    }

    /// An unchanged preference leaves the picking settings alone, so another
    /// owner's write (a test pinning zero, a synthetic click) is not undone on
    /// the next frame.
    #[test]
    fn an_unchanged_preference_does_not_fight_another_writer() {
        let mut app = applier_app();
        app.update();
        app.world_mut()
            .resource_mut::<PickingSettings>()
            .multi_click_interval = Duration::ZERO;
        app.update();
        app.update();
        assert_eq!(interval(&app), Duration::ZERO);
    }

    /// A preference change made while a synthetic double click pins the
    /// interval waits for the click to finish and put its saved interval
    /// back, then lands — rather than being overwritten by that restore.
    #[test]
    fn a_change_during_a_synthetic_pin_lands_after_it() {
        let mut app = applier_app();
        app.update();
        app.world_mut()
            .resource_mut::<SyntheticInput>()
            .enqueue(InputAction::double_click(Vec2::ONE, MouseButton::Left));
        // The first frame starts the click, which pins the interval.
        app.update();
        assert_ne!(
            interval(&app),
            PickingSettings::default().multi_click_interval,
            "the click pins its own interval"
        );
        set_preference(&mut app, 0.8);
        for _ in 0..16 {
            if app.world().resource::<SyntheticInput>().is_idle() {
                break;
            }
            app.update();
        }
        app.update();
        assert_eq!(interval(&app), Duration::from_secs_f32(0.8));
    }
}
