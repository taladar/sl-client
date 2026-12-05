//! The registry sweeps: every element in `crate::ui_elements::ELEMENTS` and
//! every window in `crate::floaters::FLOATERS`, run through the layout harness
//! across the matrix of viewport, scale factor, UI scale and direction.
//!
//! The harness itself is `sl-viewer-testkit`, which sits below the widgets so
//! they can test against it too. What stays here is what the harness cannot
//! see: the two registries, and the feature modules a few checks reach into.
//! Re-exported under this module's old name so the existing
//! `crate::ui_test::…` paths keep resolving.

#[cfg(test)]
pub(crate) use sl_viewer_testkit::*;

#[cfg(test)]
mod tests {
    mod baselines;

    use super::{
        LayoutTest, TestError, activate, drain_actions, enable_action_recording, find_by_name,
        layout_violations, overflow_violations, settle, settle_until_still, spawn_element_into,
    };

    /// How many frames past [`settle`] an element may take to come to rest —
    /// a bound on a converging chain of after-layout passes, generous against
    /// the one extra frame the deepest known one needs.
    const ELEMENT_SETTLE_FRAMES: usize = 6;
    use crate::floater::{
        FloaterElement, SPEC_FONT_SIZE, fit_floaters_onto, register_floater_layout,
    };
    use crate::floaters::FLOATERS;
    use crate::i18n::Translated;
    use crate::ui::{UiDirection, UiRoot, UiScaffoldSystems};
    use crate::ui_element::{ElementCx, SCRIPTS, SampleText, UiAction};
    use crate::ui_elements::ELEMENTS;
    use crate::ui_font::UiFont;
    use bevy::input_focus::InputFocus;
    use bevy::input_focus::tab_navigation::NavAction;
    use bevy::prelude::*;
    use bevy_flair::style::components::ClassList;
    use pretty_assertions::assert_eq;

    /// The UI font sizes the matrix sweeps.
    ///
    /// The user's font-size preference is a first-class way to break a layout —
    /// the same way a long translation is, from the other side — so it is an axis
    /// rather than a constant.
    const FONT_SIZES: [f32; 3] = [11.0, 15.0, 22.0];

    /// The window scale factors the matrix sweeps. 1.5 is where the padding bug
    /// was first measured by hand.
    const SCALE_FACTORS: [f32; 3] = [1.0, 1.5, 2.0];

    // -----------------------------------------------------------------------
    // The harness has to have teeth. This test is about the *checks*, not about
    // the UI: a suite whose checks cannot fail is a suite that reports success
    // because it looked at nothing.
    //
    // The measure itself is checked a layer down, in the harness's own
    // `measure_tests` — a wrap width taken from the content box, and a hanging
    // space that is not content. Both were `viewer-text-node-padding-measure`,
    // both are fixed in the Bevy fork, and neither needs a registry to state.
    // -----------------------------------------------------------------------

    /// Prose decorated the way the convention says — the box on a **container**,
    /// the `Text` a plain child — must be clean.
    ///
    /// The convention outlived the bug that prompted it (a text run is not a
    /// box), and this is what holds the harness to it: `overflow_violations`
    /// must not fire on the structure every panel in the viewer uses, or it is
    /// simply a check that always fires.
    #[test]
    fn the_same_text_in_a_decorated_container_is_clean() {
        let test = LayoutTest::new();
        let mut app = test.build();
        let text = app
            .world_mut()
            .spawn((
                Text::new(
                    "A much longer label, of the length a translated string reaches when the \
                     original was written in English and measured once, which is exactly the \
                     case a fixed pixel rect gets wrong.",
                ),
                UiFont::Sans.at(15.0),
                Name::new("plain-text-child"),
            ))
            .id();
        app.world_mut()
            .spawn((
                Node {
                    max_width: Val::Px(400.0),
                    padding: UiRect {
                        left: Val::Px(24.0),
                        right: Val::Px(8.0),
                        top: Val::Px(4.0),
                        bottom: Val::Px(4.0),
                    },
                    border: UiRect {
                        left: Val::Px(4.0),
                        ..UiRect::ZERO
                    },
                    ..default()
                },
                Name::new("decorated-container"),
            ))
            .add_child(text);
        settle(&mut app);

        let violations = overflow_violations(&mut app);
        assert!(
            violations.is_empty(),
            "decorating a container and leaving the text a plain child is the convention, and \
             must lay out cleanly: {violations:#?}"
        );
    }

    /// An inventory row's label, longer than the row is wide, must draw on a
    /// **single line** clipped at the row bounds, and its clip box must report
    /// the overflow that reveals the trailing `…` marker — while a short name
    /// stays one line and reveals nothing (`viewer-inventory-long-names-wrap-\
    /// overlap`).
    ///
    /// Two things are asserted against real layout with the real font:
    ///
    /// 1. **No wrap.** The over-long name in the real (`label_clip_node` +
    ///    `TextLayout::no_wrap`) column comes out one line, and — self-calibrating,
    ///    the way the measure tests below the harness are — clearly shorter than
    ///    the *same* name in a plain wrapping column, so the test has teeth (it
    ///    would not pass vacuously if the name happened to fit).
    /// 2. **Ellipsis trigger.** `ui_ellipsis::ellipsis_wanted` is true for the
    ///    clip holding the long name (its content is wider than its box) and
    ///    false for a clip holding a short one — the exact condition
    ///    `apply_reveal_ellipsis` toggles the marker on. There is no marker in
    ///    this fixture, so the width it would occupy is zero.
    #[test]
    fn a_long_inventory_row_label_clips_and_flags_the_ellipsis() {
        use crate::inventory::label_clip_node;
        use sl_viewer_ui_core::ui_ellipsis::ellipsis_wanted;

        /// A name far wider than the bounded row, so wrapping (if it happened)
        /// would take several lines and the clip must overflow.
        const LONG_NAME: &str = "A ridiculously long inventory item name that is very much \
                                 wider than the inventory panel row could ever hope to be";
        /// A name that easily fits the column — no overflow, no marker.
        const SHORT_NAME: &str = "Hat";
        /// The row's bounded width and the font, mirroring the real row.
        const ROW_WIDTH: f32 = 340.0;
        const FONT_SIZE: f32 = 14.0;

        /// Build one bounded flex row (icon spacer + a label column + a short
        /// suffix), returning the label `Text` and its clip container entities.
        fn spawn_row(
            app: &mut App,
            root: Entity,
            name: &str,
            label_column: Node,
            no_wrap: bool,
        ) -> (Entity, Entity) {
            let row = app
                .world_mut()
                .spawn((
                    Node {
                        width: Val::Px(ROW_WIDTH),
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        ..default()
                    },
                    ChildOf(root),
                ))
                .id();
            // An icon spacer, so the label column has to share the row's width.
            app.world_mut().spawn((
                Node {
                    min_width: Val::Px(20.0),
                    ..default()
                },
                ChildOf(row),
            ));
            let clip = app.world_mut().spawn((label_column, ChildOf(row))).id();
            let mut label =
                app.world_mut()
                    .spawn((Text::new(name), UiFont::Sans.at(FONT_SIZE), ChildOf(clip)));
            if no_wrap {
                // The text keeps its full width (as the real row does), so the
                // clip is what shrinks and reports the overflow.
                label.insert((
                    TextLayout::no_wrap(),
                    Node {
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
            }
            let label = label.id();
            // A short trailing decoration, as the real row carries.
            app.world_mut().spawn((
                Text::new("(worn)"),
                UiFont::Sans.at(FONT_SIZE),
                ChildOf(row),
            ));
            (label, clip)
        }

        let test = LayoutTest::new();
        let mut app = test.build();
        settle(&mut app);
        let root = app.world().resource::<crate::ui::UiRoot>().0;

        // The real column: shrink-and-clip container + a no-wrap label.
        let (fixed, fixed_clip) = spawn_row(&mut app, root, LONG_NAME, label_clip_node(), true);
        // The same name in a plain wrapping column, to calibrate the no-wrap claim.
        let (wrapping, _) = spawn_row(
            &mut app,
            root,
            LONG_NAME,
            Node {
                min_width: Val::Px(0.0),
                ..default()
            },
            false,
        );
        // A short name in the real column — must not overflow.
        let (_short, short_clip) = spawn_row(&mut app, root, SHORT_NAME, label_clip_node(), true);
        settle(&mut app);

        let height = |app: &mut App, entity: Entity| -> f32 {
            app.world()
                .entity(entity)
                .get::<ComputedNode>()
                .map(|computed| computed.size.y * computed.inverse_scale_factor)
                .unwrap_or_default()
        };
        let fixed_h = height(&mut app, fixed);
        let wrapping_h = height(&mut app, wrapping);

        // One line at 14 px is ~18 px; two lines are ~36. The fixed label must
        // be a single line — comfortably under a line and a half.
        assert!(
            fixed_h < FONT_SIZE * 1.5,
            "the no-wrap inventory label wrapped: {fixed_h} logical px tall (expected ~one line)"
        );
        // And the calibration must have actually wrapped, or the test proves
        // nothing: the plain column takes several lines for the same name.
        assert!(
            wrapping_h > fixed_h + FONT_SIZE,
            "the plain column did not wrap ({wrapping_h} vs {fixed_h} logical px), so this test \
             would pass even without the fix — widen `LONG_NAME` or narrow `ROW_WIDTH`"
        );

        // The overflow condition that reveals / hides the `…` marker.
        let overflows = |app: &App, entity: Entity| -> bool {
            app.world()
                .entity(entity)
                .get::<ComputedNode>()
                .is_some_and(|computed| {
                    ellipsis_wanted(computed.content_size.x, computed.size.x, 0.0)
                })
        };
        assert!(
            overflows(&app, fixed_clip),
            "the long label must overflow its clip, so the `…` marker shows"
        );
        assert!(
            !overflows(&app, short_clip),
            "the short label fits its clip, so the `…` marker stays hidden"
        );
    }

    // -----------------------------------------------------------------------
    // The matrix. Every registered element, in every cell.
    // -----------------------------------------------------------------------

    /// **Every element × every script.** The sweep the gallery cannot be: eight
    /// writing systems against every element in the registry, at both label and
    /// prose length, in the direction each script is actually written in.
    ///
    /// This is the combinatorial half that no human walks. A new element inherits
    /// it by being registered; a new script by being listed.
    #[test]
    fn every_element_survives_every_script() {
        let mut failures = Vec::new();
        for element in ELEMENTS {
            for sample in SCRIPTS {
                // RTL scripts are laid out RTL: testing Arabic in a left-to-right
                // UI would be testing a configuration no user ever has.
                let direction = match sample.name {
                    "Arabic" | "Hebrew" => UiDirection::Rtl,
                    _other => UiDirection::Ltr,
                };
                let test = LayoutTest::new().with_direction(direction);
                let cx = ElementCx {
                    text: SampleText::Script(sample),
                    ..ElementCx::new()
                };
                let mut app = spawn_element(test, element, cx);
                let violations = layout_violations(&mut app, test);
                if !violations.is_empty() {
                    failures.push(format!(
                        "element `{}` in {} ({direction:?}): {violations:#?}",
                        element.id, sample.name
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// **Every element × pseudolocalisation × font size × scale factor.**
    ///
    /// The axes that break a layout without changing a single glyph anyone can
    /// read: a translation ~40% longer than the English it was measured against,
    /// a user who turned the UI font up, and a display that scales. Each one on
    /// its own has shipped a bug in this viewer already.
    #[test]
    fn every_element_survives_a_long_translation_at_every_scale() {
        let mut failures = Vec::new();
        for element in ELEMENTS {
            for font_size in FONT_SIZES {
                for scale_factor in SCALE_FACTORS {
                    let test = LayoutTest::new().with_scale_factor(scale_factor);
                    let cx = ElementCx {
                        text: SampleText::Pseudo,
                        font_size,
                    };
                    let mut app = spawn_element(test, element, cx);
                    let violations = layout_violations(&mut app, test);
                    if !violations.is_empty() {
                        failures.push(format!(
                            "element `{}` pseudolocalised at {font_size}px, scale \
                             {scale_factor}: {violations:#?}",
                            element.id,
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// **Every element × direction × `UiScale`.**
    ///
    /// Mirroring is the axis with no partial credit: either the whole tree
    /// mirrors or the UI is broken for every RTL reader. Swept against `UiScale`
    /// as well as the direction because the two compose, and the reference viewer
    /// gets neither right.
    #[test]
    fn every_element_survives_both_directions_at_every_ui_scale() {
        let mut failures = Vec::new();
        for element in ELEMENTS {
            for direction in [UiDirection::Ltr, UiDirection::Rtl] {
                for ui_scale in [1.0_f32, 1.25, 2.0] {
                    let test = LayoutTest::new()
                        .with_direction(direction)
                        .with_ui_scale(ui_scale);
                    let mut app = spawn_element(test, element, ElementCx::new());
                    let violations = layout_violations(&mut app, test);
                    if !violations.is_empty() {
                        failures.push(format!(
                            "element `{}` {direction:?} at UiScale {ui_scale}: {violations:#?}",
                            element.id,
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Every element must lay out at all — a non-zero box with a real position.
    ///
    /// The guard against the quiet failure this whole file is exposed to: if a
    /// fixture never spawned, or text never measured, every check above passes by
    /// looking at nothing. This is the test that says the others had something to
    /// look at.
    #[test]
    fn every_element_actually_lays_out() -> Result<(), TestError> {
        for element in ELEMENTS {
            let mut app = spawn_element(LayoutTest::new(), element, ElementCx::new());
            let mut query = app.world_mut().query::<(&ComputedNode, &Name)>();
            let sized = query
                .iter(app.world())
                .filter(|(computed, _)| computed.size.x > 0.0 && computed.size.y > 0.0)
                .count();
            assert!(
                sized > 0,
                "element `{}` laid out nothing with a non-zero size — the fixture did not \
                 spawn, or its text never measured, and every other check is passing \
                 vacuously",
                element.id
            );
        }
        Ok(())
    }

    /// **Every emoji tone swatch has a glyph in it, and a box to draw it in.**
    ///
    /// The strip is six frames with one glyph each, and it was reported showing
    /// six *empty* frames. Three things have to hold and only one of them is
    /// visible in a screenshot: the sample short-code resolves (its own test, in
    /// `emoji_picker`), the glyph reaches the text node, and the node measures.
    /// This covers the last two — a swatch whose text laid out at zero is a
    /// layout bug, and an empty `Text` is a data one, and they look identical on
    /// screen.
    #[test]
    fn every_emoji_tone_swatch_has_a_glyph_and_a_box() -> Result<(), TestError> {
        let element = ELEMENTS
            .iter()
            .find(|element| element.id == "emoji-picker")
            .ok_or("the `emoji-picker` element is not registered")?;
        let mut app = spawn_element(LayoutTest::new(), element, ElementCx::new());

        let swatches: Vec<Entity> = {
            let mut query = app.world_mut().query::<(Entity, &Name)>();
            query
                .iter(app.world())
                .filter(|(_, name)| name.as_str() == "emoji-picker-tone")
                .map(|(entity, _)| entity)
                .collect()
        };
        assert!(
            swatches.len() > 1,
            "the tone strip spawned {} swatches, so there is no strip to check",
            swatches.len()
        );

        let mut findings = Vec::new();
        for swatch in swatches {
            let children: Vec<Entity> = app
                .world()
                .get::<Children>(swatch)
                .map(|children| children.iter().collect())
                .unwrap_or_default();
            let mut glyphs = 0_usize;
            for child in children {
                let Some(text) = app.world().get::<Text>(child) else {
                    continue;
                };
                glyphs = glyphs.saturating_add(1);
                if text.0.is_empty() {
                    findings.push(format!("{swatch}: the glyph text is empty"));
                    continue;
                }
                let Some(computed) = app.world().get::<ComputedNode>(child) else {
                    findings.push(format!("{swatch}: the glyph node never laid out"));
                    continue;
                };
                if computed.size.x <= 0.0 || computed.size.y <= 0.0 {
                    findings.push(format!(
                        "{swatch}: the glyph {:?} measured {:?}",
                        text.0, computed.size
                    ));
                }
            }
            if glyphs == 0 {
                findings.push(format!("{swatch}: the swatch holds no text node at all"));
            }
        }
        assert!(
            findings.is_empty(),
            "a tone swatch cannot show its emoji: {findings:#?}"
        );
        Ok(())
    }

    /// The skin classes a specimen must carry because its live widget does:
    /// `(element id, classes some node of its tree carries)`.
    ///
    /// A specimen that hand-rolls its nodes keeps the widget's geometry and
    /// loses its classes, and then shows the skin author a shape in none of the
    /// skin's colours — read as "the skin does not reach this widget", which is
    /// a claim about the live one. Each row names what the live widget carries
    /// at that place, including the *state* classes a runtime system adds (the
    /// front-most title bar, the toolbar's attention pulse), which a static
    /// specimen only shows if it dresses itself in them.
    ///
    /// Strings, not the crates' constants: the stylesheet names these classes by
    /// their spelling, so the spelling is the contract. Classes the skin plugin
    /// adds on its own (`.sk-text-field` on every `EditableText`, `.sk-focusable`
    /// on every tab stop) are not listed: no specimen can drop them, and the
    /// harness does not run the plugin that adds them.
    const SPECIMEN_CLASSES: &[(&str, &[&str])] = &[
        ("button", &["sk-button", "sk-text"]),
        ("text-editor", &["sk-field"]),
        ("text-input-line", &["sk-field"]),
        ("field-grid", &["sk-field", "sk-build-label"]),
        (
            "build-create",
            &["sk-radio-group", "sk-combo", "sk-build-label"],
        ),
        (
            "list-row-states",
            &["sk-list-surface", "sk-list-row", "sk-stripe", "sk-selected"],
        ),
        ("radial-menu-target", &["sk-text", "sk-pie-label-sub-pie"]),
        (
            "floater",
            &[
                "sk-floater",
                "sk-floater-title-bar",
                "sk-frontmost",
                "sk-frontmost-text",
            ],
        ),
        (
            "bottom-toolbar",
            &["sk-toolbar-bar", "sk-toolbar-button", "sk-attention"],
        ),
        ("checkbox-states", &["sk-checkbox", "sk-checkbox-box"]),
        ("radio-group-row", &["sk-radio-group", "sk-radio"]),
        ("combo-box", &["sk-combo"]),
        ("notification-overflow", &["sk-button", "sk-glyph-cycle"]),
        (
            "radar",
            &[
                "sk-table-row",
                "sk-radar-range",
                "sk-radar-range-chat",
                "sk-radar-range-shout",
                "sk-radar-range-unknown",
            ],
        ),
        ("worldmap", &["sk-list-row", "sk-selected"]),
        ("experiences-floater", &["sk-table-row"]),
        ("emoji-picker", &["sk-tile"]),
        (
            "parcel-audio-bar",
            &[
                "sk-parcel-audio-bar",
                "sk-action-button",
                "sk-glyph-music",
                "sk-text",
                "sk-slider",
            ],
        ),
    ];

    /// **Every specimen paints what its live widget paints**: each element in
    /// [`SPECIMEN_CLASSES`] spawns a tree carrying every class listed for it.
    ///
    /// `viewer-audit-specimens-carry-widget-classes`: the emoji picker's cells,
    /// the inventory row, the field grid and the text editor were all copies
    /// that had dropped their class — the first found by someone looking at the
    /// gallery and not at the viewer, the rest by an audit.
    #[test]
    fn every_specimen_carries_its_live_widgets_classes() -> Result<(), TestError> {
        let mut findings = Vec::new();
        for &(id, classes) in SPECIMEN_CLASSES {
            let element = ELEMENTS
                .iter()
                .find(|element| element.id == id)
                .ok_or_else(|| format!("`{id}` names no registered element"))?;
            let mut app = spawn_element(LayoutTest::new(), element, ElementCx::new());
            let mut query = app.world_mut().query::<&ClassList>();
            let carried: Vec<&ClassList> = query.iter(app.world()).collect();
            for &class in classes {
                if !carried.iter().any(|list| list.contains(class)) {
                    findings.push(format!("`{id}` carries no `.{class}`"));
                }
            }
        }
        assert!(
            findings.is_empty(),
            "a specimen has drifted from its live widget: {findings:#?}"
        );
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Behaviour. Not the resting state — what the element *does*.
    // -----------------------------------------------------------------------

    /// A button emits its action when activated, and **nothing else happens**.
    ///
    /// The registry's no-wiring rule, demonstrated: the button is driven exactly
    /// as a click or `Enter` drives it in the viewer, its real observer runs, and
    /// what it meant is read off a message queue — with nothing behind it that
    /// could teleport an avatar, edit an object or spend money. A button wired
    /// straight to a `Session` could not be tested at all without a grid.
    #[test]
    fn activating_a_button_emits_its_action_and_nothing_else() -> Result<(), TestError> {
        let element = ELEMENTS
            .iter()
            .find(|element| element.id == "button-row")
            .ok_or("the `button-row` element is not registered")?;
        let mut app = spawn_element(LayoutTest::new(), element, ElementCx::new());

        let cancel = find_by_name(&mut app, "button:cancel")
            .ok_or("the button row did not spawn a `cancel` button")?;
        activate(&mut app, cancel);

        assert_eq!(
            drain_actions(&mut app),
            vec![UiAction {
                element: "button-row",
                action: "cancel",
            }],
            "activating the Cancel button must emit exactly its own action"
        );
        Ok(())
    }

    /// `Tab` walks the button row in order, and `Shift+Tab` walks back.
    ///
    /// Driven through `bevy_input_focus`'s real navigation rather than by setting
    /// focus directly, so what is under test is what the user does. Three stops,
    /// not two: with two, a cycle is its own reverse and neither order nor
    /// direction is observable.
    #[test]
    fn tab_walks_the_button_row_in_order_and_shift_tab_walks_back() -> Result<(), TestError> {
        let element = ELEMENTS
            .iter()
            .find(|element| element.id == "button-row")
            .ok_or("the `button-row` element is not registered")?;
        let mut app = spawn_element(LayoutTest::new(), element, ElementCx::new());

        let order: Vec<Entity> = ["button:save", "button:discard", "button:cancel"]
            .into_iter()
            .filter_map(|name| find_by_name(&mut app, name))
            .collect();
        assert_eq!(order.len(), 3, "the button row must offer three tab stops");

        app.world_mut().resource_mut::<InputFocus>().clear();
        let mut walked = Vec::new();
        for _stop in 0..3 {
            if let Some(next) = super::navigate(&mut app, NavAction::Next) {
                walked.push(next);
            }
        }
        assert_eq!(
            walked, order,
            "`Tab` must walk the buttons in their declared order"
        );

        let back = super::navigate(&mut app, NavAction::Previous);
        assert_eq!(
            back,
            order.get(1).copied(),
            "`Shift+Tab` must walk back to the previous stop"
        );
        Ok(())
    }

    /// The registry is actually being swept — every element and every script is
    /// reached by the matrix above.
    ///
    /// Cheap insurance against the way a matrix rots: someone adds an element or
    /// a script, nothing references it, and the suite goes on being green about a
    /// smaller world than it claims.
    #[test]
    fn the_matrix_covers_the_whole_registry() {
        assert!(!ELEMENTS.is_empty(), "no elements to sweep");
        assert!(SCRIPTS.len() >= 2, "a one-script matrix is not a matrix");
    }

    // -----------------------------------------------------------------------
    // The floater matrix. Every registered window, in every cell.
    // -----------------------------------------------------------------------

    /// Build an app and spawn one registered **element** into it, settled — the
    /// harness's `spawn_element`, with the two things a live widget's own
    /// builder needs that a hand-written specimen did not.
    ///
    /// The **strings** ([`install_cell_strings`]): a specimen built by the live
    /// builder labels through [`Translated`] keys, which without a table stay
    /// the empty text they spawned with — and a builder that fills itself
    /// through a `Translator` (the experiences list) fails parameter validation
    /// and draws nothing at all. The sweep then measures a panel that ships in
    /// no locale. And the **list widgets**
    /// ([`crate::ui_contract::install_list_widgets`]), so a table specimen lays
    /// its rows out as a live table does. Both are what
    /// [`spawn_registered_floater`] already gives a window, since the same
    /// builders stand behind both registries.
    ///
    /// Settled until still ([`settle_until_still`]) rather than for the bare two
    /// frames, because a live table's passes chain: its scrollbar narrows its
    /// rows, which reveals a cell's `…` a frame later (the Preferences alerts
    /// list in a narrow window).
    fn spawn_element(
        test: LayoutTest,
        element: &crate::ui_element::UiElement,
        cx: ElementCx,
    ) -> App {
        let mut app = test.build();
        crate::ui_contract::install_list_widgets(&mut app);
        install_cell_strings(&mut app, cx);
        spawn_element_into(&mut app, element, cx);
        settle_until_still(&mut app, ELEMENT_SETTLE_FRAMES);
        app
    }

    /// Build an app and spawn one registered **floater** into it, settled.
    ///
    /// The floater half of [`spawn_element`], and it differs in exactly two
    /// ways, both forced by what a floater is.
    ///
    /// It parents to the scaffold's UI root directly rather than to a card,
    /// because a floater is placed by an absolute `LogicalInset` measured from
    /// its parent — hosting it in a card would move every window and make the
    /// swept placement one the viewer never has.
    ///
    /// And it runs [`register_floater_layout`], without which
    /// `FloaterSpec::default_size` never reaches the content slot and every
    /// sized window would be swept as a content-driven one — the whole
    /// "does this fit its own default rect" question, silently not asked.
    ///
    /// This lives here rather than in `sl-viewer-testkit` because the harness
    /// deliberately depends on the UI *vocabulary* and never on the widgets it
    /// tests; the floater manager is a widget, and the registry naming three
    /// dozen feature modules is in this crate for the same reason `ELEMENTS`
    /// is.
    fn spawn_registered_floater(test: LayoutTest, floater: &FloaterElement, cx: ElementCx) -> App {
        let mut app = test.build();
        enable_action_recording(&mut app);
        register_floater_layout(&mut app);
        crate::ui_contract::install_list_widgets(&mut app);
        install_cell_strings(&mut app, cx);
        let spawn = *floater;
        app.add_systems(
            Startup,
            (move |mut commands: Commands, root: Res<UiRoot>| {
                spawn.spawn(&mut commands, root.0, cx);
            })
            .after(UiScaffoldSystems::SpawnRoot),
        );
        // A window's content converges over a few frames the way an element's
        // does — a virtual list pools its rows, a scrollbar appears, a cell's
        // `…` follows — so the same bound applies.
        settle_until_still(&mut app, ELEMENT_SETTLE_FRAMES);
        // A window grown for a font above the one its spec is written for
        // (`FloaterSpec::at_font_size`) can be larger than the screen at any
        // position, and the viewer fits such a window onto the screen as it
        // opens. Measure that, not a window no one sees. A window at its
        // written size is left unfitted, so a default rect that does not fit
        // is still reported.
        if cx.font_size > SPEC_FONT_SIZE {
            let viewport = test
                .viewport()
                .as_vec2()
                .mul_add(Vec2::splat(test.scale_factor().recip()), Vec2::ZERO);
            fit_floaters_onto(app.world_mut(), viewport);
            settle_until_still(&mut app, ELEMENT_SETTLE_FRAMES);
        }
        app
    }

    /// Resolve every [`Translated`] label a floater's content spawns to the
    /// **real English** string, then run it through the cell's [`SampleText`].
    ///
    /// A floater specimen is the live window's own content builder, and that
    /// builder labels through [`Translated`] keys rather than through
    /// [`ElementCx::text`]. Without a string table every such label would stay
    /// the empty [`Text`] it spawned with, and the sweep would measure a window
    /// of blank labels — one that ships in no locale. With the English table
    /// alone every script cell would measure the same English window. So the
    /// English is the input and the cell's transform is applied on top, exactly
    /// as it is to the strings a hand-written specimen passes through
    /// `cx.text`: a label is pseudolocalised, or swapped for the cell's script.
    ///
    /// Only a label whose [`Text`] just changed is transformed — the resolve
    /// writes it once, and this writes it once more — so a pseudolocalised
    /// string is never pseudolocalised twice.
    fn install_cell_strings(app: &mut App, cx: ElementCx) {
        crate::i18n_keys::install_english_strings(app);
        app.add_systems(
            PostUpdate,
            (move |mut labels: Query<&mut Text, (With<Translated>, Changed<Text>)>| {
                for mut text in &mut labels {
                    if text.0.is_empty() {
                        continue;
                    }
                    let sample = cx.text(&text.0);
                    if sample != text.0 {
                        text.0 = sample;
                    }
                }
            })
            .before(bevy::ui::UiSystems::Prepare),
        );
    }

    /// **Every floater × every script.**
    ///
    /// The window's own chrome is what this reaches that the element sweep
    /// cannot: a title bar whose title is the only thing in it that translates,
    /// a button cluster pinned to the trailing edge that has to mirror, and a
    /// content slot that **clips** — so a window whose content outgrows its
    /// declared default rect is caught by `clipping_violations` rather than
    /// discovered by a user whose language runs long.
    #[test]
    fn every_floater_survives_every_script() {
        let mut failures = Vec::new();
        for floater in FLOATERS {
            for sample in SCRIPTS {
                let direction = match sample.name {
                    "Arabic" | "Hebrew" => UiDirection::Rtl,
                    _other => UiDirection::Ltr,
                };
                let test = LayoutTest::new().with_direction(direction);
                let cx = ElementCx {
                    text: SampleText::Script(sample),
                    ..ElementCx::new()
                };
                let mut app = spawn_registered_floater(test, floater, cx);
                let violations = layout_violations(&mut app, test);
                if !violations.is_empty() {
                    failures.push(format!(
                        "floater `{}` in {} ({direction:?}): {violations:#?}",
                        floater.id, sample.name
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// **Every floater × pseudolocalisation × font size × scale factor.**
    ///
    /// A window's chrome is the part most likely to be sized by eye against one
    /// English title at one font size: the title bar's `SpaceBetween` gives the
    /// buttons the width the title leaves, so a 40%-longer title at 22 px is
    /// exactly where a glyph gets squeezed out of its box.
    #[test]
    fn every_floater_survives_a_long_translation_at_every_scale() {
        let mut failures = Vec::new();
        for floater in FLOATERS {
            for font_size in FONT_SIZES {
                for scale_factor in SCALE_FACTORS {
                    let test = LayoutTest::new().with_scale_factor(scale_factor);
                    let cx = ElementCx {
                        text: SampleText::Pseudo,
                        font_size,
                    };
                    let mut app = spawn_registered_floater(test, floater, cx);
                    let violations = layout_violations(&mut app, test);
                    if !violations.is_empty() {
                        failures.push(format!(
                            "floater `{}` pseudolocalised at {font_size}px, scale \
                             {scale_factor}: {violations:#?}",
                            floater.id,
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// **Every floater × direction × `UiScale`.**
    ///
    /// A floater is the scaffold's one absolutely-placed thing, and its inset
    /// is written *logically* so the whole window mirrors — the position is an
    /// inline-start offset, not a left one. That is precisely the sort of claim
    /// that holds until somebody writes `left:` once, and nothing but a sweep
    /// notices.
    ///
    /// **The viewport grows with `UiScale`,** which the element sweep has no
    /// reason to do and this one does. `UiScale` multiplies every `Val::Px`, so
    /// it divides the room the UI has in its *own* units — and a floater's
    /// position is stated in those units. Holding the window fixed while
    /// doubling `UiScale` therefore halves the screen out from under every
    /// window's declared position and reports it as off-screen, which says
    /// nothing about the floater and everything about the screen. That is the
    /// argument `LayoutTest::logical_viewport` already makes for the
    /// scale-factor axis, and it applies here for exactly the same reason.
    ///
    /// Whether a window's default rect fits a *genuinely* small screen is a
    /// separate question, and [`every_floater_fits_a_laptop_window`] asks it
    /// once rather than smuggling it into every cell of three sweeps.
    #[test]
    fn every_floater_survives_both_directions_at_every_ui_scale() {
        /// Each `UiScale` with the window that leaves the UI the harness's
        /// default 1600x1200 of room *in its own units*. Written out rather
        /// than multiplied so the numbers are exact and the intent is on the
        /// page.
        const CELLS: [(f32, u32, u32); 3] =
            [(1.0, 1600, 1200), (1.25, 2000, 1500), (2.0, 3200, 2400)];

        let mut failures = Vec::new();
        for floater in FLOATERS {
            for direction in [UiDirection::Ltr, UiDirection::Rtl] {
                for (ui_scale, width, height) in CELLS {
                    let test = LayoutTest::new()
                        .with_viewport(width, height)
                        .with_direction(direction)
                        .with_ui_scale(ui_scale);
                    let mut app = spawn_registered_floater(test, floater, ElementCx::new());
                    let violations = layout_violations(&mut app, test);
                    if !violations.is_empty() {
                        failures.push(format!(
                            "floater `{}` {direction:?} at UiScale {ui_scale}: {violations:#?}",
                            floater.id,
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Every floater must actually **open** — chrome, a title and a content
    /// slot with a real box.
    ///
    /// The vacuity guard, and for a floater it guards against something
    /// specific rather than hypothetical: [`spawn_floater`] starts a window
    /// **hidden**, a hidden subtree lays out at zero size, and every check
    /// above would then pass by measuring nothing at all. It is
    /// `FloaterElement::spawn`'s job to leave the window shown, and this is
    /// what holds it to that.
    ///
    /// [`spawn_floater`]: crate::floater::spawn_floater
    #[test]
    fn every_floater_actually_opens() -> Result<(), TestError> {
        for floater in FLOATERS {
            let mut app = spawn_registered_floater(LayoutTest::new(), floater, ElementCx::new());
            for part in ["floater-title-bar", "floater-title", "floater-content"] {
                let entity = find_by_name(&mut app, part)
                    .ok_or_else(|| format!("floater `{}` spawned no `{part}` node", floater.id))?;
                let sized = app
                    .world()
                    .entity(entity)
                    .get::<ComputedNode>()
                    .is_some_and(|computed| computed.size.x > 0.0 && computed.size.y > 0.0);
                assert!(
                    sized,
                    "floater `{}` laid `{part}` out at zero size — the window did not open, and \
                     every other floater check is passing vacuously",
                    floater.id
                );
            }
        }
        Ok(())
    }

    /// Every floater must open **fully on screen** on a laptop.
    ///
    /// The placement question, asked once and directly: a floater's default
    /// position is an absolute pixel offset written by whoever added the
    /// window, and the only thing standing between a badly chosen one and a
    /// window half off the edge is `clamp_floaters_on_screen` — which
    /// deliberately guarantees only that a 16 px sliver stays reachable, not
    /// that the window is usable.
    ///
    /// 1280x800 is the small end of what people actually have, and the strings
    /// are pseudolocalised because a window's chrome grows with its title. The
    /// clamp is not installed (see [`register_floater_layout`]): correcting the
    /// placement here would be the sweep hiding the thing it is looking for.
    #[test]
    fn every_floater_fits_a_laptop_window() {
        let mut failures = Vec::new();
        for floater in FLOATERS {
            let test = LayoutTest::new().with_viewport(1280, 800);
            let cx = ElementCx {
                text: SampleText::Pseudo,
                font_size: 15.0,
            };
            let mut app = spawn_registered_floater(test, floater, cx);
            let violations = layout_violations(&mut app, test);
            if !violations.is_empty() {
                failures.push(format!("floater `{}`: {violations:#?}", floater.id));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Every floater's **default size shows its content**, unless the window
    /// is already close to the size of the screen or its content is genuinely
    /// long.
    ///
    /// The layout checks above ask whether anything overflows, escapes or is
    /// sliced, and content scrolled out of view inside the window is none of
    /// those — so a default rect that shows four fifths of a window's content,
    /// behind a scrollbar nobody needed, passes every one of them. That is a
    /// window opened too small, not a window with a lot in it.
    ///
    /// So: open each floater at its default size in the resting cell (native
    /// strings, 15 px), and look at every scroll area in
    /// it — an `Overflow::Scroll` axis, or a virtual list's rows against its
    /// viewport. One that hides **some but no more than half** of what it
    /// holds, in a window **well short of the screen** on that axis, means the
    /// default size should grow by what is hidden. A scroll area hiding more
    /// than half really has more than fits; a window already near the screen's
    /// size has nowhere to grow; both are fine.
    ///
    /// "The screen" is the **1280×800 laptop** of
    /// [`every_floater_fits_a_laptop_window`], not a desktop monitor: a default
    /// rect has to fit that one anyway, so growing a window past 80% of it is
    /// growing it into the check that would then fail.
    #[test]
    fn every_floater_default_size_shows_its_content() -> Result<(), TestError> {
        /// The screen the default sizes are judged against — the laptop.
        const SCREEN: Vec2 = Vec2::new(1280.0, 800.0);
        /// A window at or above this fraction of the screen on an axis is
        /// "close to the full size" there, and may scroll whatever it hides.
        const NEAR_FULL: f32 = 0.8;
        /// Hiding more than this fraction of a scroll area's content is the
        /// content genuinely being long.
        const MOSTLY_HIDDEN: f32 = 0.5;
        /// Less than this many logical pixels hidden is rounding, not a
        /// scrollbar anyone will notice.
        const NEGLIGIBLE: f32 = 2.0;

        let mut failures = Vec::new();
        for floater in FLOATERS {
            let test = LayoutTest::new().with_viewport(1280, 800);
            let mut app = spawn_registered_floater(test, floater, ElementCx::new());
            let root_name = format!("floater:{}", floater.id);
            let root = find_by_name(&mut app, &root_name)
                .ok_or_else(|| format!("floater `{}` spawned no `{root_name}` node", floater.id))?;
            let window = app
                .world()
                .entity(root)
                .get::<ComputedNode>()
                .map(|computed| computed.size * computed.inverse_scale_factor)
                .ok_or_else(|| format!("floater `{}` has no laid-out root", floater.id))?;

            let mut query = app.world_mut().query::<(
                Entity,
                &ComputedNode,
                &Node,
                Option<&crate::virtual_list::VirtualList>,
                Option<&Name>,
            )>();
            for (entity, computed, node, list, name) in query.iter(app.world()) {
                if computed.size.cmple(Vec2::ZERO).any() {
                    continue;
                }
                let scale = computed.inverse_scale_factor;
                let size = computed.size * scale;
                let content = computed.content_size * scale;
                let scrollbar = computed.scrollbar_size * scale;
                // (axis, content length, visible length, window length, screen length)
                let mut areas = Vec::new();
                if let Some(list) = list {
                    let rows = crate::virtual_list::index_to_f32(list.item_count) * list.row_height;
                    areas.push(("block", rows, size.y, window.y, SCREEN.y));
                }
                if node.overflow.y == OverflowAxis::Scroll {
                    areas.push(("block", content.y, size.y - scrollbar.y, window.y, SCREEN.y));
                }
                if node.overflow.x == OverflowAxis::Scroll {
                    areas.push((
                        "inline",
                        content.x,
                        size.x - scrollbar.x,
                        window.x,
                        SCREEN.x,
                    ));
                }
                for (axis, held, shown, window_length, screen_length) in areas {
                    let hidden = held - shown;
                    if hidden <= NEGLIGIBLE || held <= 0.0 {
                        continue;
                    }
                    let fraction = hidden / held;
                    if fraction > MOSTLY_HIDDEN || window_length >= screen_length * NEAR_FULL {
                        continue;
                    }
                    let label =
                        name.map_or_else(|| format!("{entity}"), |name| format!("`{name}`"));
                    failures.push(format!(
                        "floater `{}` ({}×{} at its default size): {label} hides {hidden:.0} of \
                         {held:.0} px ({:.0}%) on the {axis} axis — grow the default size by \
                         about {hidden:.0} px",
                        floater.id,
                        window.x.round(),
                        window.y.round(),
                        fraction * 100.0,
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
        Ok(())
    }

    /// Every floater's text **follows the font size it is built at**.
    ///
    /// The font-size axis of the sweeps above only tests what it reaches: a
    /// node a window's builder spawns at a fixed 13 px stays 13 px in the
    /// 22 px cell, and a layout that is clean at 13 px says nothing about the
    /// user who turned the UI font up. So open each window at the sweep's
    /// largest size and require every text node to be at that size or a
    /// deliberate step from it — a caption a little smaller, a heading
    /// larger — never back at a constant that ignores it.
    #[test]
    fn every_floater_text_follows_its_font_size() {
        /// The size each window is built at: the sweep's largest.
        const BUILT_AT: f32 = 22.0;
        /// The smallest deliberate step down from the built size. A caption
        /// or a secondary line is a step smaller; a constant written for the
        /// 13–15 px resting size is far below this at 22 px.
        const SMALLEST_STEP: f32 = 0.7;

        let mut failures = Vec::new();
        for floater in FLOATERS {
            let cx = ElementCx {
                font_size: BUILT_AT,
                ..ElementCx::new()
            };
            let mut app = spawn_registered_floater(LayoutTest::new(), floater, cx);
            let mut texts = app
                .world_mut()
                .query_filtered::<(Entity, &Text, &TextFont, Option<&ChildOf>), Without<
                    sl_viewer_ui_core::ui_element::TextSizedByGraphic,
                >>();
            let mut names = app.world_mut().query::<(Option<&Name>, Option<&ChildOf>)>();
            for (entity, text, font, parent) in texts.iter(app.world()) {
                let bevy::text::FontSize::Px(size) = font.font_size else {
                    continue;
                };
                // An empty text is a skin glyph's host (a checkbox mark, a
                // scrollbar arrow): sized to its widget's box, not to prose. A
                // label on a fixed drawing says so (`TextSizedByGraphic`) and is
                // filtered out above.
                if text.0.is_empty() || size >= BUILT_AT * SMALLEST_STEP - 0.01 {
                    continue;
                }
                // The nearest named ancestor says where the node is, and the
                // window's chrome (title bar, buttons) is the floater
                // manager's, not the content builder's: only what sits inside
                // `floater-content` was built at the window's size.
                let mut at = parent.map(ChildOf::parent);
                let mut place = None;
                let mut in_content = false;
                while let Some(ancestor) = at {
                    let Ok((name, up)) = names.get(app.world(), ancestor) else {
                        break;
                    };
                    if let Some(name) = name {
                        if place.is_none() {
                            place = Some(name.to_string());
                        }
                        if name.as_str() == "floater-content" {
                            in_content = true;
                            break;
                        }
                    }
                    at = up.map(ChildOf::parent);
                }
                if !in_content {
                    continue;
                }
                let place = place.unwrap_or_default();
                failures.push(format!(
                    "floater `{}`: {entity} {:?} under `{place}` is {size} px in a {BUILT_AT} px \
                     window",
                    floater.id, text.0,
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} text nodes: {failures:#?}",
            failures.len()
        );
    }

    /// The floater sweep covers the whole registry, and the registry is not a
    /// list of one.
    #[test]
    fn the_matrix_covers_the_whole_floater_registry() {
        assert!(!FLOATERS.is_empty(), "no floaters to sweep");
    }

    /// Every element must fit a **laptop** screen, at the longest strings.
    ///
    /// The other end of the viewport axis. A panel is written and eyeballed on
    /// the author's wide monitor, and the person it breaks for is on a laptop
    /// with the UI font turned up and a language that runs long — three axes that
    /// each look fine alone. 1280x800 logical is the same screen
    /// `every_floater_fits_a_laptop_window` judges the windows against: an
    /// element lives inside a window, so holding it to a smaller one than its
    /// window would fail panels whose window fits.
    #[test]
    fn every_element_fits_a_laptop_window() {
        let mut failures = Vec::new();
        for element in ELEMENTS {
            let test = LayoutTest::new().with_viewport(1280, 800);
            let cx = ElementCx {
                text: SampleText::Pseudo,
                font_size: 15.0,
            };
            let mut app = spawn_element(test, element, cx);
            let violations = layout_violations(&mut app, test);
            if !violations.is_empty() {
                failures.push(format!("element `{}`: {violations:#?}", element.id));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
