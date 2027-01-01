//! Carries a [`WindowAttentionRequest`] to the window system: the desktop is
//! asked to draw attention to the viewer window (a flashing taskbar entry, an
//! urgent window on Wayland) for the requested time, and asked to stop once it
//! runs out or the window is focused — the reference's `LLWindow::flashIcon`
//! and `maybeStopFlashIcon`. What asks, and when, is
//! `sl_viewer_people::incoming_im`'s.
//!
//! Bevy's `Window` has no attention request, so this reaches the `winit`
//! window behind the primary window through `bevy_winit`'s main-thread
//! `WINIT_WINDOWS`. A window with no platform window behind it (an off-screen
//! or headless run) is simply not asked.

use std::time::Duration;

use bevy::ecs::system::NonSendMarker;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy::winit::WINIT_WINDOWS;
use sl_viewer_people::incoming_im::WindowAttentionRequest;
use winit::window::UserAttentionType;

/// Applies the attention requests to the primary window.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct WindowAttentionPlugin;

impl Plugin for WindowAttentionPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(First, read_first_focus)
            .add_systems(Last, apply_window_attention);
    }
}

/// Correct the focus of a window that opened without it. Bevy takes a new
/// window for focused until an event says otherwise, and none comes for one the
/// desktop opened in the background, so the viewer would think itself looked at
/// until the user's first visit, and never ask for attention. Done once, when
/// the platform window is there; the events tell every change after that.
fn read_first_focus(
    mut windows: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    mut done: Local<bool>,
    _main_thread: NonSendMarker,
) {
    if *done {
        return;
    }
    let Ok((entity, mut window)) = windows.single_mut() else {
        return;
    };
    WINIT_WINDOWS.with_borrow(|winit_windows| {
        if let Some(winit_window) = winit_windows.get_window(entity) {
            *done = true;
            if window.focused && !winit_window.has_focus() {
                window.focused = false;
            }
        }
    });
}

/// Ask for, extend and end the desktop's attention. A request while one is
/// running extends it to whichever ends later, as `flashIcon` does.
fn apply_window_attention(
    mut requests: MessageReader<WindowAttentionRequest>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    time: Res<Time<Real>>,
    mut until: Local<Option<Duration>>,
    _main_thread: NonSendMarker,
) {
    let Ok((entity, window)) = windows.single() else {
        requests.clear();
        return;
    };
    let now = time.elapsed();
    let mut ask = false;
    for request in requests.read() {
        if window.focused {
            continue;
        }
        let ends = now.saturating_add(Duration::from_secs_f32(request.seconds.max(0.0)));
        *until = Some(until.map_or(ends, |current| current.max(ends)));
        ask = true;
    }
    let attention = if ask {
        Some(UserAttentionType::Informational)
    } else if until.is_some_and(|ends| window.focused || now >= ends) {
        *until = None;
        None
    } else {
        return;
    };
    WINIT_WINDOWS.with_borrow(|winit_windows| {
        if let Some(winit_window) = winit_windows.get_window(entity) {
            winit_window.request_user_attention(attention);
        }
    });
}
