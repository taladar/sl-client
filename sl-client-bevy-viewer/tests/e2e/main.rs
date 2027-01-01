//! The end-to-end tier: the assembled viewer driven against a fake grid, or a
//! live one with `SL_E2E_GRID=opensim|aditi`, through the `sl-e2e` stage.
//!
//! One test binary, one module per area. Each test file used to be a binary
//! of its own, and each linked the whole viewer: 24 links of about 1.8 GB on
//! every change to the viewer or the stage. nextest still runs every test in
//! a process of its own, so the tests stay as independent as they were.
//! Pick an area with a filter, e.g.
//! `cargo nextest run -p sl-client-bevy-viewer --test e2e -E 'test(/^objects::/)'`.

/// The test process's allocator, where the in-process backend's viewers live
/// ([[test-e2e-in-process-relog-keeps-memory]]). A stage that relogs builds a
/// new viewer App for each session and releases the last one; glibc's malloc
/// kept most of what a released session freed and did not reuse it, so three
/// aditi sessions in one process grew from 12.0 GiB to 16.9 GiB and more after
/// two releases, and were once killed for memory. Under jemalloc each session
/// peaked at about 9.5 GiB and each release came back to about 4.8 GiB. The
/// shipped viewer keeps the system allocator: it never builds a second App.
/// `profile-tracy-memory` installs Bevy's own allocator, which wins there.
#[cfg(not(feature = "profile-tracy-memory"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod ambient_wind;
mod animation_explorer;
mod arrival;
mod avatar_align;
mod build_general;
mod build_physics;
mod buying;
mod collisions;
mod double_click;
mod environment;
mod estate_owner;
mod handover;
mod hover_height;
mod land_objects;
mod land_owner;
mod live_checks;
mod login;
mod login_screen;
mod map_destination;
mod map_tracking;
mod movement;
mod objects;
mod outfits;
mod parcel_media;
mod particles;
mod pilot;
mod places;
mod preferences;
mod prim_media;
mod relog;
mod resync_animations;
mod rlv;
mod running_scripts;
mod script_control;
mod script_dialog;
mod script_errors;
mod script_permissions;
mod scripts_scene;
mod sit;
mod stage;
mod stop_animations;
mod telehub;
mod teleport_back;
mod terrain;
mod top_objects;
mod two_avatars;
mod validation;
mod wear;
mod wearable_favorites;
mod windows;
