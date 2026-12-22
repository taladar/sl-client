use std::sync::Arc;

use bevy::prelude::*;
use bytes::Bytes;
use pretty_assertions::assert_eq;
use sl_client_bevy::{DecodedTexture, DiscardLevel};

use super::{RlvOverlayTouch, mask_at, mask_cell};

/// A 4×4 texture of `components` components whose alpha is opaque in its
/// left half and clear in its right.
fn half_opaque(components: u16) -> Arc<DecodedTexture> {
    let pixels: Vec<u8> = (0..16_u8)
        .flat_map(|texel| {
            let alpha = if texel % 4 < 2 { 0xFF } else { 0x00 };
            [0x80, 0x80, 0x80, alpha]
        })
        .collect();
    Arc::new(DecodedTexture::new(
        4,
        4,
        components,
        DiscardLevel::FULL,
        Bytes::from(pixels),
        None,
    ))
}

/// A touch block over a 200×100 window.
fn touch(masks: Vec<Option<Arc<DecodedTexture>>>) -> RlvOverlayTouch {
    RlvOverlayTouch {
        masks,
        window: Vec2::new(200.0, 100.0),
    }
}

#[test]
fn the_mask_cell_is_the_floor_clamped_to_the_last() {
    assert_eq!(mask_cell(0.0, 2), 0);
    assert_eq!(mask_cell(0.49, 2), 0);
    assert_eq!(mask_cell(0.5, 2), 1);
    assert_eq!(mask_cell(1.0, 2), 1);
    assert_eq!(mask_cell(0.7, 0), 0);
}

#[test]
fn the_mask_follows_the_texture_alpha() {
    let texture = half_opaque(4);
    assert!(mask_at(&texture, Vec2::new(0.1, 0.5)));
    assert!(!mask_at(&texture, Vec2::new(0.9, 0.5)));
}

#[test]
fn a_texture_without_alpha_has_no_mask_and_blocks() {
    let texture = half_opaque(3);
    assert!(mask_at(&texture, Vec2::new(0.9, 0.5)));
}

#[test]
fn the_cursor_is_measured_across_the_window() {
    let block = touch(vec![Some(half_opaque(4))]);
    assert!(block.blocks(Vec2::new(20.0, 50.0)));
    assert!(!block.blocks(Vec2::new(180.0, 50.0)));
}

#[test]
fn an_undecoded_texture_blocks_everywhere() {
    let block = touch(vec![None]);
    assert!(block.blocks(Vec2::new(180.0, 50.0)));
}

#[test]
fn nothing_blocks_without_a_touch_blocking_overlay() {
    assert!(!touch(Vec::new()).blocks(Vec2::new(20.0, 50.0)));
}
