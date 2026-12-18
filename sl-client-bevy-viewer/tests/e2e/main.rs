//! The end-to-end tier: the assembled viewer driven against a fake grid, or a
//! live one with `SL_E2E_GRID=opensim|aditi`, through the `sl-e2e` stage.
//!
//! One test binary, one module per area. Each test file used to be a binary
//! of its own, and each linked the whole viewer: 24 links of about 1.8 GB on
//! every change to the viewer or the stage. nextest still runs every test in
//! a process of its own, so the tests stay as independent as they were.
//! Pick an area with a filter, e.g.
//! `cargo nextest run -p sl-client-bevy-viewer --test e2e -E 'test(/^objects::/)'`.

mod arrival;
mod build_general;
mod buying;
mod collisions;
mod double_click;
mod environment;
mod estate_owner;
mod handover;
mod land_objects;
mod land_owner;
mod live_checks;
mod login;
mod login_screen;
mod movement;
mod objects;
mod parcel_media;
mod particles;
mod pilot;
mod preferences;
mod prim_media;
mod relog;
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
mod windows;
