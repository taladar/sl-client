//! The trailing truncation ellipsis: one marker, and one rule for revealing it.
//!
//! Three surfaces clip a value to a box and mark the cut with a trailing `…` —
//! the tab strip's labels, the table's cells and the inventory's rows. Each used
//! to carry its own copy of the same component-and-system pair, and the copies
//! had already drifted (the marker's leading gap was 1 px in one and 2 px in the
//! other two, and one of the three spelled its overflow test as a free
//! function). This module is the single copy: [`spawn_ellipsis_marker`] makes
//! the marker, [`RevealEllipsis`] names it from the node whose overflow decides,
//! and [`apply_reveal_ellipsis`] — registered once, by
//! [`crate::ui::ViewerUiPlugin`] — shows and hides it.
//!
//! # Why the marker's own width is added back
//!
//! The marker is a **sibling** of the clip container rather than a child of it,
//! and it does not shrink, so showing it takes its width away from the clip.
//! Measuring the value's natural width against the *shrunk* clip therefore asks
//! a different question depending on the answer it gave last frame, and the
//! state latches: any value whose natural width falls between
//! `available - marker` and `available` reads as truncated forever once anything
//! first showed the marker — a column narrowed and widened again, or a
//! virtualized row rebinding onto a longer value — and is then drawn clipped
//! although it would have fitted whole (`viewer-audit-ellipsis-reveal-latch`).
//!
//! [`ellipsis_wanted`] measures against the width the value would have **with
//! the marker hidden**: the clip's laid-out width plus whatever the marker
//! occupies right now. That is the same number in both states, so the predicate
//! has no memory of its own answer.
//!
//! It is also why the marker's leading gap is `padding` and not the `margin` the
//! three copies used: padding is inside the border box that layout reports as
//! the node's `size`. As a [`LogicalPadding`] it mirrors under a right-to-left
//! locale as well, which the physical `margin: left` never did.
//!
//! # "Whatever the marker occupies" is what the clip gave up
//!
//! Not the marker's own width. The container the two sit in may put a
//! `column_gap` between them — a table cell does, and so does an inventory row
//! — and showing the marker then costs the clip the marker **and** the gap.
//! Counting the marker alone leaves a band as wide as the gap in which the
//! value fits while the marker is hidden and overflows while it is shown — the
//! latch above, back again, only narrower: whichever state such a value is
//! first drawn in, it keeps. [`marker_occupies`] therefore reads the span the clip and the marker cover
//! together, less the clip: the room the clip would get back were the marker
//! hidden, gap, padding and all, on whichever side the direction puts it.
//!
//! # The two layouts round apart
//!
//! At a fractional UI scale the shown and the hidden layout round their edges
//! separately, so the room read with the marker shown can come out a physical
//! pixel wider than the room the hidden layout actually gives. A value whose
//! natural width falls in that pixel then asks for the marker while it is
//! hidden and lets it go while it is shown — every frame, for good (the radar's
//! name cell, right to left at scale 1.25). A shown marker therefore stays
//! until the value fits by more than `ROUNDING_SLACK`: a band one pixel wide
//! that keeps whichever state it is in, which is no visible difference and is
//! a resting state.
//!
//! # A centred value overflows on both sides
//!
//! The value's natural width is read from the clip's children as well as from
//! its `content_size`. Layout's content size counts only what overflows past the
//! box's end edge, and a value the column centres (or end-aligns) spills past
//! the start edge too once the clip is narrower than it. With the marker shown
//! and the clip squeezed to nothing, a 23 px value centred in a 0 px clip then
//! reads as 12 px wide, fits the room the marker would give back, and the marker
//! hides — only for the value to overflow the restored clip and bring it back,
//! every frame (the media whitelist's 22 px mark column at a large font).

use bevy::prelude::*;

use crate::i18n::LocaleEllipsisMarker;
use crate::skin::text_role;
use crate::ui::{LogicalPadding, LogicalRect};
use crate::ui_font::UiFont;

/// The gap between the last visible glyph and the `…`, in logical pixels, on the
/// marker's leading side.
const ELLIPSIS_GAP: f32 = 2.0;

/// How far a value may overflow its box before the overflow is worth an
/// ellipsis, in physical pixels.
///
/// Text measurement and flexbox rounding disagree in the last fraction of a
/// pixel, and half a pixel of clipped tail is not visible; without a tolerance a
/// settled label can toggle the marker forever on that disagreement, since
/// toggling it is itself a layout write.
const OVERFLOW_TOLERANCE: f32 = 0.5;

/// How much wider, in physical pixels, the room a shown marker would give back
/// may read than the room the hidden layout really gives: one pixel of
/// rounding, at each of the two layouts' edges together. See the [module
/// documentation](self).
const ROUNDING_SLACK: f32 = 1.0;

/// On the node whose overflow decides — a clip container, or a label that clips
/// itself — naming the `…` marker [`apply_reveal_ellipsis`] reveals while the
/// value inside it does not fit.
///
/// The marker is **not** this node's child (it would be clipped away with the
/// text it marks); it is a sibling, spawned by [`spawn_ellipsis_marker`] into the
/// same row as the clip.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealEllipsis {
    /// The `…` node to show while this node's content overflows it.
    pub marker: Entity,
}

/// Whether the trailing `…` belongs on a value `natural` physical pixels wide,
/// laid out in a box `laid_out` physical pixels wide, with `marker` physical
/// pixels currently taken by the marker beside it — zero while it is hidden.
///
/// `laid_out + marker` is the space the value would have *without* the marker,
/// which is the question that has an answer independent of the last one; see the
/// [module documentation](self) for the latch that measuring against `laid_out`
/// alone produces. With the marker shown that space is read less
/// `ROUNDING_SLACK`, for the pixel the two layouts can round apart.
#[must_use]
pub fn ellipsis_wanted(natural: f32, laid_out: f32, marker: f32) -> bool {
    let slack = if marker > 0.0 { ROUNDING_SLACK } else { 0.0 };
    natural > laid_out + marker - slack + OVERFLOW_TOLERANCE
}

/// The width a shown marker takes from the clip beside it, in physical pixels:
/// the inline span the clip and the marker cover together, less the clip's own
/// width. Each is `(centre, width)` along the inline axis.
///
/// That is the marker's border box plus any gap its container puts between the
/// two, on either side — so it is the room the clip gets back when the marker
/// hides, which is what [`ellipsis_wanted`] needs. See the [module
/// documentation](self).
#[must_use]
pub fn marker_occupies(clip: (f32, f32), marker: (f32, f32)) -> f32 {
    let ((clip_centre, clip_width), (marker_centre, marker_width)) = (clip, marker);
    let (clip_start, clip_end) = (
        clip_centre - clip_width / 2.0,
        clip_centre + clip_width / 2.0,
    );
    let (marker_start, marker_end) = (
        marker_centre - marker_width / 2.0,
        marker_centre + marker_width / 2.0,
    );
    let span = clip_end.max(marker_end) - clip_start.min(marker_start);
    (span - clip_width).max(0.0)
}

/// [`marker_occupies`], bounded by what the clip's container can actually give
/// back: its content box less the clip's laid-out width. All in physical
/// pixels; `inner` is `None` for a clip with no laid-out container.
///
/// A cell narrower than its value **and** the marker puts the shown marker
/// partly past the cell's edge, and the span the two cover then counts room
/// that was never the clip's. Read that way, the hidden and the shown layout
/// disagree — hidden, the value overflows the whole cell; shown, it seems to
/// fit the cell plus the overhang — and the marker blinks every frame. The
/// clip can never get back more than its container holds, so that is the
/// bound.
#[must_use]
pub fn room_given_back(laid_out: f32, occupied: f32, inner: Option<f32>) -> f32 {
    inner.map_or(occupied, |inner| occupied.min((inner - laid_out).max(0.0)))
}

/// The natural inline width of a clip's value, in physical pixels: the larger
/// of its laid-out `content_size` and its widest child plus the clip's own
/// insets. See the [module documentation](self) for why the content size alone
/// under-reads a centred value.
#[must_use]
pub fn natural_width(content: f32, widest_child: f32, insets: f32) -> f32 {
    if widest_child > 0.0 {
        content.max(widest_child + insets)
    } else {
        content
    }
}

/// Spawn a hidden trailing `…` marker as a child of `parent`, to be named by a
/// [`RevealEllipsis`] on the clip container beside it.
///
/// `text` is the glyph to start with; the marker carries
/// [`LocaleEllipsisMarker`], so `i18n` replaces it with the active locale's
/// ellipsis (a CJK locale's centred `……`, say) as soon as that is known. It is
/// [`Pickable::IGNORE`] because it is decoration: a click that lands on the `…`
/// means the row or tab it trails, not the marker.
pub fn spawn_ellipsis_marker(
    commands: &mut Commands,
    parent: Entity,
    font_size: f32,
    color: Color,
    text: &str,
) -> Entity {
    commands
        .spawn((
            Text::new(text.to_owned()),
            TextLayout::no_wrap(),
            UiFont::Sans.at(font_size),
            text_role(color),
            Node {
                // Hidden until the value overflows; never shrinks, so it keeps
                // its room once shown.
                display: Display::None,
                flex_shrink: 0.0,
                ..default()
            },
            // The gap off the last visible glyph, inside the marker's own border
            // box so `apply_reveal_ellipsis` can read it as part of the width the
            // marker occupies.
            LogicalPadding(LogicalRect {
                inline_start: Val::Px(ELLIPSIS_GAP),
                ..LogicalRect::ZERO
            }),
            LocaleEllipsisMarker,
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}

/// What [`apply_reveal_ellipsis`] reads of a clip: its box, where it sits, its
/// marker, the container whose content box bounds the room a marker gives
/// back, and the children whose width is the value's.
type ClippedValue = (
    &'static ComputedNode,
    &'static UiGlobalTransform,
    &'static RevealEllipsis,
    Option<&'static ChildOf>,
    Option<&'static Children>,
);

/// Reveal each [`RevealEllipsis`] node's marker exactly while the value inside
/// it overflows, and hide it while the value fits.
///
/// Registered by [`crate::ui::ViewerUiPlugin`] after `UiSystems::Layout`, so it
/// reads the freshly measured boxes and writes next frame's `Display` — the same
/// after-layout shape as the widgets' own fit systems. The write is guarded, so a
/// settled surface costs a compare per marker and nothing more.
///
/// A clipped value's leading-edge alignment (so the *start* of the name shows and
/// the *end* clips) and the marker's trailing side (right under LTR, left under
/// RTL) both come from the container's flow, which `apply_ui_direction` mirrors,
/// so this system is direction-agnostic.
pub fn apply_reveal_ellipsis(
    clipped: Query<ClippedValue>,
    containers: Query<&ComputedNode, Without<LocaleEllipsisMarker>>,
    mut markers: Query<(&ComputedNode, &UiGlobalTransform, &mut Node), With<LocaleEllipsisMarker>>,
) {
    for (computed, transform, reveal, parent, children) in &clipped {
        let Ok((marker_computed, marker_transform, mut marker_node)) =
            markers.get_mut(reveal.marker)
        else {
            continue;
        };
        // A hidden node has no layout, so its `size` is zero either way; read the
        // `Display` we asked for rather than trusting that.
        let occupied = if marker_node.display == Display::None {
            0.0
        } else {
            let inner = parent
                .and_then(|parent| containers.get(parent.parent()).ok())
                .map(|container| {
                    let inset = container.content_inset();
                    container.size.x - inset.min_inset.x - inset.max_inset.x
                });
            room_given_back(
                computed.size.x,
                marker_occupies(
                    (transform.translation.x, computed.size.x),
                    (marker_transform.translation.x, marker_computed.size.x),
                ),
                inner,
            )
        };
        let widest_child = children
            .into_iter()
            .flatten()
            .filter_map(|child| containers.get(*child).ok())
            .map(|child| child.size.x)
            .fold(0.0_f32, f32::max);
        let own_inset = computed.content_inset();
        let natural = natural_width(
            computed.content_size.x,
            widest_child,
            own_inset.min_inset.x + own_inset.max_inset.x,
        );
        let wanted = if ellipsis_wanted(natural, computed.size.x, occupied) {
            Display::Flex
        } else {
            Display::None
        };
        if marker_node.display != wanted {
            marker_node.display = wanted;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        OVERFLOW_TOLERANCE, ellipsis_wanted, marker_occupies, natural_width, room_given_back,
    };

    /// A marker behind a container gap takes the gap from the clip as well as
    /// its own width, and the answer does not depend on which side it sits.
    #[test]
    fn a_marker_occupies_its_width_and_the_gap_before_it() {
        // A 100 px clip at 0..100, a 4 px gap, a 14 px marker at 104..118.
        let (clip, marker) = ((50.0, 100.0), (111.0, 14.0));
        assert!((marker_occupies(clip, marker) - 18.0).abs() < 1e-4);
        // The same, mirrored: the marker leads, at -18..-4.
        let mirrored = (-11.0, 14.0);
        assert!((marker_occupies(clip, mirrored) - 18.0).abs() < 1e-4);
    }

    /// The band the gap used to leave: 375 px of value beside a 14 px marker
    /// behind a 4 px gap, in a cell giving the clip 377 px. Hidden, it fits;
    /// shown, counting the marker alone put it at 359 + 14 = 373 and called it
    /// truncated, so a shown marker stayed shown. Counting what the clip gave
    /// up answers "fits" in both states.
    #[test]
    fn a_value_in_the_gap_wide_band_fits_in_both_states() {
        let natural = 375.0;
        assert!(!ellipsis_wanted(natural, 377.0, 0.0), "hidden: it fits");
        let shown_clip = (359.0 / 2.0, 359.0);
        let marker = (359.0 + 4.0 + 7.0, 14.0);
        let occupied = marker_occupies(shown_clip, marker);
        assert!(
            !ellipsis_wanted(natural, 359.0, occupied),
            "shown: the clip would get {occupied} px back, so it fits"
        );
    }

    /// The band the old per-widget test latched in: a value that fits the box
    /// *without* the marker, but not with it. The answer must be the same
    /// whichever state the marker is in — that is the whole of the fix.
    #[test]
    fn a_value_in_the_marker_wide_band_fits_in_both_states() {
        // 100 px of value in a 104 px cell, beside a 6 px marker.
        let (natural, cell, marker) = (100.0, 104.0, 6.0);
        assert!(
            !ellipsis_wanted(natural, cell, 0.0),
            "hidden marker: 100 px of value fits a 104 px cell"
        );
        assert!(
            !ellipsis_wanted(natural, cell - marker, marker),
            "shown marker: the same value still fits the same cell — the old \
             measure against the shrunk 98 px clip said it did not, and never \
             cleared"
        );
    }

    /// A value that genuinely does not fit also answers the same in both states,
    /// so the marker stays put rather than blinking once shown.
    #[test]
    fn an_overlong_value_overflows_in_both_states() {
        let (natural, cell, marker) = (140.0, 104.0, 6.0);
        assert!(
            ellipsis_wanted(natural, cell, 0.0),
            "hidden marker: 140 px of value overflows a 104 px cell"
        );
        assert!(
            ellipsis_wanted(natural, cell - marker, marker),
            "shown marker: it still overflows, so the marker stays"
        );
    }

    /// The layouts the radar's name cell alternated between, right to left at
    /// scale 1.25: hidden, the clip got 135 px; shown, the clip read 113 px
    /// and the marker 23 px more, 136 px in all. A 135.6 px name asked for the
    /// marker hidden and let it go shown, every frame; now it keeps it.
    #[test]
    fn a_value_in_the_rounding_pixel_keeps_its_marker() {
        let natural = 135.6;
        assert!(ellipsis_wanted(natural, 135.0, 0.0), "hidden: it overflows");
        assert!(
            ellipsis_wanted(natural, 113.0, 23.0),
            "shown: the pixel the layouts rounded apart is not room to hide in"
        );
    }

    /// The layouts the media white-list's 22 px mark column alternated
    /// between at a 22 px font: hidden, a 28 px value overflows the 22 px
    /// clip; shown, the clip shrank to nothing and the marker hung 6 px past
    /// the cell, so the span read 28 px of room and the value "fit". The cell
    /// gives back at most its own 22 px, so it overflows in both states.
    #[test]
    fn a_centred_value_squeezed_to_nothing_keeps_its_width() {
        // A 23 px value centred in a clip squeezed to 0 px: layout's content
        // size sees only the half past the end edge.
        let natural = natural_width(12.0, 23.0, 0.0);
        assert!((natural - 23.0).abs() < f32::EPSILON);
        // With the marker shown and taking the whole 22 px cell, the value
        // still overflows, so the marker stays.
        assert!(ellipsis_wanted(
            natural,
            0.0,
            room_given_back(0.0, 28.0, Some(22.0))
        ));
        // And with it hidden and the clip at the full cell, it overflows too.
        assert!(ellipsis_wanted(natural_width(23.0, 23.0, 0.0), 22.0, 0.0));
    }

    #[test]
    fn a_self_clipping_label_reads_its_content_size() {
        assert!((natural_width(40.0, 0.0, 4.0) - 40.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_marker_past_its_cell_gives_back_only_the_cell() {
        let natural = 28.0;
        assert!(ellipsis_wanted(natural, 22.0, 0.0), "hidden: it overflows");
        let (clip, marker) = ((0.0, 0.0), (17.0, 22.0));
        let occupied = room_given_back(0.0, marker_occupies(clip, marker), Some(22.0));
        assert!(
            (occupied - 22.0).abs() < 1e-4,
            "the cell's 22 px, not {occupied}"
        );
        assert!(
            ellipsis_wanted(natural, 0.0, occupied),
            "shown: still overflowing, so the marker stays"
        );
        assert!(
            (room_given_back(0.0, 28.0, None) - 28.0).abs() < 1e-4,
            "with no container to bound it, the span stands"
        );
    }

    /// The boundary: exactly filling the box is not an overflow, and neither is
    /// a sub-pixel tail — but a pixel over is.
    #[test]
    fn the_boundary_is_the_box_plus_a_half_pixel() {
        assert!(
            !ellipsis_wanted(104.0, 104.0, 0.0),
            "a value that exactly fills its box is not truncated"
        );
        assert!(
            !ellipsis_wanted(104.0 + OVERFLOW_TOLERANCE, 104.0, 0.0),
            "half a pixel of tail is rounding, not truncation"
        );
        assert!(
            ellipsis_wanted(105.0, 104.0, 0.0),
            "a whole pixel over is truncation"
        );
    }
}
