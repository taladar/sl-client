//! World-space avatar name-tag billboards — the reference feature's rendering
//! (`llhudnametag.cpp`, `llvoavatar.cpp::idleUpdateNameTag`), replacing the old
//! screen-space overlay-camera projection this viewer used to draw.
//!
//! Each tag is a small mesh authored in **tag-local physical pixels ÷ 1024**
//! around the bubble centre — an SDF rounded-rect backdrop, drop-shadow glyph
//! copies, then the glyph quads — drawn by the main world camera in the
//! transparent phase ([`AlphaMode::Blend`]: no depth write, and — as in the
//! reference, which draws this text into a framebuffer with no scene depth in it
//! at all — no depth *test* either, so a tag is readable through a wall and
//! through the sea), so depth sorting and distance fade come from the world pass
//! rather than special-cased projection code. The
//! vertex shader (`name_tag.wesl`) expands the mesh into a camera-facing
//! billboard whose **on-screen size is constant at every distance** (the
//! reference's pixel-vector behaviour), pulls it toward the camera by the
//! avatar's radius so the tag is not swallowed by its own avatar's head, and
//! applies the reference's distance fade in-shader.
//!
//! Per-frame state deliberately never touches a material asset (mutating one
//! recreates its whole bind group): the anchor position rides the entity
//! [`Transform`], and the anti-overlap screen offset rides the per-instance
//! [`MeshTag`] (packed by `pack_mesh_tag`).
//!
//! Camera queries here must stay qualified `With<ViewerCamera>` — the P33.2
//! reflection-probe cameras make any unqualified `single()` fail every frame
//! (roadmap `viewer-name-tags-lost-to-probe-cameras`). Tag entities are
//! **top-level** (never children of the avatar anchor, whose
//! `Propagate(dynamic_render_layers())` would leak the probe layer onto them)
//! and carry the world-anchored UI's layer only
//! ([`WORLD_UI_LAYER`](sl_viewer_kit::probe_layers::WORLD_UI_LAYER)), so probe
//! cameras never see a tag and a frame taken without the UI holds none.
//!
//! # Why this is in the object layer
//!
//! It is named for the avatar feature but it is **not** the avatar layer's: the
//! same renderer draws an object's `llSetText` floating text
//! ([`crate::hover_text`]), and the plugin's one chain deliberately interleaves
//! the two so a settings change and a content change reach the same frame's
//! meshes. It therefore has to sit below both of its users, and the object
//! layer is the lower one — which is also why the marker the placement queries
//! by ([`NameTag`]) lives here rather than with the avatar composer that fills
//! the tag in. The vocabulary the two writers share ([`TagContent`],
//! [`TagLine`], [`TagLineSize`]) sits lower still, in the world API, so a
//! reader of what a tag says needs no renderer; it is re-exported here.

use bevy::asset::{Asset, load_internal_asset, uuid_handle};
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::entity::EntityHashSet;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use bevy::text::{
    ComputedTextBlock, FontAtlasSet, FontCx, LayoutCx, LetterSpacing, LineHeight, ScaleCx,
    TextBounds, TextElement, TextLayoutInfo, TextPipeline, TextReader, TextSection,
};
use bevy::window::PrimaryWindow;

use sl_client_bevy::{AgentKey, SlIdentity};

use sl_viewer_ui_core::ui_font::UiFont;
use sl_viewer_world_api::{AvatarAnchor, AvatarPickTarget};

/// The internal handle the name-tag shader (`name_tag.wesl`) is loaded under,
/// so the material can reference it without an on-disk asset path.
const NAME_TAG_SHADER_HANDLE: Handle<Shader> = uuid_handle!("7c2f31d8-9b4a-4e0f-8a67-2d5c90e1b3f4");

/// Tag-local mesh units per physical pixel: positions are authored as pixels ÷
/// 1024 (exact in `f32`) so the mesh AABB stays tiny and the transparent-phase
/// sort key — the transformed AABB centre — stays on the anchor position.
pub(crate) const TAG_UNITS_PER_PIXEL: f32 = 1.0 / 1024.0;

/// The reference's horizontal bubble padding, physical px each side
/// (`llhudnametag.cpp` `HORIZONTAL_PADDING` 16, halved per side there because
/// it pads the summed width; we keep the summed value and split it in the
/// builder).
pub(crate) const HORIZONTAL_PADDING_PX: f32 = 16.0;

/// The reference's vertical bubble padding, physical px total
/// (`llhudnametag.cpp` `VERTICAL_PADDING` 12).
pub(crate) const VERTICAL_PADDING_PX: f32 = 12.0;

/// The reference's leading between text lines, logical px
/// (`llhudnametag.cpp` `LINE_PADDING` 3).
pub(crate) const LINE_PADDING_PX: f32 = 3.0;

/// The reference's maximum tag text width, logical px, before word-wrap
/// (`llhudnametag.cpp` `NAMETAG_MAX_WIDTH` 298 — "fits 31 M's").
pub(crate) const MAX_TAG_WIDTH_PX: f32 = 298.0;

/// The screen-space lift above the anchor, **logical** px (the reference's
/// `NAMETAG_VERTICAL_SCREEN_OFFSET` 25, `llvoavatar.cpp`). Baked into the tag
/// mesh (where the layout scale factor is known), so the whole bubble floats
/// this far above the projected anchor point.
pub(crate) const BASE_LIFT_PX: f32 = 25.0;

/// Default distance at which a tag starts fading, metres (the reference's
/// `CHAT_NORMAL_RADIUS` 20 — `setFadeDistance(CHAT_NORMAL_RADIUS, 5)`).
pub const DEFAULT_FADE_START_METRES: f32 = 20.0;

/// Default fade range, metres: a tag is fully gone `FadeRange` past the fade
/// start (reference: 5 m, so tags vanish at 25 m).
pub const DEFAULT_FADE_RANGE_METRES: f32 = 5.0;

// Every tag-surface knob is bound by the preferences general tab, so the keys
// live in `sl-viewer-settings`; the defaults above and the drawing below stay
// here. `SETTING_SHOW_NAME_TAGS` and `SETTING_SHOW_OWN_NAME_TAG` are honoured
// by `follow_tag_anchors`; the full reference toggle set is the separate
// `viewer-name-tags-preferences` task.
pub use sl_viewer_settings::keys::name_tag_billboard::{
    SETTING_BUBBLE_OPACITY, SETTING_FADE_RANGE, SETTING_FADE_START, SETTING_LEGACY_POSITION,
    SETTING_SHOW_BRIEFLY, SETTING_SHOW_NAME_TAGS, SETTING_SHOW_OWN_NAME_TAG, SETTING_SHOW_TIME,
    SETTING_Z_OFFSET,
};

/// How long a tag shows in the brief mode by default, seconds (the reference
/// `RenderNameShowTime`).
pub const DEFAULT_SHOW_TIME_SECONDS: f32 = 10.0;

/// How long a tag takes to fade out at the end of its brief showing, seconds
/// (the reference `RenderNameFadeDuration`, a debug-only knob kept constant
/// here).
const BRIEF_FADE_SECONDS: f32 = 1.0;

/// The neutral [`MeshTag`] value: no anti-overlap offset (both 12-bit
/// components at their bias) and full opacity.
pub(crate) const NEUTRAL_MESH_TAG: u32 = 0x8008_00FF;

/// The bias added to each signed offset component when packing into its
/// 12-bit field of a [`MeshTag`] (mirrors `TAG_OFFSET_BIAS` in
/// `name_tag.wesl`).
const TAG_OFFSET_BIAS: i32 = 0x800;

/// The largest offset component a [`MeshTag`] carries, physical px — well
/// past the solver's bound of one and a half tag heights.
const TAG_OFFSET_LIMIT: f32 = 2047.0;

/// Pack a tag's per-instance state into its [`MeshTag`]: the billboard-local
/// anti-overlap offset (physical px, +y up), each component rounded to whole
/// pixels, biased by `+2048` and clamped into 12 bits (x in bits 20–31, y in
/// bits 8–19), and the tag's own opacity (the brief mode's fade) in the low
/// byte.
pub(crate) fn pack_mesh_tag(offset: Vec2, alpha: f32) -> u32 {
    /// Round one component to whole pixels and clamp it into the biased range.
    fn pack_component(value: f32) -> u32 {
        // NaN falls out as the neutral bias (`clamp` keeps ±∞ in range, and a
        // NaN comparison makes both branches of `clamp` false → use 0.0).
        let rounded = if value.is_finite() {
            value.round()
        } else {
            0.0
        };
        let clamped = rounded.clamp(-TAG_OFFSET_LIMIT - 1.0, TAG_OFFSET_LIMIT);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "clamped to the 12-bit range just above, and whole after `round`"
        )]
        let signed = clamped as i32;
        u32::try_from(signed.saturating_add(TAG_OFFSET_BIAS)).unwrap_or(0x800)
    }
    let alpha = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0–1 above, so the rounded byte is 0–255"
    )]
    let alpha_byte = (alpha * 255.0).round() as u32;
    (pack_component(offset.x) << 20) | (pack_component(offset.y) << 8) | alpha_byte
}

/// Unpack a [`MeshTag`] value produced by [`pack_mesh_tag`] back into the
/// billboard-local pixel offset and the opacity byte (test-only: the runtime
/// write guard compares packed values directly).
#[cfg(test)]
pub(crate) fn unpack_mesh_tag(packed: u32) -> (Vec2, u8) {
    /// Undo the bias on one 12-bit field.
    fn unpack_component(field: u32) -> f32 {
        let biased = i32::try_from(field & 0xFFF).unwrap_or(TAG_OFFSET_BIAS);
        let unbiased = biased.saturating_sub(TAG_OFFSET_BIAS);
        // The biased field is at most 4095, so the unbiased value fits i16
        // exactly — and i16 → f32 is lossless.
        i16::try_from(unbiased).map_or(0.0, f32::from)
    }
    (
        Vec2::new(
            unpack_component(packed >> 20),
            unpack_component(packed >> 8),
        ),
        u8::try_from(packed & 0xFF).unwrap_or(u8::MAX),
    )
}

/// The name-tag billboard material: the shared fade/lift params and the glyph
/// atlas page this mesh samples. One material per atlas page, **shared by every
/// tag** using that page and never mutated per frame (per-frame state rides the
/// entity transform and [`MeshTag`] instead — a material write recreates its
/// bind group).
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub(crate) struct NameTagMaterial {
    /// `x` = fade-start distance (m), `y` = fade range (m), `z` = `1` to pin
    /// the tag to the screen's edge while its anchor is out of view (a chat
    /// bubble), else `0`; `w` = unused.
    #[uniform(0)]
    pub(crate) params: Vec4,
    /// The glyph-atlas page (bubble-only meshes bind a 1×1 white fallback).
    #[texture(1)]
    #[sampler(2)]
    pub(crate) atlas: Handle<Image>,
}

impl NameTagMaterial {
    /// Build the material for one atlas page with the given fade settings,
    /// pinned to the screen's edge or not.
    pub(crate) const fn new(
        atlas: Handle<Image>,
        fade_start: f32,
        fade_range: f32,
        pinned: bool,
    ) -> Self {
        Self {
            params: material_params(fade_start, fade_range, pinned),
            atlas,
        }
    }
}

/// The material's `params` uniform (see [`NameTagMaterial::params`]).
pub(crate) const fn material_params(fade_start: f32, fade_range: f32, pinned: bool) -> Vec4 {
    Vec4::new(fade_start, fade_range, if pinned { 1.0 } else { 0.0 }, 0.0)
}

impl Material for NameTagMaterial {
    /// The bundled billboard shader (camera-facing expansion, constant
    /// on-screen size, camera pull, `MeshTag` offset).
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Handle(NAME_TAG_SHADER_HANDLE)
    }

    /// The bundled billboard shader (SDF bubble / atlas glyphs, distance fade).
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(NAME_TAG_SHADER_HANDLE)
    }

    /// Alpha-blended: tags render in the transparent phase, writing no depth —
    /// the reference's `LLGLDepthTest(GL_TRUE, GL_FALSE)`. What they are
    /// depth-*tested* against is set in [`Self::specialize`], and the answer is
    /// nothing.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    /// No depth / normal prepass: the mesh carries position + UVs + colour (no
    /// normals), and a translucent overlay belongs in neither prepass.
    fn enable_prepass() -> bool {
        false
    }

    /// Tags cast no shadows.
    fn enable_shadows() -> bool {
        false
    }

    /// Pin the vertex layout to the shader's `@location`s (position, atlas UV,
    /// SDF UV, colour) and draw both faces — the billboard math in the vertex
    /// shader can wind either way depending on the camera basis.
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let vertex_layout = layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_1.at_shader_location(2),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(3),
            ATTRIBUTE_TAG_FRAME.at_shader_location(4),
        ])?;
        descriptor.vertex.buffers = vec![vertex_layout];
        descriptor.primitive.cull_mode = None;
        // Occluded by nothing, which is the reference's behaviour and not an
        // approximation of it. Its text carries `LLGLDepthTest(GL_TRUE, GL_FALSE)`,
        // but `LLHUDObject::renderAll()` runs from `render_ui` — after
        // `renderFinalize`, drawing into the *default framebuffer*, whose depth
        // buffer the deferred pipeline never fills (`pipeline.cpp`'s
        // `copyContentsToFramebuffer(… GL_DEPTH_BUFFER_BIT …)` for exactly that is
        // commented out). So the test passes everywhere, which is why a name tag and
        // `llSetText` floating text are famously readable through a wall in Second
        // Life.
        //
        // Testing against the world's depth instead cost more than tags behind
        // walls: the **sea** writes depth (it is opaque, in `Transmissive3d`), so an
        // avatar on the shore lost its tag entirely to any camera under the surface,
        // and floating text under the sea was invisible from above it
        // (`viewer-nametags-refracted-by-distant-water`). The ordering carve-out
        // keeps this text out of the passes before the water; this keeps the water
        // from cutting it out.
        if let Some(depth_stencil) = descriptor.depth_stencil.as_mut() {
            depth_stencil.depth_compare =
                Some(bevy::render::render_resource::CompareFunction::Always);
        }
        // The SL glow pass extracts `scene_rgb * scene.a`, reading the frame's
        // alpha channel as the per-face glow mask (`glow_extract.wesl`). A
        // blended overlay would otherwise write its text alpha into that channel
        // and bloom — so leave the glow mask untouched, exactly as the other
        // transparent world overlays (parcel borders, particles, prim faces) do.
        sl_client_bevy::preserve_glow_mask_alpha(descriptor);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Text layout: a custom bevy_text root, laid out manually.
// ---------------------------------------------------------------------------

/// Root text component of a name-tag layout block.
///
/// Deliberately **not** [`bevy::sprite::Text2d`]: the stock 2D text systems
/// only lay out entities some 2D camera renders, which is never true for a
/// world-space tag (and would double-compute if it were). [`layout_tag_text`]
/// drives [`TextPipeline`] over these roots instead. The root's own text stays
/// empty — every line lives in a [`TextSpan`] child, so `section_index` `0` is
/// the root and lines are sections `1..`.
#[derive(Component, Debug, Default, Clone)]
#[require(
    TextLayout,
    TextFont,
    TextColor,
    LineHeight,
    LetterSpacing,
    TextBounds,
    FontHinting::Disabled
)]
pub(crate) struct TagText(pub(crate) String);

impl From<String> for TagText {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl TextSection for TagText {
    fn get_text(&self) -> &str {
        &self.0
    }

    fn get_text_mut(&mut self) -> &mut String {
        &mut self.0
    }
}

/// Marks a tag line ([`TextSpan`]) that is cut to one line with an ellipsis
/// rather than wrapped when it is wider than the tag
/// ([`TagLineOverflow::Ellipsis`]).
#[derive(Component, Debug, Default, Clone, Copy)]
pub(crate) struct TagSpanEllipsis;

/// How many of a tag block's leading lines are a chat bubble's header
/// ([`TagLayout::ChatBubble`]), as [`sync_tag_spans`] last laid them out;
/// `None` on a plain tag. The mesh builder draws those lines' band, leaves
/// their glyphs unshadowed, and gives a bubble the bubble materials.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TagHeaderLines(pub(crate) Option<usize>);

/// What a cut line ends with (the reference's `"..."`, three full stops).
const ELLIPSIS: &str = "...";

/// One shaped cluster of a tag block: the line it landed on, its byte range in
/// the block's text, and its advance (physical px).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClusterSample {
    /// The layout line the cluster sits on.
    pub(crate) line: usize,
    /// Where the cluster's text starts in the block.
    pub(crate) start: usize,
    /// Where it ends.
    pub(crate) end: usize,
    /// Its horizontal advance.
    pub(crate) advance: f32,
}

/// Every cluster of a laid-out block, in line then logical order.
fn cluster_samples(computed: &ComputedTextBlock) -> Vec<ClusterSample> {
    let mut samples = Vec::new();
    for (line_index, line) in computed.buffer().lines().enumerate() {
        for run in line.runs() {
            for cluster in run.clusters() {
                let range = cluster.text_range();
                samples.push(ClusterSample {
                    line: line_index,
                    start: range.start,
                    end: range.end,
                    advance: cluster.advance(),
                });
            }
        }
    }
    samples
}

/// Where to cut a section of a block (its text at `range`) so that it plus an
/// ellipsis `ellipsis_width` wide fits on one line `max_width` wide: the byte
/// offset into the section of the first cluster that no longer fits, or
/// `None` when the section already sits on one line
/// (`LLHUDNameTag::addLine`'s `use_ellipses`).
#[expect(
    clippy::arithmetic_side_effects,
    reason = "finite pixel advances and byte offsets inside the range"
)]
pub(crate) fn ellipsis_cut(
    samples: &[ClusterSample],
    range: &core::ops::Range<usize>,
    max_width: f32,
    ellipsis_width: f32,
) -> Option<usize> {
    let mut section: Vec<&ClusterSample> = samples
        .iter()
        .filter(|sample| range.contains(&sample.start))
        .collect();
    let first_line = section.first()?.line;
    if section.iter().all(|sample| sample.line == first_line) {
        return None;
    }
    section.sort_by_key(|sample| sample.start);
    let budget = max_width - ellipsis_width;
    let mut width = 0.0_f32;
    for sample in section {
        width += sample.advance;
        if width > budget {
            return Some(sample.start - range.start);
        }
    }
    None
}

/// The byte range each element's text takes in the block, as
/// [`TextPipeline::update_buffer`] concatenates them.
fn section_ranges<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<core::ops::Range<usize>> {
    let mut start = 0_usize;
    texts
        .map(|text| {
            let end = start.saturating_add(text.len());
            let range = start..end;
            start = end;
            range
        })
        .collect()
}

/// An element's text (an inline box has none).
const fn element_text<'a>(element: &'a TextElement<'_>) -> &'a str {
    match element {
        TextElement::Text { text, .. } => text,
        TextElement::Box(_) => "",
    }
}

/// The shared text resources one tag block is shaped with.
struct TagShaping<'p> {
    /// The text pipeline.
    pipeline: &'p mut TextPipeline,
    /// The loaded fonts.
    fonts: &'p Assets<bevy::text::Font>,
    /// The font context.
    font_cx: &'p mut FontCx,
    /// The layout context.
    layout_cx: &'p mut LayoutCx,
    /// The block's line breaking and justification.
    block: TextLayout,
    /// The bounds, physical px.
    bounds: TextBounds,
    /// The camera's scale factor.
    scale_factor: f32,
    /// The window's logical size.
    viewport: Vec2,
    /// The root em size.
    rem_size: RemSize,
}

impl TagShaping<'_> {
    /// Shape `elements` into `computed`, each element's text replaced where
    /// `replaced` has one.
    fn shape(
        &mut self,
        elements: &[(Entity, usize, TextElement<'_>)],
        replaced: &[Option<String>],
        computed: &mut ComputedTextBlock,
    ) -> Result<(), TextError> {
        let spans = elements
            .iter()
            .zip(replaced)
            .map(|((entity, depth, element), replacement)| {
                let element = match (element, replacement) {
                    (
                        TextElement::Text {
                            font,
                            color,
                            line_height,
                            letter_spacing,
                            ..
                        },
                        Some(text),
                    ) => TextElement::Text {
                        text: text.as_str(),
                        font,
                        color: *color,
                        line_height: *line_height,
                        letter_spacing: *letter_spacing,
                    },
                    _ => element.clone(),
                };
                (*entity, *depth, element)
            });
        self.pipeline.update_buffer(
            self.fonts,
            spans,
            self.block.linebreak,
            self.block.justify,
            self.bounds,
            self.scale_factor,
            computed,
            self.font_cx,
            self.layout_cx,
            self.viewport,
            self.rem_size,
        )
    }

    /// Shape a tag block, cutting each line marked in `ellipsis` that would
    /// wrap down to one line ending in an ellipsis: shaped as is first, then
    /// with each overflowing line cut to fit the width alone, then — with the
    /// ellipsis's own width measured from that pass — cut to fit beside it.
    fn shape_with_ellipses(
        &mut self,
        elements: &[(Entity, usize, TextElement<'_>)],
        ellipsis: &[bool],
        computed: &mut ComputedTextBlock,
    ) -> Result<(), TextError> {
        let mut replaced: Vec<Option<String>> = vec![None; elements.len()];
        self.shape(elements, &replaced, computed)?;
        let Some(max_width) = self.bounds.width else {
            return Ok(());
        };
        if !ellipsis.contains(&true) {
            return Ok(());
        }
        let samples = cluster_samples(computed);
        let ranges = section_ranges(elements.iter().map(|(_, _, element)| element_text(element)));
        // Each cut line: its index and its content's range in the first pass.
        let mut cut_lines: Vec<(usize, core::ops::Range<usize>)> = Vec::new();
        for (index, ((_, _, element), range)) in elements.iter().zip(&ranges).enumerate() {
            if !ellipsis.get(index).copied().unwrap_or(false) {
                continue;
            }
            let text = element_text(element);
            let content = range.start..range.start.saturating_add(line_content(text).len());
            if let Some(cut) = ellipsis_cut(&samples, &content, max_width, 0.0)
                && let Some(slot) = replaced.get_mut(index)
            {
                *slot = Some(ellipsized(text, cut));
                cut_lines.push((index, content));
            }
        }
        if cut_lines.is_empty() {
            return Ok(());
        }
        self.shape(elements, &replaced, computed)?;
        let measured = cluster_samples(computed);
        let cut_ranges = section_ranges(elements.iter().zip(&replaced).map(
            |((_, _, element), replacement)| {
                replacement
                    .as_deref()
                    .unwrap_or_else(|| element_text(element))
            },
        ));
        let mut recut = false;
        for (index, content) in cut_lines {
            let (Some(range), Some(Some(text)), Some((_, _, element))) = (
                cut_ranges.get(index),
                replaced.get(index),
                elements.get(index),
            ) else {
                continue;
            };
            let dots_end = range.start.saturating_add(line_content(text).len());
            let dots = dots_end.saturating_sub(ELLIPSIS.len())..dots_end;
            let ellipsis_width: f32 = measured
                .iter()
                .filter(|sample| dots.contains(&sample.start))
                .map(|sample| sample.advance)
                .sum();
            if let Some(cut) = ellipsis_cut(&samples, &content, max_width, ellipsis_width) {
                let next = ellipsized(element_text(element), cut);
                if Some(&next) != replaced.get(index).and_then(Option::as_ref)
                    && let Some(slot) = replaced.get_mut(index)
                {
                    *slot = Some(next);
                    recut = true;
                }
            }
        }
        if recut {
            self.shape(elements, &replaced, computed)?;
        }
        Ok(())
    }
}

/// A line's text without the newline that separates it from the next.
fn line_content(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// `text` cut at `cut` bytes into its content, with trailing whitespace dropped
/// and the ellipsis (and the newline, if it had one) appended.
fn ellipsized(text: &str, cut: usize) -> String {
    let content = line_content(text);
    let kept = content.get(..cut).unwrap_or(content).trim_end();
    let newline = if text.len() == content.len() {
        ""
    } else {
        "\n"
    };
    format!("{kept}{ELLIPSIS}{newline}")
}

// The tag vocabulary both writers fill in (`TagContent`, `TagLine`,
// `TagLineSize`) and its font tiers live in the world API, below every layer
// that reads them; re-exported here, where the renderer that draws it lives.
pub use sl_viewer_world_api::world_vocabulary::{
    NAME_FONT_SIZE_PX, SMALL_FONT_SIZE_PX, TagContent, TagLayout, TagLine, TagLineOverflow,
    TagLineSize, TagLineStyle,
};

/// The font a tag line is drawn in: the sans face at its tier's size, in the
/// line's style.
fn tag_line_font(size: f32, style: TagLineStyle) -> TextFont {
    let mut font = UiFont::Sans.at(size);
    match style {
        TagLineStyle::Normal => {}
        TagLineStyle::Italic => font.style = bevy::text::FontStyle::Italic,
        TagLineStyle::Bold => font.weight = bevy::text::FontWeight::BOLD,
    }
    font
}

/// The lines of `content` a tag draws at its screen-coverage level, and how
/// many of them lead as the chat bubble's header: a plain tag keeps its last
/// lines (the name and what follows it, dropping from the top), a chat bubble
/// keeps its whole header and the newest of what was said — the reference's
/// `getMaxLines` counts only a bubble's text lines, never its labels.
pub(crate) fn shown_lines(content: &TagContent, max_lines: usize) -> (Vec<&TagLine>, usize) {
    if max_lines == 0 {
        return (Vec::new(), 0);
    }
    if content.layout.is_chat_bubble() {
        let header = content.layout.header_lines().min(content.lines.len());
        let (labels, body) = content.lines.split_at(header);
        let dropped = body.len().saturating_sub(max_lines);
        let kept = labels
            .iter()
            .chain(body.get(dropped..).unwrap_or_default())
            .collect();
        return (kept, header);
    }
    let skipped = content.lines.len().saturating_sub(max_lines);
    (
        content
            .lines
            .get(skipped..)
            .unwrap_or_default()
            .iter()
            .collect(),
        0,
    )
}

/// The extra leading, logical px, added to each line's height over its font
/// size — the reference's `LINE_PADDING` between tag lines.
fn tag_line_height(font_size: f32) -> LineHeight {
    LineHeight::Px(font_size + LINE_PADDING_PX)
}

/// Materialise a tag's [`TagContent`] lines as [`TextSpan`] children of its
/// [`TagText`] root: span *i* carries line *i* (with a trailing newline on all
/// but the last), the line tier's font, and the line colour. Existing span
/// entities are updated in place so span count churn only happens when the
/// line count changes; excess spans despawn, missing ones append (appending
/// keeps [`Children`] order = line order).
///
/// A line whose **colour alone** moved additionally marks the tag's
/// [`TextLayoutInfo`] changed, because that is what makes [`build_tag_meshes`]
/// re-pour the vertex colours it bakes the text with — nothing else would
/// (`viewer-hover-text-colour-change-not-redrawn`).
#[expect(
    clippy::type_complexity,
    reason = "the span row and the change filter are clearer inline than behind aliases"
)]
pub(crate) fn sync_tag_spans(
    mut commands: Commands,
    changed: Query<
        (Entity, &TagContent, Option<&NameTagLod>, Option<&Children>),
        Or<(Changed<TagContent>, Changed<NameTagLod>)>,
    >,
    mut spans: Query<(
        &mut TextSpan,
        &mut TextFont,
        &mut TextColor,
        &mut LineHeight,
        Has<TagSpanEllipsis>,
    )>,
    mut layouts: Query<&mut TextLayoutInfo>,
    mut roots: Query<(
        &mut TagText,
        Option<&mut TextLayout>,
        Option<&mut TagHeaderLines>,
    )>,
) {
    for (root, content, lod, children) in &changed {
        // Whether any existing span's colour actually moved — the one kind of
        // change that reaches no further on its own (see the rebuild below).
        let mut recoloured = false;
        // Whether a span's overflow rule flipped with its text unchanged, which
        // the layout would not notice on its own.
        let mut overflow_flipped = false;
        // A crowded screen keeps only some of a tag's lines: the last ones of a
        // plain tag, the header and the newest chat of a bubble.
        let max_lines = lod.map_or(usize::MAX, |lod| lod.max_lines());
        let (lines, header_lines) = shown_lines(content, max_lines);
        let last_index = lines.len().saturating_sub(1);
        let desired: Vec<(String, TextFont, LineHeight, Color, bool)> = lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let mut text = line.text.clone();
                if index < last_index {
                    text.push('\n');
                }
                let size = line.size.font_size_px();
                (
                    text,
                    tag_line_font(size, line.style),
                    tag_line_height(size),
                    line.color,
                    line.overflow == TagLineOverflow::Ellipsis,
                )
            })
            .collect();
        // A bubble's lines start at its left edge, a plain tag's are centred
        // (`setTextAlignment`), and the mesh builder needs to know which lines
        // are the bubble's header.
        if let Ok((_, layout, header)) = roots.get_mut(root) {
            let justify = if content.layout.is_chat_bubble() {
                Justify::Left
            } else {
                Justify::Center
            };
            if let Some(mut layout) = layout
                && layout.justify != justify
            {
                layout.justify = justify;
            }
            let wanted = TagHeaderLines(content.layout.is_chat_bubble().then_some(header_lines));
            match header {
                Some(mut header) => {
                    if *header != wanted {
                        *header = wanted;
                        recoloured = true;
                    }
                }
                None => {
                    commands.entity(root).insert(wanted);
                    recoloured |= wanted.0.is_some();
                }
            }
        }

        // The root's existing span children, in order (non-span children —
        // none are expected under a tag root — are left alone).
        let existing: Vec<Entity> = children
            .into_iter()
            .flat_map(|c| c.iter())
            .filter(|child| spans.contains(*child))
            .collect();

        let mut desired_lines = desired.into_iter();
        for child in &existing {
            let Some((text, wanted_font, wanted_height, color, ellipsis)) = desired_lines.next()
            else {
                // More spans than lines: despawn the excess.
                commands.entity(*child).try_despawn();
                continue;
            };
            let Ok((mut span, mut font, mut text_color, mut line_height, marked)) =
                spans.get_mut(*child)
            else {
                continue;
            };
            if marked != ellipsis {
                if ellipsis {
                    commands.entity(*child).insert(TagSpanEllipsis);
                } else {
                    commands.entity(*child).remove::<TagSpanEllipsis>();
                }
                overflow_flipped |= span.0 == text;
            }
            if span.0 != text {
                span.0 = text;
            }
            if *font != wanted_font {
                *font = wanted_font;
            }
            if text_color.0 != color {
                text_color.0 = color;
                recoloured = true;
            }
            if *line_height != wanted_height {
                *line_height = wanted_height;
            }
        }
        // More lines than spans: append the remainder (appending keeps
        // `Children` order = line order).
        for (text, font, line_height, color, ellipsis) in desired_lines {
            let mut span = commands.spawn((TextSpan(text), font, TextColor(color), line_height));
            if ellipsis {
                span.insert(TagSpanEllipsis);
            }
            let span = span.id();
            commands.entity(root).add_child(span);
        }
        // The marker reaches the layout only through a text change; with the
        // text the same, relayout by hand (the marker lands with the commands,
        // before the layout runs).
        if overflow_flipped && let Ok((mut tag_text, _, _)) = roots.get_mut(root) {
            tag_text.set_changed();
        }

        // A **colour-only** change reaches nothing on its own, and the tag keeps
        // its old colour until something else disturbs it
        // (`viewer-hover-text-colour-change-not-redrawn`: `llSetText` re-run with
        // the same string in a new colour stayed the old colour until the string
        // changed too). The colour is baked into the mesh's vertex colours by
        // [`build_tag_meshes`], which runs on `Changed<TextLayoutInfo>` — and a
        // colour moves no glyph, so neither `layout_tag_text` nor bevy_text's own
        // dirty flag has any reason to fire. Mark the layout changed, the same
        // rebuild lever [`apply_name_tag_settings`] pulls for a bubble-opacity
        // change. It costs the mesh pour and **not** the shaping:
        // `layout_tag_text` gates on the text, the block, the bounds and the
        // hinting, never on this flag.
        if recoloured && let Ok(mut layout) = layouts.get_mut(root) {
            layout.set_changed();
        }
    }
}

/// The default for [`TagLayoutBudget`]: dirty tag blocks laid out per frame.
const DEFAULT_TAG_LAYOUT_BUDGET: usize = 4;

/// The per-frame cap on tag text blocks [`layout_tag_text`] shapes +
/// rasterises (env `SL_VIEWER_TAG_LAYOUT_BUDGET`): arriving in a crowded
/// place (login / teleport — or, rarer, a crowd arriving around us) creates
/// every tag dirty in the same frame, and each costs parley shaping plus
/// glyph rasterisation into the shared atlases (new atlas pages for uncached
/// glyphs). Over-budget tags re-enter through the system's existing retry
/// queue next frame. Downstream `build_tag_meshes` is
/// `Changed<TextLayoutInfo>`-driven, so this cap bounds it too.
#[derive(Debug, Resource)]
pub(crate) struct TagLayoutBudget {
    /// How many dirty blocks may be laid out each frame.
    per_frame: usize,
}

impl Default for TagLayoutBudget {
    fn default() -> Self {
        Self {
            per_frame: crate::textures::env_budget(
                "SL_VIEWER_TAG_LAYOUT_BUDGET",
                DEFAULT_TAG_LAYOUT_BUDGET,
            ),
        }
    }
}

/// Whether the logical viewport size differs from the one the previous run
/// saw, storing `current` for the next.
///
/// Deliberately **not** a verbatim port: the stock `update_text2d_layout`
/// (bevy_sprite 0.19 `text2d.rs:198`) writes `*last == logical`, which computes
/// *un*changed, and hands it to [`ComputedTextBlock::needs_rerender`], whose
/// parameter is `is_viewport_size_changed`. Upstream that is wrong in both
/// directions — a viewport-sized block reshapes every steady-state frame and
/// does *not* reshape on the frame the window actually resized. Only a block
/// whose [`FontSize`] is viewport-relative (`Vw`/`Vh`/`VMin`/`VMax`) reads the
/// flag at all, and a tag's spans are all [`FontSize::Px`] today, so the
/// inversion is latent here rather than a per-frame cost.
fn viewport_size_changed(last: &mut Vec2, current: Vec2) -> bool {
    let changed = *last != current;
    *last = current;
    changed
}

/// Lay out every dirty [`TagText`] block through [`TextPipeline`] — a trimmed
/// port of the stock `update_text2d_layout` loop, with the scale factor taken
/// from the **viewer camera** (`With<ViewerCamera>` — the probe cameras make
/// any unqualified camera resolution fail) and no dependence on 2D-camera
/// visibility. Shares the pipeline, font contexts and glyph atlases with
/// bevy_ui, so common glyphs are already rasterised. At most
/// [`TagLayoutBudget`] dirty blocks are processed per frame; the rest defer
/// through the retry queue.
#[expect(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::arithmetic_side_effects,
    reason = "a trimmed port of the stock `update_text2d_layout`: the argument list and \
              query row mirror the original's, and the scale-factor math is finite"
)]
pub(crate) fn layout_tag_text(
    mut last_logical_viewport_size: Local<Vec2>,
    mut reprocess_queue: Local<EntityHashSet>,
    mut textures: ResMut<Assets<Image>>,
    fonts: Res<Assets<bevy::text::Font>>,
    cameras: Query<&Camera, With<sl_viewer_world_api::ViewerCamera>>,
    mut font_atlas_set: ResMut<FontAtlasSet>,
    mut text_pipeline: ResMut<TextPipeline>,
    mut blocks: Query<(
        Entity,
        Ref<TagText>,
        Ref<TextLayout>,
        Ref<TextBounds>,
        &mut TextLayoutInfo,
        &mut ComputedTextBlock,
        Ref<FontHinting>,
    )>,
    mut text_reader: TextReader<TagText>,
    ellipsis_spans: Query<(), With<TagSpanEllipsis>>,
    mut font_cx: ResMut<FontCx>,
    mut layout_cx: ResMut<LayoutCx>,
    mut scale_cx: ResMut<ScaleCx>,
    rem_size: Res<RemSize>,
    primary_window: Option<Single<&Window, With<PrimaryWindow>>>,
    budget: Res<TagLayoutBudget>,
) {
    let mut laid_out = 0_usize;
    let logical_viewport_size =
        primary_window.map_or(Vec2::splat(1000.0), |window| window.resolution.size());
    let viewport_resized =
        viewport_size_changed(&mut last_logical_viewport_size, logical_viewport_size);

    let scale_factor = cameras
        .iter()
        .filter_map(Camera::target_scaling_factor)
        .fold(None::<f32>, |best, factor| {
            Some(best.map_or(factor, |b| b.max(factor)))
        })
        .unwrap_or(1.0);

    for (entity, tag_text, block, bounds, mut text_layout_info, mut computed, hinting) in
        &mut blocks
    {
        #[expect(
            clippy::float_cmp,
            reason = "mirrors the stock update_text2d_layout change gate: the stored \
                      scale factor is copied verbatim, so equality is exact"
        )]
        let text_changed = scale_factor != text_layout_info.scale_factor
            || tag_text.is_changed()
            || block.is_changed()
            || computed.needs_rerender(viewport_resized, rem_size.is_changed())
            || (!reprocess_queue.is_empty() && reprocess_queue.remove(&entity));

        if !(text_changed || bounds.is_changed() || hinting.is_changed()) {
            continue;
        }

        // Per-frame budget: arriving in a crowded place dirties every tag in
        // the same frame; defer the overflow through the retry queue (whose
        // `remove` above re-marks the entity changed next frame).
        if laid_out >= budget.per_frame {
            reprocess_queue.insert(entity);
            continue;
        }
        laid_out = laid_out.saturating_add(1);

        let text_bounds = TextBounds {
            width: if block.linebreak == LineBreak::NoWrap {
                None
            } else {
                bounds.width.map(|width| width * scale_factor)
            },
            height: bounds.height.map(|height| height * scale_factor),
        };

        if text_changed {
            let elements: Vec<_> = text_reader.iter(entity).collect();
            let ellipsis: Vec<bool> = elements
                .iter()
                .map(|(span, _, _)| ellipsis_spans.contains(*span))
                .collect();
            let mut shaping = TagShaping {
                pipeline: &mut text_pipeline,
                fonts: &fonts,
                font_cx: &mut font_cx,
                layout_cx: &mut layout_cx,
                block: *block,
                bounds: text_bounds,
                scale_factor,
                viewport: logical_viewport_size,
                rem_size: *rem_size,
            };
            match shaping.shape_with_ellipses(&elements, &ellipsis, &mut computed) {
                Err(
                    TextError::NoSuchFont
                    | TextError::NoSuchFontFamily(_)
                    | TextError::DegenerateScaleFactor,
                ) => {
                    // The font may simply not have loaded yet — retry next
                    // frame, exactly like the stock system.
                    reprocess_queue.insert(entity);
                    continue;
                }
                Err(error) => {
                    // The stock system panics on the remaining variants; a
                    // name tag is not worth crashing the viewer over.
                    warn!("name-tag text buffer update failed: {error}");
                    text_layout_info.clear();
                    continue;
                }
                Ok(()) => {}
            }
        }

        match text_pipeline.update_text_layout_info(
            &mut text_layout_info,
            &mut font_atlas_set,
            &mut textures,
            &mut computed,
            &mut scale_cx,
            text_bounds,
            block.justify,
            *hinting,
        ) {
            Err(TextError::NoSuchFont | TextError::NoSuchFontFamily(_)) => {
                reprocess_queue.insert(entity);
            }
            Err(error) => {
                warn!("name-tag text layout failed: {error}");
                text_layout_info.clear();
            }
            Ok(()) => {
                text_layout_info.scale_factor = scale_factor;
                // Unlike the stock system (whose consumers want logical px),
                // the mesh builder works in physical px and reads
                // `size * scale_factor`; keep the stock convention anyway so
                // the two systems agree on the stored value's meaning.
                text_layout_info.size *= scale_factor.recip();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Mesh building: bubble + drop shadows + glyph quads, grouped by atlas page.
// ---------------------------------------------------------------------------

/// The camera-pull distance, metres, baked into a tag's mesh (`position.z`):
/// the reference pushes a tag toward the camera by the source object's radius
/// (`mSourceObject->getVObjRadius()`) so the avatar's own body cannot occlude
/// its tag. Set at spawn from the avatar representation's rough radius.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct NameTagPullRadius(pub(crate) f32);

impl Default for NameTagPullRadius {
    fn default() -> Self {
        // Half a metre — roughly half a shoulder-to-shoulder box; the exact
        // value only needs to beat the head's radius at the tag's height.
        Self(0.5)
    }
}

/// Marks a **world-anchored text overlay** — a name tag, a tag's extra atlas
/// page, or an object's floating text — so the water-relative transparency
/// ordering can keep it out of the passes that run *before* the sea is drawn
/// (`sl_viewer_world_scene`'s `classify_bucket`).
///
/// These billboards are alpha-blended and world-anchored, so they land in the
/// [`Transparent3d`](bevy::core_pipeline::core_3d::Transparent3d) phase and are
/// bucketed by which side of the water surface their centre is on — and a tag on
/// the far side is drawn *early*, into the screen copy the refracting sea samples,
/// and then painted over by the sea itself (which is opaque and writes depth,
/// while a tag writes none). The tag comes back only as a smeared refraction
/// (`viewer-nametags-refracted-by-distant-water`).
///
/// The reference does not put this text in an alpha pool at all: `LLHUDObject`'s
/// text is drawn by `render_ui`'s `LLHUDObject::renderAll()`
/// (`llviewerdisplay.cpp`), after the whole 3D scene — water, haze and all. This
/// marker is how that "drawn last, never refracted" property is expressed here.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct WorldTextOverlay;

/// The tag bubble's current on-screen size in **physical pixels**, recorded by
/// [`build_tag_meshes`]; the anti-overlap solver and the cursor hit test both
/// read it (a tag renders at constant on-screen size, so this is valid at any
/// distance).
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct NameTagPixelSize(pub(crate) Vec2);

/// Marker on a spawned extra atlas-page child of a tag (page 0 rides the tag
/// entity itself; a tag whose glyphs span several atlas pages gets one child
/// per further page).
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct NameTagPage;

/// The extra camera pull, metres, per atlas page beyond the first — a
/// deterministic transparent-phase tie-break so a multi-page tag's pages
/// cannot flicker against each other (they share one world position).
const PAGE_PULL_STEP_METRES: f32 = 0.001;

/// The reference's glyph drop shadow: one atlas-sampled copy per glyph, offset
/// this many **logical** px down-right and coloured black
/// (`LLFontGL::DROP_SHADOW`).
const SHADOW_OFFSET_PX: Vec2 = Vec2::new(1.0, -1.0);

/// The reference's tag backdrop colour: `NameTagBackground` black; the alpha
/// is the `ChatBubbleOpacity` setting (default 0.5) carried in
/// [`NameTagMaterials::bubble_opacity`].
const BUBBLE_COLOR: Color = Color::BLACK;

/// The colour of a chat bubble's header band: the tag's own colour, which the
/// reference never sets on an avatar's tag, so it is its default white; the
/// alpha is the backdrop's.
const HEADER_BAND_COLOR: Color = Color::WHITE;

/// The shared per-atlas-page tag materials and the current tag appearance
/// parameters. Materials are created once per atlas page and **never mutated
/// per frame** — mutating a material recreates its bind group. The settings
/// system rewrites `NameTagMaterial::params` (and bumps layouts for
/// opacity changes) only when a preference actually changes.
#[derive(Resource, Debug)]
pub(crate) struct NameTagMaterials {
    /// One shared material per glyph-atlas page (keyed by the atlas image).
    by_atlas: bevy::platform::collections::HashMap<AssetId<Image>, Handle<NameTagMaterial>>,
    /// Distance at which tags start fading, metres.
    pub(crate) fade_start: f32,
    /// Metres past the fade start at which tags are fully gone.
    pub(crate) fade_range: f32,
    /// The bubble backdrop's alpha (the reference's `ChatBubbleOpacity`).
    pub(crate) bubble_opacity: f32,
    /// Whether this registry's tags stay pinned to the screen's edge while
    /// their anchor is out of view (the chat bubbles').
    pinned: bool,
}

impl Default for NameTagMaterials {
    fn default() -> Self {
        Self::with_fade(DEFAULT_FADE_START_METRES, DEFAULT_FADE_RANGE_METRES, 0.5)
    }
}

/// How much farther a chat bubble is seen than a plain tag: the reference
/// fades a tag showing chat from `CHAT_NORMAL_RADIUS * 2` rather than
/// `CHAT_NORMAL_RADIUS` (`setFadeDistance`).
pub(crate) const CHAT_BUBBLE_FADE_FACTOR: f32 = 2.0;

/// The chat-bubble materials: the name tags' own, but fading from twice the
/// distance and pinned to the screen's edge while their avatar is out of view
/// (`setVisibleOffScreen(true)`) — a separate registry, as the hover text's is,
/// because both live in the shared material.
#[derive(Resource, Debug)]
pub(crate) struct ChatBubbleMaterials(pub(crate) NameTagMaterials);

impl Default for ChatBubbleMaterials {
    fn default() -> Self {
        let mut materials = NameTagMaterials::with_fade(
            DEFAULT_FADE_START_METRES * CHAT_BUBBLE_FADE_FACTOR,
            DEFAULT_FADE_RANGE_METRES,
            0.5,
        );
        materials.pinned = true;
        Self(materials)
    }
}

/// The floating object-text (`llSetText`) materials — the same per-atlas
/// billboard materials as the name tags, but a **separate** registry so hover
/// text carries its own (shorter) fade distances (`LLHUDText`'s 8 m / 4 m,
/// against the name-tag 20 m / 5 m). Bare text draws no bubble, so the opacity
/// is unused. See [`crate::hover_text`].
#[derive(Resource, Debug)]
pub(crate) struct HoverTextMaterials(pub(crate) NameTagMaterials);

impl Default for HoverTextMaterials {
    fn default() -> Self {
        Self(NameTagMaterials::with_fade(
            crate::hover_text::DEFAULT_HOVER_FADE_START_METRES,
            crate::hover_text::DEFAULT_HOVER_FADE_RANGE_METRES,
            0.0,
        ))
    }
}

/// How a world-anchored text entity's mesh is built and which fade registry it
/// samples: avatar name tags draw a chat-bubble backdrop lifted 25 px above the
/// anchor and fade at name-tag range; object floating text draws bare text at
/// the anchor and fades at the shorter `LLHUDText` range. A tag entity without
/// this component is treated as a name tag (the historical default).
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct WorldTextStyle {
    /// Whether to draw the rounded-rect bubble backdrop.
    pub(crate) draw_bubble: bool,
    /// The screen-space lift above the anchor, **logical** px.
    pub(crate) lift_px: f32,
    /// Sample the [`HoverTextMaterials`] registry (shorter fade) instead of the
    /// name-tag one.
    pub(crate) use_hover_registry: bool,
}

impl WorldTextStyle {
    /// The avatar name-tag style: bubble on, lifted 25 px, name-tag fade.
    pub(crate) const NAME_TAG: Self = Self {
        draw_bubble: true,
        lift_px: BASE_LIFT_PX,
        use_hover_registry: false,
    };

    /// The object floating-text style: bare text at the anchor, `LLHUDText` fade.
    pub(crate) const HOVER_TEXT: Self = Self {
        draw_bubble: false,
        lift_px: 0.0,
        use_hover_registry: true,
    };
}

impl NameTagMaterials {
    /// An empty registry with the given fade distances and bubble opacity.
    pub(crate) fn with_fade(fade_start: f32, fade_range: f32, bubble_opacity: f32) -> Self {
        Self {
            by_atlas: bevy::platform::collections::HashMap::default(),
            fade_start,
            fade_range,
            bubble_opacity,
            pinned: false,
        }
    }

    /// The `params` uniform of this registry's materials.
    pub(crate) const fn params(&self) -> Vec4 {
        material_params(self.fade_start, self.fade_range, self.pinned)
    }

    /// The shared material for one atlas page, created on first use. The
    /// default [`Handle<Image>`] (bevy's built-in 1×1 white) serves the
    /// bubble-only mesh of a tag with no glyphs.
    fn material_for(
        &mut self,
        atlas: AssetId<Image>,
        images: &mut Assets<Image>,
        materials: &mut Assets<NameTagMaterial>,
    ) -> Handle<NameTagMaterial> {
        if let Some(handle) = self.by_atlas.get(&atlas) {
            return handle.clone();
        }
        let atlas_handle = images.get_strong_handle(atlas).unwrap_or_default();
        let handle = materials.add(NameTagMaterial::new(
            atlas_handle,
            self.fade_start,
            self.fade_range,
            self.pinned,
        ));
        self.by_atlas.insert(atlas, handle.clone());
        handle
    }

    /// Every live per-atlas material (for the settings updater).
    pub(crate) fn handles(&self) -> impl Iterator<Item = &Handle<NameTagMaterial>> {
        self.by_atlas.values()
    }
}

/// One laid-out glyph, pre-resolved for mesh building: everything the pure
/// geometry pass needs, with asset lookups already done.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GlyphQuadInput {
    /// The glyph quad's centre in layout space (physical px, top-left origin,
    /// +y **down** — the bevy_text convention).
    pub(crate) center: Vec2,
    /// The glyph quad's size, physical px.
    pub(crate) size: Vec2,
    /// Atlas UV rectangle, already normalised.
    pub(crate) uv_min: Vec2,
    /// See [`Self::uv_min`].
    pub(crate) uv_max: Vec2,
    /// Which atlas page (index into the tag's page list) the glyph samples.
    pub(crate) page: usize,
    /// The glyph's tint: the line colour for alpha-mask glyphs, white for
    /// colour (emoji) glyphs — atlas pages store white + alpha for masks, so
    /// `sample × tint` is correct for both.
    pub(crate) color: LinearRgba,
    /// Whether the glyph is on a chat bubble's header line, which sits on the
    /// light band and is drawn without a drop shadow (the reference's labels,
    /// `LLFontGL::NO_SHADOW`).
    pub(crate) header: bool,
}

/// The geometry of one page mesh: parallel vertex arrays + triangle indices,
/// ready to pour into a [`Mesh`].
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TagPageGeometry {
    /// Vertex positions (tag-local px ÷ 1024; z = camera pull, metres).
    pub(crate) positions: Vec<[f32; 3]>,
    /// Atlas UVs (glyphs) or the negative half-extent sentinel (bubble).
    pub(crate) uvs0: Vec<[f32; 2]>,
    /// Bubble SDF corner offsets (px); zero on glyph vertices.
    pub(crate) uvs1: Vec<[f32; 2]>,
    /// Linear straight-alpha vertex colours.
    pub(crate) colors: Vec<[f32; 4]>,
    /// Triangle list indices.
    pub(crate) indices: Vec<u32>,
    /// The whole tag's frame, physical px: its half width and the height of
    /// its top above the anchor. Every vertex carries it
    /// ([`ATTRIBUTE_TAG_FRAME`]), so the shader can keep a pinned chat bubble
    /// whole on screen.
    pub(crate) frame: [f32; 2],
}

/// The vertex attribute carrying a tag's frame ([`TagPageGeometry::frame`]) to
/// the shader, at `@location(4)`.
pub(crate) const ATTRIBUTE_TAG_FRAME: bevy::mesh::MeshVertexAttribute =
    bevy::mesh::MeshVertexAttribute::new(
        "NameTagFrame",
        0x7c2f_31d8_9b4a_0001,
        bevy::render::render_resource::VertexFormat::Float32x2,
    );

impl TagPageGeometry {
    /// Append one camera-facing quad.
    ///
    /// `center`/`half` are tag-local px (+y up); `uv0` is per-corner when
    /// sampling the atlas (`[bl, br, tr, tl]`) or a constant sentinel for the
    /// bubble; `uv1` likewise per-corner SDF offsets or zeroes.
    fn push_quad(
        &mut self,
        center: Vec2,
        half: Vec2,
        z: f32,
        uv0: [[f32; 2]; 4],
        uv1: [[f32; 2]; 4],
        color: [f32; 4],
    ) {
        let base = u32::try_from(self.positions.len()).unwrap_or(0);
        let corners = [
            Vec2::new(center.x - half.x, center.y - half.y),
            Vec2::new(center.x + half.x, center.y - half.y),
            Vec2::new(center.x + half.x, center.y + half.y),
            Vec2::new(center.x - half.x, center.y + half.y),
        ];
        for (corner, (uv0_corner, uv1_corner)) in corners.into_iter().zip(uv0.into_iter().zip(uv1))
        {
            self.positions.push([
                corner.x * TAG_UNITS_PER_PIXEL,
                corner.y * TAG_UNITS_PER_PIXEL,
                z,
            ]);
            self.uvs0.push(uv0_corner);
            self.uvs1.push(uv1_corner);
            self.colors.push(color);
        }
        self.indices.extend_from_slice(&[
            base,
            base.saturating_add(1),
            base.saturating_add(2),
            base.saturating_add(2),
            base.saturating_add(3),
            base,
        ]);
    }
}

/// The built geometry of a whole tag: one entry per atlas page (page 0 also
/// carries the bubble), plus the bubble's physical pixel size.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TagMeshData {
    /// Per-page geometry, page 0 first.
    pub(crate) pages: Vec<TagPageGeometry>,
    /// The bubble size, physical px (the tag's on-screen footprint).
    pub(crate) bubble_size: Vec2,
}

/// Build a tag's mesh geometry from its resolved glyph quads.
///
/// Pure — no ECS, no assets — so the quad accounting is unit-testable. The
/// glyph bounding box (not the layout's reported size) centres the text in the
/// bubble, which makes the result independent of how the text was justified
/// inside its wrapping bounds. Painter's order inside each page (depth write
/// is off): bubble, then every drop shadow, then every glyph.
///
/// The whole tag is lifted `lift_px` **physical** px up from the anchor (the
/// reference's 25 px screen offset), bottom-anchored: local y spans
/// `[lift_px, lift_px + bubble height]`. The resulting off-origin AABB centre
/// shifts the transparent-phase sort point by well under a metre (px ÷ 1024),
/// which is negligible for ordering.
///
/// `draw_bubble` toggles the rounded-rect backdrop quad: avatar name tags draw
/// it, but object floating text ([`crate::hover_text`]) has no background in the
/// reference (`LLHUDText` renders bare text + drop shadow), so it passes `false`.
/// The bubble-sized padding is kept either way, so the text keeps its small
/// breathing room and the bottom-anchored geometry is identical.
pub(crate) fn build_tag_mesh_data(
    glyphs: &[GlyphQuadInput],
    pull_radius: f32,
    scale_factor: f32,
    bubble_opacity: f32,
    lift_px: f32,
    draw_bubble: bool,
) -> TagMeshData {
    // No glyphs → no tag at all (not even the bubble): an empty page keeps the
    // mesh valid while the composer has nothing to show.
    if glyphs.is_empty() {
        return TagMeshData {
            pages: vec![TagPageGeometry::default()],
            bubble_size: Vec2::ZERO,
        };
    }
    let mut data = build_tag_mesh_quads(
        glyphs,
        pull_radius,
        scale_factor,
        bubble_opacity,
        lift_px,
        draw_bubble,
    );
    let frame = [data.bubble_size.x * 0.5, lift_px + data.bubble_size.y];
    for page in &mut data.pages {
        page.frame = frame;
    }
    data
}

/// Where a chat bubble's header band ends, in layout space (+y down): midway
/// between the header's lowest glyph and the body's highest, or at the bubble's
/// own bottom (`bubble_bottom`) when the bubble holds nothing but its header.
/// `None` when no glyph is a header glyph.
pub(crate) fn header_band_bottom(glyphs: &[GlyphQuadInput], bubble_bottom: f32) -> Option<f32> {
    let header_bottom = glyphs
        .iter()
        .filter(|glyph| glyph.header)
        .map(|glyph| glyph.center.y + glyph.size.y * 0.5)
        .reduce(f32::max)?;
    let body_top = glyphs
        .iter()
        .filter(|glyph| !glyph.header)
        .map(|glyph| glyph.center.y - glyph.size.y * 0.5)
        .reduce(f32::min);
    Some(body_top.map_or(bubble_bottom, |top| {
        f32::midpoint(header_bottom, top.max(header_bottom))
    }))
}

/// [`build_tag_mesh_data`] for a tag with glyphs: the quads, without the
/// frame.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "finite pixel-space layout geometry; the glam / float operators are the \
              readable form"
)]
fn build_tag_mesh_quads(
    glyphs: &[GlyphQuadInput],
    pull_radius: f32,
    scale_factor: f32,
    bubble_opacity: f32,
    lift_px: f32,
    draw_bubble: bool,
) -> TagMeshData {
    let page_count = glyphs
        .iter()
        .map(|glyph| glyph.page.saturating_add(1))
        .max()
        .unwrap_or(1);

    // The glyph bounding box in layout space (+y down).
    let mut bbox_min = Vec2::splat(f32::INFINITY);
    let mut bbox_max = Vec2::splat(f32::NEG_INFINITY);
    for glyph in glyphs {
        let half = glyph.size * 0.5;
        bbox_min = bbox_min.min(glyph.center - half);
        bbox_max = bbox_max.max(glyph.center + half);
    }
    let bbox_center = (bbox_min + bbox_max) * 0.5;
    let text_size = bbox_max - bbox_min;

    let padding = Vec2::new(HORIZONTAL_PADDING_PX, VERTICAL_PADDING_PX) * scale_factor;
    let bubble_size = text_size + padding;
    let bubble_half = bubble_size * 0.5;

    let mut pages: Vec<TagPageGeometry> = vec![TagPageGeometry::default(); page_count];

    // The bubble's centre in tag-local space: bottom-anchored `lift_px` above
    // the anchor point.
    let bubble_center = Vec2::new(0.0, lift_px + bubble_half.y);

    // Bubble, on page 0: constant negative-half-extent sentinel in UV0, the
    // corner offsets (the SDF sample points) in UV1. Skipped for bare object
    // floating text, which has no backdrop.
    if let Some(page0) = pages.first_mut()
        && draw_bubble
    {
        let sentinel = [-bubble_half.x, -bubble_half.y];
        let corner_offsets = [
            [-bubble_half.x, -bubble_half.y],
            [bubble_half.x, -bubble_half.y],
            [bubble_half.x, bubble_half.y],
            [-bubble_half.x, bubble_half.y],
        ];
        let mut bubble = BUBBLE_COLOR.to_linear();
        bubble.alpha = bubble_opacity;
        page0.push_quad(
            bubble_center,
            bubble_half,
            pull_radius,
            [sentinel; 4],
            corner_offsets,
            bubble.to_f32_array(),
        );
    }

    // Layout space (+y down, top-left origin) → tag-local (+y up, bubble
    // centre at `bubble_center`).
    let to_local = |layout: Vec2| {
        Vec2::new(
            layout.x - bbox_center.x + bubble_center.x,
            bbox_center.y - layout.y + bubble_center.y,
        )
    };

    // A chat bubble's header band, over the backdrop and under the text: the
    // reference's `Rounded_Rect_Top`, in the tag's own colour — white — at the
    // backdrop's opacity. Rounded at the top only: its SDF is a rounded rect
    // twice the band's height centred on the band's bottom edge, of which the
    // quad covers the upper half, so the bottom corners fall inside it.
    let bubble_bottom_layout = bbox_center.y + bubble_half.y;
    if draw_bubble
        && let Some(band_bottom) = header_band_bottom(glyphs, bubble_bottom_layout)
        && let Some(page0) = pages.first_mut()
    {
        let top = bubble_center.y + bubble_half.y;
        let bottom = to_local(Vec2::new(0.0, band_bottom)).y.min(top);
        let height = top - bottom;
        if height > 0.0 {
            let half = Vec2::new(bubble_half.x, height * 0.5);
            let sdf_half = [bubble_half.x, height];
            let mut band = HEADER_BAND_COLOR.to_linear();
            band.alpha = bubble_opacity;
            page0.push_quad(
                Vec2::new(bubble_center.x, bottom + half.y),
                half,
                pull_radius,
                [[-sdf_half[0], -sdf_half[1]]; 4],
                [
                    [-bubble_half.x, 0.0],
                    [bubble_half.x, 0.0],
                    [bubble_half.x, height],
                    [-bubble_half.x, height],
                ],
                band.to_f32_array(),
            );
        }
    }

    let shadow_offset = SHADOW_OFFSET_PX * scale_factor;
    for pass in [TagQuadPass::Shadow, TagQuadPass::Glyph] {
        for glyph in glyphs {
            if pass == TagQuadPass::Shadow && glyph.header {
                continue;
            }
            let Some(page) = pages.get_mut(glyph.page) else {
                continue;
            };
            let z = pull_radius
                + PAGE_PULL_STEP_METRES * u16::try_from(glyph.page).map_or(0.0, f32::from);
            let uv0 = [
                [glyph.uv_min.x, glyph.uv_max.y],
                [glyph.uv_max.x, glyph.uv_max.y],
                [glyph.uv_max.x, glyph.uv_min.y],
                [glyph.uv_min.x, glyph.uv_min.y],
            ];
            let (center, color) = match pass {
                TagQuadPass::Shadow => (
                    to_local(glyph.center) + shadow_offset,
                    [0.0, 0.0, 0.0, glyph.color.alpha],
                ),
                TagQuadPass::Glyph => (to_local(glyph.center), glyph.color.to_f32_array()),
            };
            page.push_quad(center, glyph.size * 0.5, z, uv0, [[0.0, 0.0]; 4], color);
        }
    }

    TagMeshData { pages, bubble_size }
}

/// The two glyph passes of `build_tag_mesh_data`, in paint order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagQuadPass {
    /// The black offset copy under every glyph.
    Shadow,
    /// The tinted glyph itself.
    Glyph,
}

/// Pour one page's geometry into a mesh asset.
fn write_page_mesh(mesh: &mut Mesh, geometry: TagPageGeometry) {
    mesh.insert_attribute(
        ATTRIBUTE_TAG_FRAME,
        vec![geometry.frame; geometry.positions.len()],
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, geometry.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, geometry.uvs0);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, geometry.uvs1);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, geometry.colors);
    mesh.insert_indices(bevy::mesh::Indices::U32(geometry.indices));
}

/// An empty tag mesh (a tag with no content yet).
fn empty_tag_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    );
    write_page_mesh(&mut mesh, TagPageGeometry::default());
    mesh
}

/// Rebuild the mesh(es) of every tag whose text layout changed: resolve each
/// glyph's atlas page, UVs and section colour, run `build_tag_mesh_data`,
/// and pour the result into the tag's mesh (page 0) and its [`NameTagPage`]
/// children (further pages — rare, e.g. emoji in a name). Also records the
/// bubble's physical size in [`NameTagPixelSize`].
#[expect(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::arithmetic_side_effects,
    reason = "the mesh rebuild is the single fan-in of layout, atlas, material and page \
              state, and its UV / pull math is finite pixel-space geometry"
)]
pub(crate) fn build_tag_meshes(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<NameTagMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut registry, mut hover_registry, mut bubble_registry): (
        ResMut<NameTagMaterials>,
        ResMut<HoverTextMaterials>,
        ResMut<ChatBubbleMaterials>,
    ),
    mut changed: Query<
        (
            Entity,
            (&TextLayoutInfo, &ComputedTextBlock, Option<&TagHeaderLines>),
            &NameTagPullRadius,
            &mut NameTagPixelSize,
            Option<&Mesh3d>,
            Option<&Children>,
            Option<&WorldTextStyle>,
        ),
        (Changed<TextLayoutInfo>, With<TagText>),
    >,
    colors: Query<&TextColor>,
    pages: Query<(), With<NameTagPage>>,
) {
    for (
        entity,
        (layout, computed, header_lines),
        pull_radius,
        mut pixel_size,
        mesh3d,
        children,
        style,
    ) in &mut changed
    {
        // Absent style = name tag (the historical default).
        let style = style.copied().unwrap_or(WorldTextStyle::NAME_TAG);
        // The leading lines a chat bubble draws as its header; the block's
        // sections are its root (0) and then one per line.
        let bubble_header = header_lines.and_then(|header| header.0);
        let header_lines = bubble_header.unwrap_or(0);
        // Select the fade registry this entity samples; a bare `&mut` to the
        // chosen `ResMut`'s inner value, so `material_for` / `bubble_opacity`
        // read through one binding below.
        let registry: &mut NameTagMaterials = if style.use_hover_registry {
            &mut hover_registry.0
        } else if bubble_header.is_some() {
            &mut bubble_registry.0
        } else {
            &mut registry
        };
        let scale_factor = if layout.scale_factor > 0.0 {
            layout.scale_factor
        } else {
            1.0
        };

        // Resolve glyphs → per-page quad inputs (atlas pages keyed in order of
        // first appearance; page 0 always exists for the bubble).
        let mut atlas_pages: Vec<AssetId<Image>> = Vec::new();
        let mut quads: Vec<GlyphQuadInput> = Vec::new();
        for glyph in &layout.glyphs {
            let atlas = glyph.atlas_info.texture;
            let Some(image) = images.get(atlas) else {
                continue;
            };
            let atlas_size = image.size_f32();
            if atlas_size.x <= 0.0 || atlas_size.y <= 0.0 {
                continue;
            }
            let page = atlas_pages
                .iter()
                .position(|known| *known == atlas)
                .unwrap_or_else(|| {
                    atlas_pages.push(atlas);
                    atlas_pages.len().saturating_sub(1)
                });
            let line_color = computed
                .entities()
                .get(usize::try_from(glyph.section_index).unwrap_or(usize::MAX))
                .and_then(|section| colors.get(section.entity).ok())
                .map_or(Color::WHITE, |text_color| text_color.0);
            let color = if glyph.atlas_info.is_alpha_mask {
                line_color.to_linear()
            } else {
                LinearRgba::WHITE
            };
            // Section 0 is the block's empty root; line `n` is section `n + 1`.
            let line = usize::try_from(glyph.section_index)
                .unwrap_or(usize::MAX)
                .wrapping_sub(1);
            quads.push(GlyphQuadInput {
                center: glyph.position,
                size: glyph.atlas_info.rect.size(),
                uv_min: glyph.atlas_info.rect.min / atlas_size,
                uv_max: glyph.atlas_info.rect.max / atlas_size,
                page,
                color,
                header: line < header_lines,
            });
        }

        let data = build_tag_mesh_data(
            &quads,
            pull_radius.0,
            scale_factor,
            registry.bubble_opacity,
            style.lift_px * scale_factor,
            style.draw_bubble,
        );
        pixel_size.set_if_neq(NameTagPixelSize(data.bubble_size));

        // Page 0 rides the tag entity.
        let mut page_geometries = data.pages.into_iter();
        let page0 = page_geometries.next().unwrap_or_default();
        let page0_atlas = atlas_pages.first().copied().unwrap_or_default();
        let page0_material = registry.material_for(page0_atlas, &mut images, &mut materials);
        // Never hand the GPU mesh allocator a zero-vertex mesh: it skips
        // allocating an empty vertex buffer but still tries to copy into the
        // (now absent) slab key, flooding the log with `slab_allocator`
        // use-after-free errors (viewer-r26). Page 0 is empty whenever the tag
        // has no renderable glyphs yet — a just-spawned tag whose name has not
        // resolved, or one whose glyph atlas has not finished streaming. A
        // later `TextLayoutInfo` change rebuilds it with geometry (the name
        // resolving, or the per-frame distance line updating), so skipping the
        // empty write loses nothing and self-heals; a tag that already has a
        // mesh keeps its last geometry rather than blanking to zero vertices.
        if !page0.positions.is_empty() {
            if let Some(handle) = mesh3d {
                if let Some(mut mesh) = meshes.get_mut(handle) {
                    write_page_mesh(&mut mesh, page0);
                }
            } else {
                let mut mesh = empty_tag_mesh();
                write_page_mesh(&mut mesh, page0);
                commands.entity(entity).insert(Mesh3d(meshes.add(mesh)));
            }
        }
        commands
            .entity(entity)
            .insert(MeshMaterial3d(page0_material));

        // Existing page children, in order.
        let existing: Vec<Entity> = children
            .into_iter()
            .flat_map(|c| c.iter())
            .filter(|child| pages.contains(*child))
            .collect();
        let mut extra_pages = page_geometries.enumerate();
        let mut existing_iter = existing.into_iter();
        loop {
            match (existing_iter.next(), extra_pages.next()) {
                (Some(child), Some((index, geometry))) => {
                    let atlas = atlas_pages
                        .get(index.saturating_add(1))
                        .copied()
                        .unwrap_or_default();
                    let material = registry.material_for(atlas, &mut images, &mut materials);
                    let mut mesh = empty_tag_mesh();
                    write_page_mesh(&mut mesh, geometry);
                    commands
                        .entity(child)
                        .insert((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material)));
                }
                (Some(child), None) => {
                    commands.entity(child).try_despawn();
                }
                (None, Some((index, geometry))) => {
                    let atlas = atlas_pages
                        .get(index.saturating_add(1))
                        .copied()
                        .unwrap_or_default();
                    let material = registry.material_for(atlas, &mut images, &mut materials);
                    let mut mesh = empty_tag_mesh();
                    write_page_mesh(&mut mesh, geometry);
                    let page = commands
                        .spawn(tag_page_render_bundle(meshes.add(mesh), material))
                        .id();
                    commands.entity(entity).add_child(page);
                }
                (None, None) => break,
            }
        }
    }
}

/// Apply the name-tag appearance settings when they change: the fade
/// distances rewrite every live [`NameTagMaterial`]'s params (a bind-group
/// recreation per material — fine for a settings change, forbidden per
/// frame), and a bubble-opacity change forces every tag's mesh to rebuild
/// (the opacity rides the bubble's vertex colour) by re-marking its layout
/// changed.
#[expect(
    clippy::float_cmp,
    reason = "the registry stores verbatim copies of the setting values, so exact \
              equality is the correct change test"
)]
pub(crate) fn apply_name_tag_settings(
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
    mut registry: ResMut<NameTagMaterials>,
    mut bubbles: ResMut<ChatBubbleMaterials>,
    mut materials: ResMut<Assets<NameTagMaterial>>,
    mut layouts: Query<&mut TextLayoutInfo, With<TagText>>,
) {
    let Some(settings) = settings else {
        return;
    };
    if !settings.is_changed() {
        return;
    }
    let store = settings.store();
    let fade_start = store
        .get_f32(SETTING_FADE_START)
        .unwrap_or(DEFAULT_FADE_START_METRES);
    let fade_range = store
        .get_f32(SETTING_FADE_RANGE)
        .unwrap_or(DEFAULT_FADE_RANGE_METRES);
    let bubble_opacity = store.get_f32(SETTING_BUBBLE_OPACITY).unwrap_or(0.5);

    let mut restyled = false;
    for (registry, fade_start) in [
        (&mut *registry, fade_start),
        (&mut bubbles.0, fade_start * CHAT_BUBBLE_FADE_FACTOR),
    ] {
        if fade_start != registry.fade_start || fade_range != registry.fade_range {
            registry.fade_start = fade_start;
            registry.fade_range = fade_range;
            let params = registry.params();
            for handle in registry.handles() {
                if let Some(mut material) = materials.get_mut(handle) {
                    material.params = params;
                }
            }
        }
        if bubble_opacity != registry.bubble_opacity {
            registry.bubble_opacity = bubble_opacity;
            restyled = true;
        }
    }
    if restyled {
        for mut layout in &mut layouts {
            layout.set_changed();
        }
    }
}

// ---------------------------------------------------------------------------
// Placement: anchor following, smoothing, cutoff, screen rect, hit test.
// ---------------------------------------------------------------------------

/// The dead band, metres, before a tag re-targets to a moved anchor point (the
/// reference's `NAMETAG_UPDATE_THRESHOLD`): small head bobbing does not drag
/// the tag around.
const RETARGET_DEAD_BAND_METRES: f32 = 0.3;

/// The tighter **vertical** dead band, metres: the tag's float height gets
/// corrected (posed-head fitting) in steps smaller than the overall dead
/// band, and those corrections must land — while ordinary head-bob stays
/// below this.
const RETARGET_VERTICAL_DEAD_BAND_METRES: f32 = 0.1;

/// The exponential smoothing time constant, seconds, for a tag easing toward
/// its (dead-banded) target — the reference's `LLSmoothInterpolation` 0.2 s.
const SMOOTHING_TIME_CONSTANT_SECS: f32 = 0.2;

/// Below this remaining distance, metres, the easing snaps to its target so a
/// settled tag stops writing its transform every frame.
const SMOOTHING_SNAP_METRES: f32 = 0.002;

/// A world-space name-tag billboard, pointing back at the avatar anchor it
/// floats over so `follow_tag_anchors` can track the anchor's world position
/// each frame.
///
/// The avatar layer spawns it (`sl_viewer_world_avatar::avatars`) and composes
/// what it says (`…::name_tag_content`); the placement and rendering are this
/// module's, so the marker the placement queries by lives here.
#[derive(Component, Debug, Clone, Copy)]
pub struct NameTag {
    /// The avatar anchor entity (sphere or body root) this tag labels.
    pub anchor: Entity,
    /// The height, in metres above the anchor's world position, at which to
    /// float the tag (a sphere's top or a body's head).
    pub tag_height: f32,
    /// The entity posed at the avatar's head joint, a child of
    /// [`Self::anchor`], which a tag follows when the user turned the legacy
    /// placement off; `None` for an avatar without a skeleton.
    pub head: Option<Entity>,
    /// How far above the head joint the tag floats in that placement, metres
    /// (the reference's `NAMETAG_VERT_OFFSET_WEIGHT` share of the body
    /// height).
    pub head_clearance: f32,
}

/// Which of the reference's screen-coverage levels a tag is drawn at
/// (`LLHUDNameTag::setLOD`): the more of the screen the tags in front of it
/// already cover, the fewer of its lines show, until none does.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NameTagLod(u8);

impl NameTagLod {
    /// The level for the share of the window the nearer tags cover
    /// (`LOD_0/1/2_SCREEN_COVERAGE`).
    fn for_coverage(coverage: f32) -> Self {
        if coverage > 0.40 {
            Self(3)
        } else if coverage > 0.30 {
            Self(2)
        } else if coverage > 0.15 {
            Self(1)
        } else {
            Self(0)
        }
    }

    /// The most lines a tag shows at this level, the **last** ones kept
    /// (`getMaxLines` over an avatar tag's 11): all of them, half, a third,
    /// none — at the last level the tag is not drawn at all.
    pub(crate) const fn max_lines(self) -> usize {
        match self.0 {
            0 => 11,
            1 => 5,
            2 => 3,
            _ => 0,
        }
    }
}

/// A tag's brief-mode clock: when it was last (re)shown, and the opacity that
/// leaves it, which the overlap solver packs into the tag's [`MeshTag`].
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct NameTagBrief {
    /// When the tag last appeared or changed, seconds of app time; `None`
    /// while it is not on screen.
    shown_at: Option<f32>,
    /// The opacity the brief mode leaves the tag at (`1` outside the mode).
    alpha: f32,
}

/// The opacity of a tag shown briefly `elapsed` seconds after it appeared, or
/// `None` once its time is over (`idleUpdateNameTag`'s `RENDER_NAME_FADE`):
/// full until the last [`BRIEF_FADE_SECONDS`] of `show_time`, then fading out.
fn brief_alpha(elapsed: f32, show_time: f32) -> Option<f32> {
    if elapsed >= show_time {
        return None;
    }
    let fade_start = show_time - BRIEF_FADE_SECONDS;
    Some(if elapsed > fade_start {
        (1.0 - (elapsed - fade_start) / BRIEF_FADE_SECONDS).clamp(0.0, 1.0)
    } else {
        1.0
    })
}

/// Per-tag anchor-follow smoothing state (the reference's smoothed
/// root-to-head offset): the dead-banded target and the eased position last
/// written to the tag's [`Transform`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub(crate) struct NameTagSmooth {
    /// The dead-banded target the tag is easing toward.
    target: Option<Vec3>,
    /// The eased position last written (`None` until first placement, which
    /// snaps).
    current: Option<Vec3>,
}

/// The tag's current on-screen bubble rectangle (logical px, window top-left
/// origin — [`Window::cursor_position`] space), its camera distance and the
/// position of the avatar it labels. Filled by [`follow_tag_anchors`]; the
/// anti-overlap solver shifts it and the cursor hit test ([`NameTagHitTest`])
/// reads it.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct NameTagScreenRect {
    /// The bubble rect, or `None` while the tag projects off-screen.
    pub(crate) rect: Option<Rect>,
    /// Camera→tag distance, metres (the screen-coverage LOD's front-to-back
    /// order).
    pub(crate) camera_distance: f32,
    /// The labelled avatar's position (its anchor, Bevy world space): a hit on
    /// the tag is placed on the camera-facing plane through it, as the
    /// reference's `LLHUDNameTag::lineSegmentIntersect` places it.
    pub(crate) anchor: Vec3,
}

/// The renderer-side components of one tag entity, composed by
/// `avatars::spawn_label` alongside the avatar-side identity components
/// (`NameTag`, `AvatarPickTarget`, `TagContent`).
#[must_use]
pub fn name_tag_render_bundle(pull_radius: f32) -> impl Bundle {
    (
        TagText::default(),
        TextLayout {
            justify: Justify::Center,
            linebreak: LineBreak::WordOrCharacter,
        },
        // The reference wraps tag text at 298 px (`NAMETAG_MAX_WIDTH`).
        TextBounds {
            width: Some(MAX_TAG_WIDTH_PX),
            height: None,
        },
        NameTagPullRadius(pull_radius),
        NameTagPixelSize::default(),
        NameTagScreenRect::default(),
        NameTagSmooth::default(),
        (
            NameTagOverlapOffset::default(),
            NameTagLod::default(),
            NameTagBrief::default(),
        ),
        bevy::mesh::MeshTag::new(NEUTRAL_MESH_TAG),
        // An overlay, not world translucency: never drawn before the sea.
        WorldTextOverlay,
        Transform::default(),
        // Hidden until the first placement so it never flashes at the origin.
        Visibility::Hidden,
        // Tag-local units are px ÷ 1024, not world geometry — the mesh AABB
        // is meaningless for culling, and the CPU distance cutoff already
        // hides far tags.
        bevy::camera::visibility::NoFrustumCulling,
        tag_render_layers(),
    )
}

/// The renderer-side components of one **extra atlas page** of a tag: a child of
/// the tag entity carrying that page's own mesh and material, and no placement
/// state of its own (it inherits the tag's transform and visibility).
///
/// A page is a [`Transparent3d`](bevy::core_pipeline::core_3d::Transparent3d) item
/// in its own right, so it needs every render-side property of the tag entity —
/// including [`WorldTextOverlay`].
fn tag_page_render_bundle(mesh: Handle<Mesh>, material: Handle<NameTagMaterial>) -> impl Bundle {
    (
        NameTagPage,
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform::IDENTITY,
        Visibility::Inherited,
        // Without a neutral MeshTag the shader would unpack tag 0 as a
        // −32768 px offset and draw the page far off-screen. (Different font
        // sizes use different atlas pages, so multi-page tags are the NORM for
        // any tag with small + name lines.)
        MeshTag::new(NEUTRAL_MESH_TAG),
        WorldTextOverlay,
        bevy::camera::visibility::NoFrustumCulling,
        tag_render_layers(),
    )
}

/// Follow each tag's avatar anchor: dead-banded, exponentially-smoothed world
/// placement (`Transform`), the distance cutoff and preference gates
/// (`Visibility`), and the projected on-screen bubble rect the overlap solver
/// and hit test consume.
///
/// Runs in `PostUpdate` before transform propagation, reading the anchor
/// root's **`Transform`** (anchor roots are top-level entities, so their local
/// transform *is* their world pose — and unlike `GlobalTransform` it is
/// current this frame).
#[expect(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::arithmetic_side_effects,
    reason = "a system's parameters are its data access, the per-tag query row is the \
              placement state in one fetch, and the smoothing / projection math is \
              finite metre- and pixel-space geometry"
)]
pub(crate) fn follow_tag_anchors(
    time: Res<Time>,
    cameras: Query<(&Camera, &GlobalTransform), With<sl_viewer_world_api::ViewerCamera>>,
    anchors: Query<(&Transform, Option<&Visibility>), (With<AvatarAnchor>, Without<NameTag>)>,
    heads: Query<&Transform, (Without<AvatarAnchor>, Without<NameTag>)>,
    mut tags: Query<
        (
            &NameTag,
            Option<&AvatarPickTarget>,
            &NameTagPixelSize,
            Option<Ref<TagContent>>,
            &mut NameTagBrief,
            &mut NameTagSmooth,
            &mut Transform,
            &mut Visibility,
            &mut NameTagScreenRect,
        ),
        Without<AvatarAnchor>,
    >,
    (registry, bubble_registry): (
        Option<Res<NameTagMaterials>>,
        Option<Res<ChatBubbleMaterials>>,
    ),
    settings: Option<Res<sl_viewer_settings::ViewerSettings>>,
    (identity, camera_mode): (
        Option<Res<SlIdentity>>,
        Option<Res<sl_viewer_world_api::CameraMode>>,
    ),
) {
    let Ok((camera, camera_transform)) = cameras.single() else {
        return;
    };
    // The own tag is never drawn from inside the own head (`idleUpdateNameTag`
    // refuses it in mouselook, chat bubble or not).
    let mouselook = camera_mode
        .as_deref()
        .is_some_and(|mode| *mode == sl_viewer_world_api::CameraMode::Mouselook);
    // The preferences gates (optional resources, so a headless test's bare
    // world runs ungated): a store without the keys means "shown".
    let store = settings.as_ref().map(|settings| settings.store());
    let flag = |name: &str, default: bool| {
        store
            .and_then(|store| store.get_bool(name).ok())
            .unwrap_or(default)
    };
    let number = |name: &str, default: f32| {
        store
            .and_then(|store| store.get_f32(name).ok())
            .filter(|value| value.is_finite())
            .unwrap_or(default)
    };
    let show_tags = flag(SETTING_SHOW_NAME_TAGS, true);
    let show_own = flag(SETTING_SHOW_OWN_NAME_TAG, true);
    let show_briefly = flag(SETTING_SHOW_BRIEFLY, false);
    let show_time = number(SETTING_SHOW_TIME, DEFAULT_SHOW_TIME_SECONDS).max(BRIEF_FADE_SECONDS);
    let z_offset = number(SETTING_Z_OFFSET, 0.0);
    let legacy_position = flag(SETTING_LEGACY_POSITION, true);
    let now = time.elapsed_secs();
    let own_agent = identity.as_ref().and_then(|identity| identity.agent_id);
    let (fade_start, fade_range) = registry.as_ref().map_or(
        (DEFAULT_FADE_START_METRES, DEFAULT_FADE_RANGE_METRES),
        |r| (r.fade_start, r.fade_range),
    );
    let hide_beyond = fade_start + fade_range;
    let bubble_hide_beyond = bubble_registry.as_ref().map_or(
        DEFAULT_FADE_START_METRES * CHAT_BUBBLE_FADE_FACTOR + DEFAULT_FADE_RANGE_METRES,
        |r| r.0.fade_start + r.0.fade_range,
    );
    let camera_position = camera_transform.translation();
    let scale_factor = camera.target_scaling_factor().unwrap_or(1.0);
    // Frame-rate-independent exponential approach factor for the smoothing
    // time constant (`1 − e^(−dt/tc)`).
    let approach = 1.0 - (-time.delta_secs() / SMOOTHING_TIME_CONSTANT_SECS).exp();

    for (
        tag,
        pick,
        pixel_size,
        content,
        mut brief,
        mut smooth,
        mut transform,
        mut visibility,
        mut screen_rect,
    ) in &mut tags
    {
        // A tag that changed starts its brief showing over (the reference's
        // `clearNameTag` resets `mTimeVisible`).
        if content.is_some_and(|content| content.is_changed()) && brief.shown_at.is_some() {
            brief.shown_at = Some(now);
        }
        let is_own = own_agent.is_some() && pick.map(AvatarPickTarget::agent) == own_agent;
        // A tag composed with no lines is one RLV's `@shownametags` took away.
        let emptied = content
            .as_ref()
            .is_some_and(|content| content.lines.is_empty());
        // A chat bubble shows whatever the tag settings say (`render_name =
        // visible_chat || visible_typing || …`), and is never shown briefly.
        let bubble = content
            .as_ref()
            .is_some_and(|content| content.layout.is_chat_bubble());
        let hidden_by_settings = !bubble && (!show_tags || (is_own && !show_own));
        if hidden_by_settings || (is_own && mouselook) || emptied {
            visibility.set_if_neq(Visibility::Hidden);
            brief.set_if_neq(NameTagBrief::default());
            continue;
        }
        let Ok((anchor, anchor_visibility)) = anchors.get(tag.anchor) else {
            visibility.set_if_neq(Visibility::Hidden);
            brief.set_if_neq(NameTagBrief::default());
            continue;
        };
        // An avatar the viewer does not draw (derendered, filtered out) keeps
        // its placeholder for the radar and the minimap, hidden — and its tag
        // goes with it, as the reference's goes with the killed object.
        if anchor_visibility == Some(&Visibility::Hidden) {
            visibility.set_if_neq(Visibility::Hidden);
            brief.set_if_neq(NameTagBrief::default());
            screen_rect.set_if_neq(NameTagScreenRect {
                rect: None,
                camera_distance: f32::INFINITY,
                anchor: anchor.translation,
            });
            continue;
        }
        let base = anchor.translation;
        // Float the tag above the avatar (per-component add to avoid the
        // `arithmetic_side_effects` lint on the glam `Vec3` operator): over
        // its standing height, or — with the legacy placement off — over its
        // posed head, so it follows a sitting or dancing avatar
        // (`idleCalcNameTagPosition`), raised by the user's offset either way.
        let followed_head = tag
            .head
            .filter(|_| !legacy_position)
            .and_then(|head| heads.get(head).ok())
            .map(|head| anchor.transform_point(head.translation));
        let head = match followed_head {
            Some(joint) => Vec3::new(joint.x, joint.y + tag.head_clearance + z_offset, joint.z),
            None => Vec3::new(base.x, base.y + tag.tag_height + z_offset, base.z),
        };

        // Dead band, then exponential approach (snap on first placement and
        // when settled, so a stationary avatar writes nothing). The vertical
        // axis uses a tighter band so head-height corrections land.
        let target = match smooth.target {
            Some(previous)
                if previous.distance(head) <= RETARGET_DEAD_BAND_METRES
                    && (previous.y - head.y).abs() <= RETARGET_VERTICAL_DEAD_BAND_METRES =>
            {
                previous
            }
            _ => {
                smooth.target = Some(head);
                head
            }
        };
        let position = match smooth.current {
            None => target,
            Some(current) if current.distance(target) <= SMOOTHING_SNAP_METRES => {
                if current == target { current } else { target }
            }
            Some(current) => current.lerp(target, approach.clamp(0.0, 1.0)),
        };
        if smooth.current != Some(position) {
            smooth.current = Some(position);
        }
        if transform.translation != position {
            transform.translation = position;
        }

        // Distance cutoff: fully faded tags stop rendering at all (the
        // reference culls at fade distance + range).
        let camera_distance = camera_position.distance(position);
        if camera_distance
            > if bubble {
                bubble_hide_beyond
            } else {
                hide_beyond
            }
        {
            visibility.set_if_neq(Visibility::Hidden);
            brief.set_if_neq(NameTagBrief::default());
            screen_rect.set_if_neq(NameTagScreenRect {
                rect: None,
                camera_distance,
                anchor: base,
            });
            continue;
        }
        // The brief mode: shown for its time after it came into view or
        // changed, fading out over the last second, then hidden until it
        // changes or leaves the view and comes back (the reference resets the
        // clock while the avatar is not visible).
        let shown_at = brief.shown_at.unwrap_or(now);
        let alpha = if show_briefly && !bubble {
            brief_alpha(now - shown_at, show_time)
        } else {
            Some(1.0)
        };
        let Some(alpha) = alpha else {
            brief.set_if_neq(NameTagBrief {
                shown_at: Some(shown_at),
                alpha: 0.0,
            });
            visibility.set_if_neq(Visibility::Hidden);
            screen_rect.set_if_neq(NameTagScreenRect {
                rect: None,
                camera_distance,
                anchor: base,
            });
            continue;
        };
        brief.set_if_neq(NameTagBrief {
            shown_at: Some(shown_at),
            alpha,
        });
        visibility.set_if_neq(Visibility::Inherited);

        // The bubble's on-screen rect (logical px): bottom-centred on the
        // projected anchor, lifted by the baked screen offset.
        let rect = camera
            .world_to_viewport(camera_transform, position)
            .ok()
            .map(|projected| {
                let size = pixel_size.0 / scale_factor.max(f32::EPSILON);
                let bottom = projected.y - BASE_LIFT_PX;
                Rect::new(
                    projected.x - size.x * 0.5,
                    bottom - size.y,
                    projected.x + size.x * 0.5,
                    bottom,
                )
            });
        screen_rect.set_if_neq(NameTagScreenRect {
            rect,
            camera_distance,
            anchor: base,
        });
    }
}

/// Thin out tags that crowd the screen (`LLHUDNameTag::updateAll`): walking the
/// on-screen tags front to back, each takes the level the tags **in front of
/// it** leave — a sixth of the window covered drops it to its last five lines,
/// three tenths to its last three, two fifths hides it — so the nearest tags
/// stay whole and a crowd's far tags give way. A tag's own area counts for the
/// ones behind it whatever it is drawn at, as in the reference.
pub(crate) fn assign_tag_lod(
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    mut tags: Query<
        (
            Entity,
            &mut NameTagLod,
            &mut NameTagScreenRect,
            &mut Visibility,
        ),
        With<NameTag>,
    >,
) {
    let Some(window) = window else {
        return;
    };
    let window_area = window.width() * window.height();
    if window_area <= 0.0 {
        return;
    }
    let mut order: Vec<(Entity, f32, f32)> = tags
        .iter()
        .filter(|(_, _, _, visibility)| **visibility != Visibility::Hidden)
        .filter_map(|(entity, _, screen_rect, _)| {
            screen_rect.rect.map(|rect| {
                (
                    entity,
                    screen_rect.camera_distance,
                    rect.width() * rect.height(),
                )
            })
        })
        .collect();
    order.sort_by(|left, right| left.1.total_cmp(&right.1).then(left.0.cmp(&right.0)));
    let mut covered = 0.0_f32;
    for (entity, _distance, area) in order {
        let Ok((_, mut lod, mut screen_rect, mut visibility)) = tags.get_mut(entity) else {
            continue;
        };
        let level = NameTagLod::for_coverage(covered / window_area);
        lod.set_if_neq(level);
        covered += area;
        if level.max_lines() == 0 {
            visibility.set_if_neq(Visibility::Hidden);
            let hidden = NameTagScreenRect {
                rect: None,
                ..*screen_rect
            };
            screen_rect.set_if_neq(hidden);
        }
    }
}

// ---------------------------------------------------------------------------
// Anti-overlap: bounded screen-space spring separation.
// ---------------------------------------------------------------------------

/// The reference's soft-rect padding, logical px, around each tag when testing
/// overlap (`llhudnametag.cpp` `BUFFER_SIZE`).
const OVERLAP_BUFFER_PX: f32 = 2.0;

/// Spring iterations per frame (`NUM_OVERLAP_ITERATIONS`).
const OVERLAP_ITERATIONS: usize = 10;

/// The fraction of each remaining overlap corrected per iteration
/// (`SPRING_STRENGTH`).
const OVERLAP_SPRING_STRENGTH: f32 = 0.7;

/// The camera speed, m/s, above which the solve freezes (the reference's
/// `MAX_STABLE_CAMERA_VELOCITY`): while the view is flying, rects churn every
/// frame and separating them just makes tags dance.
const OVERLAP_FREEZE_CAMERA_SPEED: f32 = 0.1;

/// The maximum anti-overlap displacement, in tag heights (the **user's**
/// bound, deliberately not in the reference: a separated tag must stay
/// recognisably over its avatar, never drift far away).
const MAX_OVERLAP_DISPLACEMENT_TAG_HEIGHTS: f32 = 1.5;

/// Below this remaining screen distance, logical px, the offset smoothing
/// snaps to its target so settled tags stop writing.
const OVERLAP_SNAP_PX: f32 = 0.5;

/// Per-tag anti-overlap state: the solved target offset and the smoothed
/// offset actually applied (both logical px, viewport axes — +y down).
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct NameTagOverlapOffset {
    /// This frame's solved separation offset.
    target: Vec2,
    /// The smoothed offset last applied (eases toward [`Self::target`]).
    current: Vec2,
}

/// Solve screen-space separation offsets for a set of (already buffered) tag
/// rects: a bounded port of the reference's spring de-overlap. Pure and
/// deterministic — rects are processed in the caller's (sorted) order, from
/// zero offsets each call, so isolated tags always resolve to zero and the
/// result is independent of history.
///
/// Each entry is `(rect, max_offset)`; the result is one offset per entry
/// (viewport axes, +y down), each clamped to its `max_offset` length.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "finite screen-space rect geometry; the float operators are the readable form"
)]
pub(crate) fn solve_overlap_offsets(tags: &[(Rect, f32)]) -> Vec<Vec2> {
    let mut offsets = vec![Vec2::ZERO; tags.len()];
    if tags.len() < 2 {
        return offsets;
    }
    for _ in 0..OVERLAP_ITERATIONS {
        let mut any = false;
        for first in 0..tags.len() {
            for second in first.saturating_add(1)..tags.len() {
                let (Some((rect_a, max_a)), Some((rect_b, max_b))) =
                    (tags.get(first), tags.get(second))
                else {
                    continue;
                };
                let (Some(off_a), Some(off_b)) =
                    (offsets.get(first).copied(), offsets.get(second).copied())
                else {
                    continue;
                };
                let a = Rect {
                    min: rect_a.min + off_a,
                    max: rect_a.max + off_a,
                };
                let b = Rect {
                    min: rect_b.min + off_b,
                    max: rect_b.max + off_b,
                };
                let overlap_x = a.max.x.min(b.max.x) - a.min.x.max(b.min.x);
                let overlap_y = a.max.y.min(b.max.y) - a.min.y.max(b.min.y);
                if overlap_x <= 0.0 || overlap_y <= 0.0 {
                    continue;
                }
                any = true;
                // Separate along the axis of least penetration; bigger tags
                // move less (area-weighted, the reference's mass weighting).
                let area_a = (a.max.x - a.min.x).max(1.0) * (a.max.y - a.min.y).max(1.0);
                let area_b = (b.max.x - b.min.x).max(1.0) * (b.max.y - b.min.y).max(1.0);
                let weight_a = area_b / (area_a + area_b);
                let weight_b = 1.0 - weight_a;
                let correction = OVERLAP_SPRING_STRENGTH
                    * if overlap_x < overlap_y {
                        overlap_x
                    } else {
                        overlap_y
                    };
                let direction = if overlap_x < overlap_y {
                    // Horizontal separation, by centre order (ties: `first`
                    // goes left).
                    let sign = if a.center().x <= b.center().x {
                        -1.0
                    } else {
                        1.0
                    };
                    Vec2::new(sign, 0.0)
                } else {
                    // Vertical separation (ties: `first` goes up — screen
                    // −y).
                    let sign = if a.center().y <= b.center().y {
                        -1.0
                    } else {
                        1.0
                    };
                    Vec2::new(0.0, sign)
                };
                let moved_a = off_a + direction * (correction * weight_a);
                let moved_b = off_b - direction * (correction * weight_b);
                if let Some(slot) = offsets.get_mut(first) {
                    *slot = moved_a.clamp_length_max(*max_a);
                }
                if let Some(slot) = offsets.get_mut(second) {
                    *slot = moved_b.clamp_length_max(*max_b);
                }
            }
        }
        if !any {
            break;
        }
    }
    offsets
}

/// Separate overlapping tags on screen: solve bounded offsets from this
/// frame's projected rects, smooth each tag's applied offset toward its
/// target, and push the result into the per-instance [`MeshTag`] (whole
/// physical px — written only when the packed value changes, so settled
/// scenes write nothing) and into [`NameTagScreenRect`] for the hit test.
///
/// The solve freezes (offsets hold, smoothing continues) while the camera
/// moves faster than `OVERLAP_FREEZE_CAMERA_SPEED`, like the reference —
/// separating rects that churn every frame just makes tags dance.
#[expect(
    clippy::type_complexity,
    clippy::arithmetic_side_effects,
    reason = "the per-tag query row is the solver state in one fetch, and the offset \
              smoothing / packing math is finite pixel-space geometry"
)]
pub(crate) fn solve_tag_overlap(
    time: Res<Time>,
    mut last_camera: Local<Option<Vec3>>,
    cameras: Query<(&Camera, &GlobalTransform), With<sl_viewer_world_api::ViewerCamera>>,
    mut tags: Query<
        (
            &AvatarPickTarget,
            &NameTagPixelSize,
            &mut NameTagScreenRect,
            &mut NameTagOverlapOffset,
            &mut MeshTag,
            &NameTagBrief,
            &Visibility,
        ),
        With<NameTag>,
    >,
) {
    let Ok((camera, camera_transform)) = cameras.single() else {
        return;
    };
    let camera_position = camera_transform.translation();
    let dt = time.delta_secs();
    let camera_speed = last_camera
        .map(|last| {
            if dt > 0.0 {
                last.distance(camera_position) / dt
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    *last_camera = Some(camera_position);
    let scale_factor = camera.target_scaling_factor().unwrap_or(1.0);

    // Gather the visible, on-screen tags in a deterministic order.
    let mut entries: Vec<(AgentKey, Rect, f32)> = tags
        .iter()
        .filter(|(_, _, screen_rect, _, _, _, visibility)| {
            **visibility != Visibility::Hidden && screen_rect.rect.is_some()
        })
        .filter_map(|(pick, pixel_size, screen_rect, _, _, _, _)| {
            screen_rect.rect.map(|rect| {
                let buffered = Rect {
                    min: rect.min - Vec2::splat(OVERLAP_BUFFER_PX),
                    max: rect.max + Vec2::splat(OVERLAP_BUFFER_PX),
                };
                let tag_height = (pixel_size.0.y / scale_factor.max(f32::EPSILON)).max(1.0);
                (
                    pick.agent(),
                    buffered,
                    tag_height * MAX_OVERLAP_DISPLACEMENT_TAG_HEIGHTS,
                )
            })
        })
        .collect();
    entries.sort_by_key(|(agent, _, _)| *agent);

    let solved: bevy::platform::collections::HashMap<AgentKey, Vec2> = if camera_speed
        <= OVERLAP_FREEZE_CAMERA_SPEED
    {
        let inputs: Vec<(Rect, f32)> = entries.iter().map(|(_, rect, max)| (*rect, *max)).collect();
        let offsets = solve_overlap_offsets(&inputs);
        entries
            .iter()
            .zip(offsets)
            .map(|((agent, _, _), offset)| (*agent, offset))
            .collect()
    } else {
        bevy::platform::collections::HashMap::default()
    };
    let frozen = camera_speed > OVERLAP_FREEZE_CAMERA_SPEED;

    // Frame-rate-independent approach factor (same time constant as the
    // reference's offset damping).
    let approach = (1.0 - (-dt / SMOOTHING_TIME_CONSTANT_SECS).exp()).clamp(0.0, 1.0);

    for (pick, _, mut screen_rect, mut overlap, mut mesh_tag, brief, visibility) in &mut tags {
        if *visibility == Visibility::Hidden {
            continue;
        }
        let target = if frozen {
            overlap.target
        } else {
            solved.get(&pick.agent()).copied().unwrap_or(Vec2::ZERO)
        };
        let current = if overlap.current.distance(target) <= OVERLAP_SNAP_PX {
            target
        } else {
            overlap.current.lerp(target, approach)
        };
        let next = NameTagOverlapOffset { target, current };
        if *overlap != next {
            *overlap = next;
        }

        // Viewport axes (+y down, logical) → billboard-local (+y up,
        // physical) for the shader; whole-pixel packing is the write guard.
        let packed = pack_mesh_tag(
            Vec2::new(current.x * scale_factor, -current.y * scale_factor),
            brief.alpha,
        );
        if mesh_tag.value != packed {
            mesh_tag.value = packed;
        }
        // The hit test sees the tag where it actually renders.
        if current != Vec2::ZERO
            && let Some(rect) = screen_rect.rect
        {
            let shifted = Rect {
                min: rect.min + current,
                max: rect.max + current,
            };
            let updated = NameTagScreenRect {
                rect: Some(shifted),
                ..*screen_rect
            };
            screen_rect.set_if_neq(updated);
        }
    }
}

/// Mirror each tag's per-instance [`MeshTag`] onto its [`NameTagPage`]
/// children (extra atlas pages), so a multi-page tag separates as one unit.
/// (`Visibility` needs no mirroring — pages inherit it.)
#[expect(
    clippy::type_complexity,
    reason = "the filter pair (marker + change gate) is clearer inline than behind an alias"
)]
pub(crate) fn sync_tag_pages(
    tags: Query<(&MeshTag, &Children), (With<NameTag>, Changed<MeshTag>)>,
    mut pages: Query<&mut MeshTag, (With<NameTagPage>, Without<NameTag>)>,
) {
    for (tag, children) in &tags {
        for child in children.iter() {
            if let Ok(mut page_tag) = pages.get_mut(child)
                && page_tag.value != tag.value
            {
                page_tag.value = tag.value;
            }
        }
    }
}

/// The opacity below which a tag is no pick target (`LLHUDNameTag::
/// lineSegmentIntersect` refuses a tag whose faded alpha is under `0.01`).
const MIN_PICKABLE_ALPHA: f32 = 0.01;

/// A cursor ray's hit on a name tag: the avatar it labels and where the hit
/// lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NameTagHit {
    /// The avatar the tag labels.
    pub agent: AgentKey,
    /// The hit, on the camera-facing plane through the avatar (Bevy world
    /// space).
    pub point: Vec3,
    /// How far along the ray the hit lies, metres.
    pub distance: f32,
}

/// Resolve which avatar's name tag (if any) a cursor ray strikes. The tag is a
/// pick target like the avatar's own body (`LLPipeline::
/// lineSegmentIntersectInWorld` tests every tag beside the world), and no
/// picking backend covers the custom tag meshes, so this is a stored-rect test
/// against `NameTagScreenRect`, which the world pick
/// (`sl_viewer_world_view::gpu_pick`) folds into every resolved pick.
///
/// Where the cursor falls inside a tag, the hit is placed where the reference
/// places it: on the plane through the labelled avatar facing the camera,
/// "so the camera does not focus on some seemingly random point several
/// meters in front of the nametag". The hit's distance is therefore the
/// avatar's, so the nearest tag wins where tags overlap, and a tag is behind
/// whatever stands in front of its avatar.
#[derive(Debug, bevy::ecs::system::SystemParam)]
pub struct NameTagHitTest<'w, 's> {
    /// Every live tag's pick identity, screen rect, visibility and opacity.
    tags: Query<
        'w,
        's,
        (
            &'static AvatarPickTarget,
            &'static NameTagScreenRect,
            &'static Visibility,
            Option<&'static NameTagBrief>,
        ),
        With<NameTag>,
    >,
}

impl NameTagHitTest<'_, '_> {
    /// The nearest tag containing `cursor` (logical px, window top-left
    /// origin), struck by `ray` (the world ray through the cursor) from a
    /// camera looking along `forward`, if any.
    #[must_use]
    pub fn hit(&self, cursor: Vec2, ray: Ray3d, forward: Dir3) -> Option<NameTagHit> {
        self.tags
            .iter()
            .filter(|(_, _, visibility, brief)| {
                **visibility != Visibility::Hidden
                    && brief.is_none_or(|brief| brief.alpha >= MIN_PICKABLE_ALPHA)
            })
            .filter(|(_, screen_rect, _, _)| {
                screen_rect.rect.is_some_and(|rect| rect.contains(cursor))
            })
            .filter_map(|(pick, screen_rect, _, _)| {
                let distance =
                    ray.intersect_plane(screen_rect.anchor, InfinitePlane3d { normal: forward })?;
                Some(NameTagHit {
                    agent: pick.agent(),
                    point: ray.get_point(distance),
                    distance,
                })
            })
            .min_by(|left, right| left.distance.total_cmp(&right.distance))
    }
}

/// The plugin wiring the world-space name-tag billboards: the embedded shader,
/// the `NameTagMaterial` pipeline, and the render chain that turns changed tag
/// content into placed meshes.
///
/// The chain covers object floating text ([`crate::hover_text`]) too — the two
/// share one renderer, and interleaving them is what keeps a settings change and
/// a content change reaching the same frame's meshes.
#[derive(Debug, Default)]
pub struct NameTagBillboardPlugin;

impl Plugin for NameTagBillboardPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(app, NAME_TAG_SHADER_HANDLE, "name_tag.wesl", |source, _| {
            Shader::from_wesl(source, "embedded://sl_viewer_world_objects/name_tag.wesl")
        });
        app.add_plugins(MaterialPlugin::<NameTagMaterial>::default())
            .init_resource::<NameTagMaterials>()
            .init_resource::<ChatBubbleMaterials>()
            .init_resource::<TagLayoutBudget>()
            // Materialise changed tag content as text spans, lay the spans out
            // through the shared text pipeline, rebuild changed tag meshes, then
            // place each tag over its avatar anchor (smoothed follow + distance
            // cutoff + preference gates). All before transform propagation so
            // page children inherit this frame's matrix; the layout step runs
            // after the global span-change detector and after camera updates
            // (its scale-factor source).
            .add_systems(
                PostUpdate,
                (
                    apply_name_tag_settings,
                    crate::hover_text::apply_hover_text_settings,
                    sync_tag_spans,
                    layout_tag_text
                        .after(bevy::text::detect_text_needs_rerender)
                        .after(bevy::camera::CameraUpdateSystems),
                    build_tag_meshes,
                    follow_tag_anchors,
                    assign_tag_lod,
                    solve_tag_overlap,
                    sync_tag_pages,
                )
                    .chain()
                    .before(TransformSystems::Propagate),
            );
    }
}

/// The render layers a tag entity — and an object's hover text — lives on: the
/// world-anchored UI's layer **only**, which the main camera draws while the UI
/// is shown and drops from a frame that leaves the UI out, as the reference
/// draws this text in its UI pass. Deliberately not derived from any avatar
/// subtree propagation — probe cameras (layers 4/5/6) and the HUD camera
/// (layer 1) must never see tags.
#[must_use]
pub const fn tag_render_layers() -> RenderLayers {
    sl_viewer_kit::probe_layers::world_ui_render_layers()
}

#[cfg(test)]
mod tests {
    use super::{
        ClusterSample, GlyphQuadInput, NEUTRAL_MESH_TAG, NameTag, NameTagLod,
        SETTING_SHOW_NAME_TAGS, SETTING_SHOW_OWN_NAME_TAG, TagContent, TagHeaderLines, TagLayout,
        TagLine, TagLineOverflow, TagLineSize, TagLineStyle, TagPageGeometry, TagSpanEllipsis,
        TagText, WorldTextOverlay, brief_alpha, build_tag_mesh_data, ellipsis_cut, ellipsized,
        empty_tag_mesh, header_band_bottom, pack_mesh_tag, shown_lines, sync_tag_spans,
        unpack_mesh_tag, viewport_size_changed, write_page_mesh,
    };
    use bevy::prelude::*;
    use bevy::text::TextLayoutInfo;
    use pretty_assertions::{assert_eq, assert_ne};

    /// Both of a tag's render bundles carry [`WorldTextOverlay`] — the marker the
    /// water-relative transparency ordering reads to keep a tag out of the pass that
    /// runs before the sea (`viewer-nametags-refracted-by-distant-water`). A marker
    /// that is not on the entity does exactly nothing, and nothing else in the tag's
    /// appearance would change if it went missing, so the wiring is pinned here.
    #[test]
    fn the_tag_render_bundles_carry_the_overlay_marker() {
        let mut world = World::new();
        let tag = world.spawn(super::name_tag_render_bundle(0.5)).id();
        assert!(
            world.entity(tag).contains::<WorldTextOverlay>(),
            "the tag entity (atlas page 0) is a text overlay",
        );
        let page = world
            .spawn(super::tag_page_render_bundle(
                Handle::default(),
                Handle::default(),
            ))
            .id();
        assert!(
            world.entity(page).contains::<WorldTextOverlay>(),
            "an extra atlas page is its own phase item, so it is a text overlay too",
        );
    }

    /// Two-line content: a small grey title over a white name line.
    fn two_line_content() -> TagContent {
        TagContent {
            lines: vec![
                TagLine {
                    text: "Tester Title".to_owned(),
                    size: TagLineSize::Small,
                    color: Color::srgb(0.9, 0.9, 0.9),
                    overflow: TagLineOverflow::Ellipsis,
                    style: TagLineStyle::Normal,
                },
                TagLine {
                    text: "Avatar Tester".to_owned(),
                    size: TagLineSize::Name,
                    color: Color::WHITE,
                    overflow: TagLineOverflow::Ellipsis,
                    style: TagLineStyle::Normal,
                },
            ],
            base_color: Color::WHITE,
            layout: TagLayout::Plain,
        }
    }

    /// The ordered span children of a tag root: `(text, font px, colour)`.
    fn span_rows(app: &mut App, root: Entity) -> Vec<(String, FontSize, Color)> {
        let world = app.world_mut();
        let children: Vec<Entity> = world
            .get::<Children>(root)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        children
            .into_iter()
            .filter_map(|child| {
                let span = world.get::<TextSpan>(child)?;
                let font = world.get::<TextFont>(child)?;
                let color = world.get::<TextColor>(child)?;
                Some((span.0.clone(), font.font_size, color.0))
            })
            .collect()
    }

    /// A minimal app running only the span sync.
    fn span_app() -> App {
        let mut app = App::new();
        app.add_systems(Update, sync_tag_spans);
        app
    }

    /// Lines materialise as ordered spans: newline separators on all but the
    /// last, the tier font sizes, and the line colours.
    #[test]
    fn spans_materialise_in_line_order() {
        let mut app = span_app();
        let root = app
            .world_mut()
            .spawn((TagText::default(), two_line_content()))
            .id();
        app.update();
        let rows = span_rows(&mut app, root);
        assert_eq!(
            rows,
            vec![
                (
                    "Tester Title\n".to_owned(),
                    FontSize::Px(13.0),
                    Color::srgb(0.9, 0.9, 0.9),
                ),
                ("Avatar Tester".to_owned(), FontSize::Px(16.0), Color::WHITE),
            ],
        );
    }

    /// A crowded screen keeps only a tag's last lines, and the lines that cut
    /// rather than wrap carry the ellipsis marker.
    #[test]
    fn lod_drops_the_top_lines_and_ellipsis_lines_are_marked() {
        let mut app = span_app();
        let lines: Vec<TagLine> = (0..7)
            .map(|index| TagLine {
                text: format!("line {index}"),
                size: TagLineSize::Small,
                color: Color::WHITE,
                overflow: if index == 6 {
                    TagLineOverflow::Ellipsis
                } else {
                    TagLineOverflow::Wrap
                },
                style: TagLineStyle::Normal,
            })
            .collect();
        let root = app
            .world_mut()
            .spawn((
                TagText::default(),
                TagContent {
                    lines,
                    base_color: Color::WHITE,
                    layout: TagLayout::Plain,
                },
                NameTagLod(2),
            ))
            .id();
        app.update();
        let texts: Vec<String> = span_rows(&mut app, root)
            .into_iter()
            .map(|(text, _, _)| text)
            .collect();
        assert_eq!(texts, vec!["line 4\n", "line 5\n", "line 6"]);
        let marked: Vec<bool> = app
            .world_mut()
            .get::<Children>(root)
            .map(|children| children.iter().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|child| app.world().get::<TagSpanEllipsis>(child).is_some())
            .collect();
        assert_eq!(marked, vec![false, false, true]);

        // Back to the whole tag when the crowd thins.
        if let Some(mut lod) = app.world_mut().get_mut::<NameTagLod>(root) {
            *lod = NameTagLod(0);
        }
        app.update();
        assert_eq!(span_rows(&mut app, root).len(), 7);
    }

    /// The coverage levels and the lines each keeps, as the reference's.
    #[test]
    fn coverage_levels_follow_the_reference() {
        assert_eq!(
            [0.0, 0.15, 0.16, 0.30, 0.31, 0.40, 0.41]
                .map(|coverage| NameTagLod::for_coverage(coverage).max_lines()),
            [11, 11, 5, 5, 3, 3, 0]
        );
    }

    /// A brief tag shows fully, fades over its last second, then is gone.
    #[test]
    fn a_brief_tag_fades_out_over_its_last_second() {
        assert_eq!(brief_alpha(0.0, 10.0), Some(1.0));
        assert_eq!(brief_alpha(9.0, 10.0), Some(1.0));
        assert_eq!(brief_alpha(9.5, 10.0), Some(0.5));
        assert_eq!(brief_alpha(10.0, 10.0), None);
    }

    /// Ten clusters of 10 px each, the first `on_first` on line 0 and the rest
    /// wrapped onto line 1, starting at byte `offset`.
    fn wrapped_samples(offset: usize, on_first: usize) -> Vec<ClusterSample> {
        (0..10)
            .map(|index| ClusterSample {
                line: usize::from(index >= on_first),
                start: offset.saturating_add(index),
                end: offset.saturating_add(index).saturating_add(1),
                advance: 10.0,
            })
            .collect()
    }

    /// A line that fits is left alone; one that wraps is cut at the first
    /// cluster past the width the ellipsis leaves.
    #[test]
    fn the_ellipsis_cut_leaves_room_for_the_dots() {
        let fits: Vec<ClusterSample> = wrapped_samples(5, 10);
        assert_eq!(ellipsis_cut(&fits, &(5..15), 100.0, 0.0), None);

        let wraps = wrapped_samples(5, 7);
        // 70 px of width: 7 clusters fit alone, 5 beside 20 px of dots.
        assert_eq!(ellipsis_cut(&wraps, &(5..15), 70.0, 0.0), Some(7));
        assert_eq!(ellipsis_cut(&wraps, &(5..15), 70.0, 20.0), Some(5));
        // Another line's clusters do not count.
        assert_eq!(ellipsis_cut(&wraps, &(20..30), 70.0, 0.0), None);
    }

    /// The cut text drops trailing whitespace and keeps the line break.
    #[test]
    fn ellipsized_keeps_the_line_break() {
        assert_eq!(ellipsized("A long title\n", 7), "A long...\n");
        assert_eq!(ellipsized("A long name", 6), "A long...");
    }

    /// A content change rewrites the existing span entities in place — no
    /// span churn while the line count is stable.
    #[test]
    fn content_change_updates_spans_in_place() {
        let mut app = span_app();
        let root = app
            .world_mut()
            .spawn((TagText::default(), two_line_content()))
            .id();
        app.update();
        let before: Vec<Entity> = app
            .world_mut()
            .get::<Children>(root)
            .map(|c| c.iter().collect())
            .unwrap_or_default();

        if let Some(mut content) = app.world_mut().get_mut::<TagContent>(root)
            && let Some(line) = content.lines.get_mut(1)
        {
            line.text = "Renamed Tester".to_owned();
        }
        app.update();
        let after: Vec<Entity> = app
            .world_mut()
            .get::<Children>(root)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        assert_eq!(before, after);
        let rows = span_rows(&mut app, root);
        assert_eq!(
            rows.into_iter()
                .map(|(text, _, _)| text)
                .collect::<Vec<_>>(),
            vec!["Tester Title\n".to_owned(), "Renamed Tester".to_owned()],
        );
    }

    /// A **colour-only** content change marks the tag's [`TextLayoutInfo`]
    /// changed, which is the one thing that makes `build_tag_meshes` re-pour the
    /// vertex colours the text is drawn with
    /// (`viewer-hover-text-colour-change-not-redrawn`: `llSetText` re-run with the
    /// same string in a new colour stayed the old colour until the string changed
    /// too). A frame that changes nothing must not mark it, or every tag would
    /// rebuild its mesh forever.
    #[test]
    fn a_colour_only_change_marks_the_layout_for_a_rebuild() {
        /// How many tags a `Changed<TextLayoutInfo>` observer saw this frame —
        /// the same filter `build_tag_meshes` is gated on.
        #[derive(Resource, Default)]
        struct Rebuilds(usize);

        let mut app = App::new();
        app.init_resource::<Rebuilds>();
        app.add_systems(
            Update,
            (
                sync_tag_spans,
                |mut rebuilds: ResMut<Rebuilds>, changed: Query<(), Changed<TextLayoutInfo>>| {
                    rebuilds.0 = changed.iter().count();
                },
            )
                .chain(),
        );
        let root = app
            .world_mut()
            .spawn((
                TagText::default(),
                two_line_content(),
                TextLayoutInfo::default(),
            ))
            .id();
        // First frame: everything is new, so the count says nothing yet.
        app.update();

        // A frame that changes nothing must leave the layout alone.
        app.update();
        assert_eq!(
            app.world().resource::<Rebuilds>().0,
            0,
            "an unchanged tag must not ask for a mesh rebuild",
        );

        // Recolour one line, leaving every string, size and line count alone.
        if let Some(mut content) = app.world_mut().get_mut::<TagContent>(root)
            && let Some(line) = content.lines.get_mut(1)
        {
            line.color = Color::srgb(1.0, 0.0, 0.0);
        }
        app.update();
        assert_eq!(
            app.world().resource::<Rebuilds>().0,
            1,
            "a recoloured line must mark the tag's layout for a mesh rebuild",
        );
        assert_eq!(
            span_rows(&mut app, root)
                .into_iter()
                .map(|(_, _, color)| color)
                .collect::<Vec<_>>(),
            vec![Color::srgb(0.9, 0.9, 0.9), Color::srgb(1.0, 0.0, 0.0)],
        );

        // …and settle again: the rebuild is one-shot, not a treadmill.
        app.update();
        assert_eq!(
            app.world().resource::<Rebuilds>().0,
            0,
            "the recolour rebuild must not repeat every frame",
        );
    }

    /// Shrinking the line count despawns the excess spans (and the remaining
    /// line loses its newline separator).
    #[test]
    fn shrinking_content_despawns_excess_spans() {
        let mut app = span_app();
        let root = app
            .world_mut()
            .spawn((TagText::default(), two_line_content()))
            .id();
        app.update();

        if let Some(mut content) = app.world_mut().get_mut::<TagContent>(root) {
            content.lines.truncate(1);
        }
        app.update();
        let rows = span_rows(&mut app, root);
        assert_eq!(
            rows,
            vec![(
                "Tester Title".to_owned(),
                FontSize::Px(13.0),
                Color::srgb(0.9, 0.9, 0.9),
            )],
        );
    }

    /// Zero offset at full opacity packs to the neutral tag and round-trips.
    #[test]
    fn neutral_offset_round_trips() {
        assert_eq!(pack_mesh_tag(Vec2::ZERO, 1.0), NEUTRAL_MESH_TAG);
        assert_eq!(unpack_mesh_tag(NEUTRAL_MESH_TAG), (Vec2::ZERO, 255));
    }

    /// Positive and negative offsets survive the biased 12-bit round trip,
    /// beside any opacity.
    #[test]
    fn signed_offsets_round_trip() {
        for (offset, alpha, byte) in [
            (Vec2::new(12.0, -34.0), 1.0, 255),
            (Vec2::new(-1.0, 1.0), 0.0, 0),
            (Vec2::new(500.0, -500.0), 0.5, 128),
            (Vec2::new(-2048.0, 2047.0), 1.0, 255),
        ] {
            assert_eq!(
                unpack_mesh_tag(pack_mesh_tag(offset, alpha)),
                (offset, byte)
            );
        }
    }

    /// Components round to whole pixels before packing.
    #[test]
    fn offsets_round_to_whole_pixels() {
        assert_eq!(
            unpack_mesh_tag(pack_mesh_tag(Vec2::new(1.4, -1.6), 1.0)).0,
            Vec2::new(1.0, -2.0),
        );
    }

    /// Out-of-range and non-finite components clamp instead of wrapping into
    /// the neighbouring field.
    #[test]
    fn extreme_offsets_clamp() {
        let packed = pack_mesh_tag(Vec2::new(1.0e9, -1.0e9), 2.0);
        assert_eq!(unpack_mesh_tag(packed), (Vec2::new(2047.0, -2048.0), 255));
        let nan = pack_mesh_tag(Vec2::new(f32::NAN, f32::NAN), f32::NAN);
        assert_eq!(unpack_mesh_tag(nan), (Vec2::ZERO, 255));
    }

    /// One glyph centred at (10, 20), 4×6 px, on page 0.
    fn one_glyph() -> GlyphQuadInput {
        GlyphQuadInput {
            center: Vec2::new(10.0, 20.0),
            size: Vec2::new(4.0, 6.0),
            uv_min: Vec2::new(0.25, 0.5),
            uv_max: Vec2::new(0.5, 0.75),
            page: 0,
            color: LinearRgba::new(1.0, 0.0, 0.0, 1.0),
            header: false,
        }
    }

    /// A single glyph yields one page holding bubble + shadow + glyph quads in
    /// painter's order, and the bubble is the glyph box plus the reference
    /// padding.
    #[test]
    fn mesh_data_orders_bubble_shadow_glyph() {
        let data = build_tag_mesh_data(&[one_glyph()], 0.5, 1.0, 0.5, 0.0, true);
        assert_eq!(data.pages.len(), 1);
        let page = data.pages.first().cloned().unwrap_or_default();
        // Three quads: 12 vertices, 18 indices.
        assert_eq!(page.positions.len(), 12);
        assert_eq!(page.indices.len(), 18);
        // Bubble quad first: UV0 carries the negative-half-extent sentinel.
        assert!(page.uvs0.first().is_some_and(|uv| uv[0] < 0.0));
        // Shadow quad second: black, glyph alpha.
        assert_eq!(page.colors.get(4), Some(&[0.0, 0.0, 0.0, 1.0]));
        // Glyph quad last: the line colour.
        assert_eq!(page.colors.get(8), Some(&[1.0, 0.0, 0.0, 1.0]));
        // Bubble size = glyph box (4×6) + padding (16×12).
        assert_eq!(data.bubble_size, Vec2::new(20.0, 18.0));
        // The glyph's bounding box centres on the bubble centre — which, with
        // zero lift, is half the bubble height (9 px) above the anchor
        // (bottom-anchored mesh).
        let glyph_center: Vec2 = page
            .positions
            .iter()
            .skip(8)
            .map(|p| Vec2::new(p[0], p[1]))
            .sum::<Vec2>()
            / 4.0;
        assert_eq!(glyph_center * 1024.0, Vec2::new(0.0, 9.0));
        // Every vertex bakes the camera-pull radius into z.
        assert!(
            page.positions
                .iter()
                .all(|p| (p[2] - 0.5).abs() < f32::EPSILON)
        );
    }

    /// A chat bubble's header glyphs sit on a light band of their own and cast
    /// no shadow, the body's glyphs do, and every vertex carries the bubble's
    /// frame for the shader's on-screen clamp.
    #[test]
    fn a_bubble_header_gets_a_band_and_no_shadow() {
        let header = GlyphQuadInput {
            header: true,
            ..one_glyph()
        };
        let body = GlyphQuadInput {
            center: Vec2::new(10.0, 40.0),
            ..one_glyph()
        };
        let glyphs = [header.clone(), body.clone()];
        let data = build_tag_mesh_data(&glyphs, 0.5, 1.0, 0.5, 2.0, true);
        let page = data.pages.first().cloned().unwrap_or_default();
        // Bubble, band, header glyph, body shadow, body glyph: five quads.
        assert_eq!(page.positions.len(), 20);
        // The band is the second quad, white at the bubble's opacity.
        assert_eq!(page.colors.get(4), Some(&[1.0, 1.0, 1.0, 0.5]));
        // Exactly one shadow (black, opaque): the body glyph's.
        let shadows = page
            .colors
            .iter()
            .step_by(4)
            .filter(|color| color.map(f32::to_bits) == [0.0_f32, 0.0, 0.0, 1.0].map(f32::to_bits))
            .count();
        assert_eq!(shadows, 1);
        let frame = [data.bubble_size.x * 0.5, 2.0 + data.bubble_size.y];
        assert_eq!(page.frame.map(f32::to_bits), frame.map(f32::to_bits));
        // The band ends midway between the header's bottom and the body's top.
        assert_eq!(header_band_bottom(&glyphs, 99.0), Some(30.0));
        assert_eq!(header_band_bottom(&[header], 99.0), Some(99.0));
        assert_eq!(header_band_bottom(&[body], 99.0), None);
    }

    /// A bubble keeps its whole header and the newest of what was said when
    /// the level of detail cuts lines; a plain tag keeps its last lines.
    #[test]
    fn a_bubble_drops_its_oldest_chat_lines_not_its_header() {
        let line = |text: &str| TagLine {
            text: text.to_owned(),
            size: TagLineSize::Name,
            color: Color::WHITE,
            overflow: TagLineOverflow::Wrap,
            style: TagLineStyle::Normal,
        };
        let mut content = TagContent {
            lines: vec![
                line("title"),
                line("name"),
                line("one"),
                line("two"),
                line("three"),
            ],
            base_color: Color::WHITE,
            layout: TagLayout::ChatBubble { header_lines: 2 },
        };
        let texts = |(lines, header): (Vec<&TagLine>, usize)| {
            (
                lines
                    .into_iter()
                    .map(|line| line.text.clone())
                    .collect::<Vec<_>>(),
                header,
            )
        };
        assert_eq!(
            texts(shown_lines(&content, 2)),
            (
                vec![
                    "title".to_owned(),
                    "name".to_owned(),
                    "two".to_owned(),
                    "three".to_owned()
                ],
                2
            )
        );
        assert_eq!(texts(shown_lines(&content, 0)), (Vec::new(), 0));
        content.layout = TagLayout::Plain;
        assert_eq!(
            texts(shown_lines(&content, 2)),
            (vec!["two".to_owned(), "three".to_owned()], 0)
        );
    }

    /// A bubble's spans are left-aligned, carry each line's face, and the root
    /// records how many of its lines are the header.
    #[test]
    fn bubble_spans_are_left_aligned_and_styled() {
        let mut app = span_app();
        let mut content = two_line_content();
        content.layout = TagLayout::ChatBubble { header_lines: 1 };
        if let Some(last) = content.lines.last_mut() {
            last.style = TagLineStyle::Italic;
        }
        let root = app.world_mut().spawn((TagText::default(), content)).id();
        app.update();
        let world = app.world_mut();
        assert_eq!(
            world.get::<TextLayout>(root).map(|layout| layout.justify),
            Some(Justify::Left)
        );
        assert_eq!(
            world.get::<TagHeaderLines>(root).map(|header| header.0),
            Some(Some(1))
        );
        let styles: Vec<bevy::text::FontStyle> = world
            .get::<Children>(root)
            .map(|children| children.iter().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|child| world.get::<TextFont>(child).map(|font| font.style))
            .collect();
        assert_eq!(
            styles,
            vec![bevy::text::FontStyle::Normal, bevy::text::FontStyle::Italic]
        );
    }

    /// The drop shadow sits one logical pixel down-right of its glyph, scaled
    /// to physical pixels.
    #[test]
    fn shadow_offset_scales_with_scale_factor() {
        let data = build_tag_mesh_data(&[one_glyph()], 0.0, 2.0, 0.5, 0.0, true);
        let page = data.pages.first().cloned().unwrap_or_default();
        let shadow_center: Vec2 = page
            .positions
            .iter()
            .skip(4)
            .take(4)
            .map(|p| Vec2::new(p[0], p[1]))
            .sum::<Vec2>()
            / 4.0;
        // Tag-local units are px / 1024. At scale factor 2 the bubble is the
        // 4×6 glyph box + (32, 24) padding → half height 15 px, which is the
        // bubble-centred glyph position; the shadow offsets (1, -1) px × 2
        // from there.
        assert_eq!(shadow_center * 1024.0, Vec2::new(2.0, 13.0));
    }

    /// Glyphs on a second atlas page land in a second page mesh (shadow +
    /// glyph, no bubble) pulled a step closer to the camera.
    #[test]
    fn second_atlas_page_gets_own_geometry() {
        let mut emoji = one_glyph();
        emoji.page = 1;
        emoji.center = Vec2::new(20.0, 20.0);
        emoji.color = LinearRgba::WHITE;
        let data = build_tag_mesh_data(&[one_glyph(), emoji], 0.5, 1.0, 0.5, 0.0, true);
        assert_eq!(data.pages.len(), 2);
        let page1 = data.pages.get(1).cloned().unwrap_or_default();
        // Shadow + glyph only: 8 vertices.
        assert_eq!(page1.positions.len(), 8);
        // Page 1 pulls a millimetre closer than page 0.
        assert!(
            page1
                .positions
                .iter()
                .all(|p| (p[2] - 0.501).abs() < 1.0e-6)
        );
    }

    /// A minimal placement app: the follow system plus a write counter.
    fn placement_app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>();
        app.init_resource::<TagWrites>();
        app.add_systems(
            Update,
            (super::follow_tag_anchors, count_tag_writes).chain(),
        );
        // A fake computed camera, the `ui_test` harness idiom: identity pose
        // looking down -Z with a symmetric orthographic clip sized to the
        // window.
        app.world_mut().spawn((
            sl_viewer_world_api::ViewerCamera,
            Camera {
                computed: bevy::camera::ComputedCameraValues {
                    clip_from_view: bevy::math::proj::orthographic(
                        -640.0, 640.0, -360.0, 360.0, 0.1, 100.0,
                    ),
                    target_info: Some(bevy::camera::RenderTargetInfo {
                        physical_size: UVec2::new(1280, 720),
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
            GlobalTransform::IDENTITY,
        ));
        app
    }

    /// How many tag `Transform`s were written (change-detected) this frame.
    #[derive(Resource, Default)]
    struct TagWrites(usize);

    /// Record how many tags' `Transform` changed this frame (an `Added`
    /// counts, which is exactly right: the first placement is a write).
    fn count_tag_writes(
        mut writes: ResMut<TagWrites>,
        changed: Query<(), (Changed<Transform>, With<NameTag>)>,
    ) {
        writes.0 = changed.iter().count();
    }

    /// Spawn an anchor + tag pair; returns the tag entity.
    fn spawn_tag(app: &mut App, anchor_at: Vec3, agent: sl_client_bevy::AgentKey) -> Entity {
        let anchor = app
            .world_mut()
            .spawn((
                sl_viewer_world_api::AvatarAnchor,
                Transform::from_translation(anchor_at),
            ))
            .id();
        app.world_mut()
            .spawn((
                super::name_tag_render_bundle(0.5),
                NameTag {
                    anchor,
                    tag_height: 0.3,
                    head: None,
                    head_clearance: 0.0,
                },
                sl_viewer_world_api::AvatarPickTarget::new(agent),
            ))
            .id()
    }

    /// Headless end-to-end check of the placement: an in-range anchor gets its
    /// tag placed at anchor + tag height and made visible — and a second frame
    /// with nothing moved writes **nothing** (the inequality guards), which is
    /// what keeps stationary scenes free of per-frame tag work.
    #[test]
    fn placement_follows_anchor_and_idles_when_stationary() {
        let mut app = placement_app();
        let agent: sl_client_bevy::AgentKey = sl_client_bevy::Uuid::from_u128(3).into();
        let tag = spawn_tag(&mut app, Vec3::new(5.0, 0.0, -10.0), agent);

        app.update();
        assert_eq!(
            app.world().get::<Transform>(tag).map(|t| t.translation),
            Some(Vec3::new(5.0, 0.3, -10.0))
        );
        assert_eq!(
            app.world().get::<Visibility>(tag).copied(),
            Some(Visibility::Inherited)
        );
        // The projected screen rect exists and sits above the projection point.
        let rect = app
            .world()
            .get::<super::NameTagScreenRect>(tag)
            .and_then(|r| r.rect);
        assert!(rect.is_some());
        assert_eq!(app.world().resource::<TagWrites>().0, 1);

        // Nothing moved: the guarded writes must all skip.
        app.update();
        assert_eq!(app.world().resource::<TagWrites>().0, 0);
    }

    /// The tag of an avatar the viewer does not draw — its anchor hidden, as
    /// a derender leaves it — hides with it and stops being a hit target,
    /// and shows again once the avatar does.
    #[test]
    fn placement_hides_the_tag_of_an_avatar_not_drawn() -> Result<(), &'static str> {
        let mut app = placement_app();
        let agent: sl_client_bevy::AgentKey = sl_client_bevy::Uuid::from_u128(5).into();
        let tag = spawn_tag(&mut app, Vec3::new(5.0, 0.0, -10.0), agent);
        app.update();
        let anchor = app
            .world()
            .get::<NameTag>(tag)
            .map(|tag| tag.anchor)
            .ok_or("the tag names its anchor")?;
        app.world_mut()
            .entity_mut(anchor)
            .insert(Visibility::Hidden);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(tag).copied(),
            Some(Visibility::Hidden)
        );
        assert_eq!(
            app.world()
                .get::<super::NameTagScreenRect>(tag)
                .and_then(|rect| rect.rect),
            None,
            "a hidden avatar's tag is no hit target"
        );
        app.world_mut()
            .entity_mut(anchor)
            .insert(Visibility::Inherited);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(tag).copied(),
            Some(Visibility::Inherited)
        );
        Ok(())
    }

    /// What [`take_tag_hit`] found at the cursor of [`TagProbe`].
    #[derive(Resource, Default)]
    struct TagProbe {
        /// The cursor to test, logical px.
        cursor: Vec2,
        /// The hit, once the system ran.
        hit: Option<super::NameTagHit>,
    }

    /// Run the tag hit test the way the world pick does: the ray through the
    /// probe's cursor, the camera's forward as the plane normal.
    ///
    /// The ray is built by hand for [`placement_app`]'s camera (identity pose,
    /// one world unit per pixel, centred on 640 x 360): its orthographic matrix
    /// is not Bevy's reverse-Z one, so `viewport_to_world` would start the ray
    /// at the far plane and aim it back at the camera.
    fn take_tag_hit(
        tags: super::NameTagHitTest,
        cameras: Query<&GlobalTransform, With<sl_viewer_world_api::ViewerCamera>>,
        mut probe: ResMut<TagProbe>,
    ) {
        let Ok(transform) = cameras.single() else {
            return;
        };
        let cursor = probe.cursor;
        let ray = Ray3d::new(
            Vec3::new(cursor.x - 640.0, 360.0 - cursor.y, 0.0),
            transform.forward(),
        );
        probe.hit = tags.hit(cursor, ray, transform.forward());
    }

    /// A click on a tag is a click on the avatar it labels, where the
    /// reference puts it: on the camera-facing plane through the avatar, so the
    /// nearer of two overlapping tags wins by its avatar's distance. A tag that
    /// is not drawn is no target, and a cursor beside every tag hits none.
    #[test]
    fn a_tag_hit_lands_on_its_avatars_plane_and_the_nearest_wins() -> Result<(), &'static str> {
        let mut app = placement_app();
        app.init_resource::<TagProbe>();
        app.add_systems(Update, take_tag_hit.after(super::follow_tag_anchors));
        let far: sl_client_bevy::AgentKey = sl_client_bevy::Uuid::from_u128(6).into();
        let near: sl_client_bevy::AgentKey = sl_client_bevy::Uuid::from_u128(7).into();
        let far_tag = spawn_tag(&mut app, Vec3::new(0.0, 0.0, -10.0), far);
        let near_tag = spawn_tag(&mut app, Vec3::new(1.0, 0.0, -5.0), near);
        // A tag's bubble size comes from its text layout, which this app does
        // not run: give both a 100 x 20 px bubble, so they overlap on screen.
        for tag in [far_tag, near_tag] {
            app.world_mut()
                .entity_mut(tag)
                .insert(super::NameTagPixelSize(Vec2::new(100.0, 20.0)));
        }
        // The orthographic fixture camera puts the far tag's bubble at x
        // 590..690, y 314.7..334.7 and the near one's 1 px to the right.
        app.world_mut().resource_mut::<TagProbe>().cursor = Vec2::new(640.0, 325.0);
        app.update();
        let hit = app
            .world()
            .resource::<TagProbe>()
            .hit
            .ok_or("the cursor is inside both tags")?;
        assert_eq!(hit.agent, near, "the nearer avatar's tag wins");
        assert!(
            (hit.point.z - -5.0).abs() < 1e-4,
            "the hit lies on the near avatar's plane, not on its tag: {:?}",
            hit.point
        );
        // The ray starts at the camera plane, 5 m in front of the near avatar.
        assert!(
            (hit.distance - 5.0).abs() < 1e-4,
            "the distance is the ray's to that plane: {hit:?}"
        );

        // The near avatar stops being drawn: its tag goes, and the far one is
        // what the cursor is over.
        let anchor = app
            .world()
            .get::<NameTag>(near_tag)
            .map(|tag| tag.anchor)
            .ok_or("the tag names its anchor")?;
        app.world_mut()
            .entity_mut(anchor)
            .insert(Visibility::Hidden);
        app.update();
        let hit = app
            .world()
            .resource::<TagProbe>()
            .hit
            .ok_or("the far tag is still under the cursor")?;
        assert_eq!(hit.agent, far);
        assert!((hit.point.z - -10.0).abs() < 1e-4, "{:?}", hit.point);

        // Beside every tag: no hit.
        app.world_mut().resource_mut::<TagProbe>().cursor = Vec2::new(100.0, 100.0);
        app.update();
        assert_eq!(app.world().resource::<TagProbe>().hit, None);
        Ok(())
    }

    /// A tag the brief mode has faded out is no pick target, as the reference
    /// refuses a tag whose alpha is under `0.01`.
    #[test]
    fn a_faded_tag_is_no_target() {
        let mut app = placement_app();
        app.init_resource::<TagProbe>();
        app.add_systems(Update, take_tag_hit.after(super::follow_tag_anchors));
        let agent: sl_client_bevy::AgentKey = sl_client_bevy::Uuid::from_u128(8).into();
        let tag = spawn_tag(&mut app, Vec3::new(0.0, 0.0, -10.0), agent);
        app.world_mut()
            .entity_mut(tag)
            .insert(super::NameTagPixelSize(Vec2::new(100.0, 20.0)));
        app.world_mut().resource_mut::<TagProbe>().cursor = Vec2::new(640.0, 325.0);
        app.update();
        assert_eq!(
            app.world().resource::<TagProbe>().hit.map(|hit| hit.agent),
            Some(agent)
        );
        // Fade it out after placement, as the brief mode's last frame does.
        app.add_systems(
            Update,
            (|mut briefs: Query<&mut super::NameTagBrief>| {
                for mut brief in &mut briefs {
                    brief.alpha = 0.005;
                }
            })
            .after(super::follow_tag_anchors)
            .before(take_tag_hit),
        );
        app.update();
        assert_eq!(app.world().resource::<TagProbe>().hit, None);
    }

    /// A tag past the fade cutoff (fade start + range, default 25 m) hides.
    #[test]
    fn placement_hides_beyond_fade_cutoff() {
        let mut app = placement_app();
        let agent: sl_client_bevy::AgentKey = sl_client_bevy::Uuid::from_u128(4).into();
        let tag = spawn_tag(&mut app, Vec3::new(0.0, 0.0, -40.0), agent);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(tag).copied(),
            Some(Visibility::Hidden)
        );
    }

    /// The preferences gates hide tags: the master toggle hides every tag, the
    /// own-tag toggle hides only the logged-in avatar's.
    #[test]
    fn preference_toggles_gate_tags() {
        use sl_client_bevy::{SlIdentity, Uuid};
        use sl_settings::{Scope, SettingValue, SettingsStore};
        use sl_viewer_settings::ViewerSettings;

        let own: sl_client_bevy::AgentKey = Uuid::from_u128(7).into();
        let other: sl_client_bevy::AgentKey = Uuid::from_u128(9).into();
        let mut store = SettingsStore::new();
        store
            .register(SETTING_SHOW_NAME_TAGS, SettingValue::Bool(true), "tags")
            .ok();
        store
            .register(SETTING_SHOW_OWN_NAME_TAG, SettingValue::Bool(true), "own")
            .ok();

        let mut app = placement_app();
        app.insert_resource(ViewerSettings::from_store_for_test(store));
        app.insert_resource(SlIdentity {
            agent_id: Some(own),
            ..default()
        });
        let own_tag = spawn_tag(&mut app, Vec3::new(0.0, 0.0, -5.0), own);
        let other_tag = spawn_tag(&mut app, Vec3::new(2.0, 0.0, -5.0), other);

        app.update();
        assert_eq!(
            app.world().get::<Visibility>(own_tag).copied(),
            Some(Visibility::Inherited)
        );

        // Own-tag toggle off: only the own tag hides.
        if let Some(settings) = app.world_mut().get_resource_mut::<ViewerSettings>() {
            settings.into_inner().set(
                Scope::Global,
                SETTING_SHOW_OWN_NAME_TAG,
                SettingValue::Bool(false),
            );
        }
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(own_tag).copied(),
            Some(Visibility::Hidden)
        );
        assert_eq!(
            app.world().get::<Visibility>(other_tag).copied(),
            Some(Visibility::Inherited)
        );

        // Master toggle off: every tag hides.
        if let Some(settings) = app.world_mut().get_resource_mut::<ViewerSettings>() {
            settings.into_inner().set(
                Scope::Global,
                SETTING_SHOW_NAME_TAGS,
                SettingValue::Bool(false),
            );
        }
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(other_tag).copied(),
            Some(Visibility::Hidden)
        );
    }

    /// Two overlapping tag rects separate; the result is deterministic and
    /// the final (offset) rects no longer intersect.
    #[test]
    fn overlap_solver_separates_overlapping_rects() {
        let a = Rect::new(0.0, 0.0, 100.0, 40.0);
        let b = Rect::new(10.0, 10.0, 110.0, 50.0);
        let offsets = super::solve_overlap_offsets(&[(a, 100.0), (b, 100.0)]);
        let (off_a, off_b) = (
            offsets.first().copied().unwrap_or_default(),
            offsets.get(1).copied().unwrap_or_default(),
        );
        assert_ne!((off_a, off_b), (Vec2::ZERO, Vec2::ZERO));
        let moved_a = Rect {
            min: a.min + off_a,
            max: a.max + off_a,
        };
        let moved_b = Rect {
            min: b.min + off_b,
            max: b.max + off_b,
        };
        // The spring converges geometrically (like the reference's), so the
        // residual penetration after ten iterations is sub-pixel, not zero.
        let residual = moved_a.intersect(moved_b);
        assert!(residual.is_empty() || residual.size().min_element() < 0.5);
        // Deterministic: solving again gives the same offsets.
        assert_eq!(
            super::solve_overlap_offsets(&[(a, 100.0), (b, 100.0)]),
            offsets
        );
    }

    /// Disjoint rects stay exactly where they are.
    #[test]
    fn overlap_solver_leaves_disjoint_rects_alone() {
        let a = Rect::new(0.0, 0.0, 100.0, 40.0);
        let b = Rect::new(200.0, 0.0, 300.0, 40.0);
        assert_eq!(
            super::solve_overlap_offsets(&[(a, 100.0), (b, 100.0)]),
            vec![Vec2::ZERO, Vec2::ZERO],
        );
    }

    /// The per-tag displacement bound holds even when full separation would
    /// need more room (the user's no-drift constraint).
    #[test]
    fn overlap_solver_respects_displacement_bound() {
        let a = Rect::new(0.0, 0.0, 100.0, 40.0);
        let b = Rect::new(1.0, 1.0, 101.0, 41.0);
        let offsets = super::solve_overlap_offsets(&[(a, 5.0), (b, 5.0)]);
        assert!(offsets.iter().all(|off| off.length() <= 5.0 + 1.0e-3));
    }

    /// No glyphs → one empty page and a zero footprint (no floating bubble).
    #[test]
    fn empty_content_builds_empty_mesh() {
        let data = build_tag_mesh_data(&[], 0.5, 1.0, 0.5, 0.0, true);
        assert_eq!(data.pages.len(), 1);
        assert_eq!(data.pages.first().map(|p| p.positions.len()), Some(0));
        assert_eq!(data.bubble_size, Vec2::ZERO);
    }

    /// Writing an empty page yields a zero-vertex mesh — exactly the input
    /// `build_tag_meshes` must NOT hand the GPU mesh allocator (it cannot
    /// allocate an empty vertex buffer but still tries to copy into it, flooding
    /// the log with `slab_allocator` use-after-free errors, viewer-r26). The
    /// system guards on `page.positions.is_empty()`; this pins the hazard the
    /// guard exists for, alongside `empty_content_builds_empty_mesh` which shows
    /// an unresolved tag produces exactly this empty page.
    #[test]
    fn empty_page_writes_a_zero_vertex_mesh() {
        let mut mesh = empty_tag_mesh();
        write_page_mesh(&mut mesh, TagPageGeometry::default());
        assert_eq!(mesh.count_vertices(), 0);
    }

    /// The viewport gate reports *changed*, not *unchanged* — the stock
    /// `update_text2d_layout` has this comparison inverted, so a verbatim port
    /// would tell `needs_rerender` "resized" on every steady-state frame and
    /// "unchanged" on the one frame the window actually resized.
    #[test]
    fn viewport_gate_reports_change_not_sameness() {
        let mut last = Vec2::new(1600.0, 900.0);
        assert!(!viewport_size_changed(&mut last, Vec2::new(1600.0, 900.0)));
        assert!(viewport_size_changed(&mut last, Vec2::new(1280.0, 900.0)));
        // The new size is remembered: the frame after a resize is steady again.
        assert!(!viewport_size_changed(&mut last, Vec2::new(1280.0, 900.0)));
    }
}
