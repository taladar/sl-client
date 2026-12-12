//! Procedural **mesh** fixtures shared by every sl-client test tier and by the
//! viewer's render scenes.
//!
//! [`mesh`] is the static fixture cube; [`rigged`] is the skinned half — the
//! two-bone cylinder whose deformation has a closed form, the two-bone strip
//! the render baseline draws, and the deliberately malformed rigs beside them.
//! For an oracle to mean the same thing in two tiers the generator has to be
//! one, and these are the only generators of rigged geometry in the workspace.
//!
//! Why a crate of their own rather than modules of `sl-test-assets`, which
//! re-exports them under the same paths: the viewer's render scenes (in
//! `sl-viewer-render-fixtures`) draw the strip, and the viewer binary links
//! those scenes through its gallery as an *ordinary* dependency. Whatever the
//! generator's crate depends on therefore ships in the viewer. These modules
//! need `sl-mesh` and nothing else, while `sl-test-assets` brings a Vorbis
//! encoder built from C and the object-asset writer — measured with
//! `cargo tree` when the strip moved here (2026-12-12).

pub mod mesh;
pub mod rigged;
