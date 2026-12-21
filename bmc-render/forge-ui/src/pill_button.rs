// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! A pill-shaped button with a label and an optional leading icon, such as Settings or Add alarm.
//!
//! Its width follows the localised label, which only the host can measure,
//! so the host lays the pill out and what changes over it is drawn in layers laid over it:
//! a progress fill sharing the pill's width, a canvas over the whole pill for the ripple,
//! and one pinned to each end for the corner masks that cut both to the pill's shape.

use bmc_ui::{Color, CrossAlign, Node, SvgId, canvas, col, props, row, text, typography};

use crate::layout::{hit_area, icon_slot, over_the_whole, space};
use crate::motion::RippleSample;
use crate::paint::{corner_masks, ripple};
use crate::shape::{Radii, pill};
use crate::state::Availability;
use crate::{Scheme, Theme, TypeRole};

pub const HEIGHT: f32 = 48.0;
const ICON_SIZE: f32 = 24.0;
const ICON_GAP: f32 = 8.0;
const LEADING_PADDING_BESIDE_ICON: f32 = 20.0;
const PADDING: f32 = 24.0;
/// How much of `on_surface` a disabled pill's body shows over what the pill lies on,
/// so it keeps a body a step above a dialog's panel as well as above the screen.
const DISABLED_BODY: f32 = 0.12;
/// How much of `on_surface` a disabled pill's label shows over what the pill lies on.
const DISABLED_LABEL: f32 = 0.38;
/// How much of the label's colour the progress fill shows over the body:
/// at least 1.5:1 against the body, so a full fill is told from an empty one,
/// while the label keeps 4.5:1 over it on either emphasis.
const PROGRESS_FILL: f32 = 0.25;

/// How strongly a button stands out from the buttons beside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emphasis {
    /// The grey pill most buttons are.
    #[default]
    Tonal,
    /// In the accent, for the one action a dialog confirms.
    Filled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillButton<'a> {
    /// Before the label; `None` for the label alone.
    pub icon: Option<SvgId>,
    pub label: &'a str,
    pub emphasis: Emphasis,
    /// Read in place of `label` while the button's request is out, such as "Deleting…".
    pub pending: Option<&'a str>,
    pub availability: Availability,
    /// The press under the finger. A disabled button shows none.
    pub ripple: Option<RippleSample>,
    /// How far a deadline has run, filling that share of the width from the leading end,
    /// clamped to 0 to 1; `None` draws no fill. A disabled button shows none.
    pub progress: Option<f32>,
    pub key: &'a str,
}

impl<'a> PillButton<'a> {
    /// Creates a tonal, enabled button reading `label`, with no icon, answering to `key`.
    #[must_use]
    pub const fn new(label: &'a str, key: &'a str) -> Self {
        Self {
            icon: None,
            label,
            emphasis: Emphasis::Tonal,
            pending: None,
            availability: Availability::Enabled,
            ripple: None,
            progress: None,
            key,
        }
    }
}

impl PillButton<'_> {
    /// The button on the screen's surface.
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        self.view_on(theme, theme.scheme.surface)
    }

    /// The button on `backdrop`, such as a dialog's container,
    /// which the press's corner masks are painted in.
    #[must_use]
    pub fn view_on(&self, theme: &Theme, backdrop: Color) -> Node {
        let scheme = &theme.scheme;
        let (fill, content, ripple_sample, progress) = match (self.availability, self.emphasis) {
            (Availability::Enabled, Emphasis::Tonal) => (
                scheme.surface_container_highest,
                scheme.on_surface,
                self.ripple,
                self.progress,
            ),
            (Availability::Enabled, Emphasis::Filled) => (
                theme.accent.primary_container,
                theme.accent.on_primary_container,
                self.ripple,
                self.progress,
            ),
            (Availability::Disabled, _) => (
                Scheme::faded_over(backdrop, scheme.on_surface, DISABLED_BODY),
                Scheme::faded_over(backdrop, scheme.on_surface, DISABLED_LABEL),
                None,
                None,
            ),
        };
        let mut children = Vec::new();
        let fill_share = progress.map_or(0.0, |share| share.clamp(0.0, 1.0));
        if fill_share > 0.0 {
            children.push(progress_fill(fill_share, fill, content));
        }
        if let Some(icon) = self.icon {
            children.push(space(LEADING_PADDING_BESIDE_ICON));
            children.push(icon_slot(Some(icon), ICON_SIZE, content));
            children.push(space(ICON_GAP));
        } else {
            children.push(space(PADDING));
        }
        children.push(words(self.pending.unwrap_or(self.label), content));
        children.push(space(PADDING));
        if fill_share > 0.0 || ripple_sample.is_some() {
            children.extend(press(ripple_sample, theme, backdrop));
        }
        children.push(hit_area(self.key));
        row(
            props!(
                height: HEIGHT,
                background: fill,
                border_radius: pill(HEIGHT),
                cross_align: CrossAlign::Center,
            ),
            children,
        )
    }
}

fn words(label: &str, color: Color) -> Node {
    text(typography::unbroken(label), TypeRole::LABEL.style(color))
}

/// The first `share` of the pill's width, drawn first so the label lies over it, in `content` tinted over the body `fill`.
/// The host splits the width between the two parts by their `flex` weights,
/// as the pill's own width is known only after it lays the label out.
fn progress_fill(share: f32, fill: Color, content: Color) -> Node {
    let tint = Scheme::faded_over(fill, content, PROGRESS_FILL);
    let mut parts = vec![col(props!(flex: share, background: tint), [])];
    if share < 1.0 {
        parts.push(col(props!(flex: 1.0 - share), []));
    }
    row(over_the_whole(), parts)
}

/// The ripple, if any, over the pill, then the masks at its two ends in `backdrop`.
/// Each pinned canvas is one end wide and draws the masks of a pill two ends wide,
/// so only that end's masks fall inside it.
fn press(sample: Option<RippleSample>, theme: &Theme, backdrop: Color) -> Vec<Node> {
    let radius = pill(HEIGHT);
    let end = |origin_x| {
        corner_masks(
            (origin_x, 0.0),
            2.0 * radius,
            HEIGHT,
            Radii::new(radius),
            backdrop,
        )
    };
    let mut layers = Vec::new();
    if let Some(sample) = sample {
        layers.push(canvas(over_the_whole(), [ripple(sample, theme)]));
    }
    layers.extend([
        canvas(
            props!(inset_top: 0.0, inset_left: 0.0, width: radius, height: HEIGHT),
            end(0.0),
        ),
        canvas(
            props!(inset_top: 0.0, inset_right: 0.0, width: radius, height: HEIGHT),
            end(-radius),
        ),
    ]);
    layers
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Color, Node, PropsData, interaction_keys};

    use super::{Emphasis, HEIGHT, ICON_SIZE, PROGRESS_FILL, PillButton};
    use crate::Scheme;
    use crate::Theme;
    use crate::contrast::wcag_ratio;
    use crate::layout::over_the_whole;
    use crate::motion::RippleSample;
    use crate::shape::pill;
    use crate::state::Availability;
    use crate::test_support::{canvases, mask_count, mask_count_in, paragraphs};

    const RIPPLE: RippleSample = RippleSample {
        x: 30.0,
        y: 20.0,
        radius: 40.0,
        opacity: 1.0,
    };

    fn button(availability: Availability, ripple: Option<RippleSample>) -> PillButton<'static> {
        PillButton {
            availability,
            ripple,
            ..PillButton::new("Settings", "settings")
        }
    }

    fn background(node: &Node) -> Color {
        let Node::Row(props, _) = node else {
            panic!("a pill is a row the host lays out");
        };
        props.background
    }

    fn label(node: &Node) -> String {
        let (_, spans) = paragraphs(node)
            .into_iter()
            .next()
            .expect("BUG: a pill has a label");
        spans.into_iter().map(|span| span.text).collect()
    }

    #[test]
    fn a_pill_at_rest_leaves_its_round_ends_unmasked() {
        let node = button(Availability::Enabled, None).view(&Theme::default());
        assert_eq!(mask_count(&node), 0);
    }

    #[test]
    fn a_pressed_pill_masks_both_ends() {
        let node = button(Availability::Enabled, Some(RIPPLE)).view(&Theme::default());
        // The ripple's canvas lies over the whole pill: only an end's canvas is one rounding wide.
        let pinned = |side: fn(&PropsData) -> f32| {
            canvases(&node).into_iter().any(|(props, draws)| {
                side(&props) == 0.0
                    && (props.width - pill(HEIGHT)).abs() < f32::EPSILON
                    && !draws.is_empty()
            })
        };
        assert!(pinned(|props| props.inset_left), "the left end is masked");
        assert!(pinned(|props| props.inset_right), "the right end is masked");
    }

    #[test]
    fn a_disabled_pill_never_ripples() {
        let node = button(Availability::Disabled, Some(RIPPLE)).view(&Theme::default());
        assert_eq!(mask_count(&node), 0);
        assert!(
            canvases(&node).iter().all(|(_, draws)| draws.is_empty()),
            "nothing is drawn over a disabled pill"
        );
    }

    #[test]
    fn the_label_sizes_the_pill() {
        let node = button(Availability::Enabled, None).view(&Theme::default());
        let Node::Row(props, _) = node else {
            panic!("a pill is a row the host lays out");
        };
        assert_eq!(props.width, 0.0, "no fixed width");
    }

    #[test]
    fn the_whole_pill_answers_to_its_key() {
        let node = button(Availability::Enabled, None).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["settings"]);
    }

    #[test]
    fn a_filled_pill_lies_in_the_accent() {
        let theme = Theme::default();
        let filled = PillButton {
            emphasis: Emphasis::Filled,
            ..button(Availability::Enabled, None)
        };
        assert_eq!(
            background(&filled.view(&theme)),
            theme.accent.primary_container
        );
    }

    #[test]
    fn a_disabled_filled_pill_greys_out_like_a_tonal_one() {
        let theme = Theme::default();
        let filled = PillButton {
            emphasis: Emphasis::Filled,
            ..button(Availability::Disabled, None)
        };
        let tonal = button(Availability::Disabled, None);
        assert_eq!(
            background(&filled.view(&theme)),
            background(&tonal.view(&theme))
        );
    }

    #[test]
    fn a_disabled_pill_in_a_dialog_keeps_a_body_above_the_panel() {
        let theme = Theme::default();
        let panel = theme.scheme.surface_container;
        let node = button(Availability::Disabled, None).view_on(&theme, panel);
        let ratio = wcag_ratio(background(&node), panel);
        assert!(
            ratio >= 1.3,
            "a body at {ratio:.2}:1 vanishes into the panel"
        );
    }

    #[test]
    fn a_pending_pill_reads_its_pending_label() {
        let pending = PillButton {
            pending: Some("Deleting…"),
            ..button(Availability::Enabled, None)
        };
        assert_eq!(label(&pending.view(&Theme::default())), "Deleting…");
    }

    #[test]
    fn a_pill_reads_its_label_when_nothing_is_pending() {
        let node = button(Availability::Enabled, None).view(&Theme::default());
        assert_eq!(label(&node), "Settings");
    }

    #[test]
    fn a_pressed_pill_on_a_backdrop_masks_its_ends_in_that_colour() {
        let theme = Theme::default();
        let container = theme.scheme.surface_container;
        let node = button(Availability::Enabled, Some(RIPPLE)).view_on(&theme, container);
        assert_eq!(mask_count(&node), 0, "no mask in the screen's surface");
        assert!(mask_count_in(&node, container) > 0);
    }

    #[test]
    fn a_pill_whose_icon_is_missing_leaves_no_room_for_it() {
        let icon_slots = |button: PillButton<'_>| {
            canvases(&button.view(&Theme::default()))
                .into_iter()
                .filter(|(props, _)| props.width == ICON_SIZE && props.height == ICON_SIZE)
                .count()
        };
        let with_icon = PillButton {
            icon: bmc_ui::SvgId::from_wire(1),
            ..button(Availability::Enabled, None)
        };
        assert_eq!(icon_slots(with_icon), 1);
        assert_eq!(icon_slots(button(Availability::Enabled, None)), 0);
    }

    /// The pill's children that lie over it as rows, which the progress fill is the only one of.
    fn fill_rows(node: &Node) -> Vec<(&PropsData, &Vec<Node>)> {
        let Node::Row(_, children) = node else {
            panic!("a pill is a row the host lays out");
        };
        children
            .iter()
            .filter_map(|child| {
                if let Node::Row(props, parts) = child {
                    Some((props, parts))
                } else {
                    None
                }
            })
            .collect()
    }

    fn weights(parts: &[Node]) -> Vec<f32> {
        parts
            .iter()
            .map(|part| {
                let Node::Column(props, _) = part else {
                    panic!("a part of the fill is a column");
                };
                props.flex
            })
            .collect()
    }

    fn with_progress(progress: Option<f32>, emphasis: Emphasis) -> PillButton<'static> {
        PillButton {
            emphasis,
            progress,
            ..button(Availability::Enabled, None)
        }
    }

    #[test]
    fn no_progress_draws_as_before() {
        let node = with_progress(None, Emphasis::Tonal).view(&Theme::default());
        let Node::Row(_, children) = &node else {
            panic!("a pill is a row the host lays out");
        };
        // The leading space, the label, the trailing space and the hit area.
        assert_eq!(children.len(), 4);
        assert!(fill_rows(&node).is_empty());
        assert_eq!(mask_count(&node), 0);
    }

    #[test]
    fn progress_fills_that_share_of_the_width() {
        let node = with_progress(Some(0.25), Emphasis::Tonal).view(&Theme::default());
        let rows = fill_rows(&node);
        let [(_, parts)] = rows.as_slice() else {
            panic!("one fill");
        };
        let [fill, rest] = weights(parts)[..] else {
            panic!("a fill and what is left");
        };
        assert!((fill / (fill + rest) - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn the_fill_spans_the_whole_pill_beside_an_icon() {
        let node = PillButton {
            icon: bmc_ui::SvgId::from_wire(1),
            ..with_progress(Some(0.25), Emphasis::Tonal)
        }
        .view(&Theme::default());
        let rows = fill_rows(&node);
        let [(props, parts)] = rows.as_slice() else {
            panic!("one fill");
        };
        let whole = over_the_whole();
        assert_eq!(
            [
                props.inset_top,
                props.inset_right,
                props.inset_bottom,
                props.inset_left
            ],
            [
                whole.inset_top,
                whole.inset_right,
                whole.inset_bottom,
                whole.inset_left
            ],
            "out of the padded flow, over the whole pill"
        );
        let [fill, rest] = weights(parts)[..] else {
            panic!("a fill and what is left");
        };
        assert!((fill / (fill + rest) - 0.25).abs() < f32::EPSILON);
    }

    #[test]
    fn the_fill_is_drawn_before_the_label_so_the_label_lies_over_it() {
        let node = with_progress(Some(0.5), Emphasis::Tonal).view(&Theme::default());
        let Node::Row(_, children) = &node else {
            panic!("a pill is a row the host lays out");
        };
        assert!(matches!(children.first(), Some(Node::Row(..))));
    }

    #[test]
    fn progress_is_clamped() {
        let theme = Theme::default();
        let over = with_progress(Some(1.5), Emphasis::Tonal).view(&theme);
        let rows = fill_rows(&over);
        let [(_, parts)] = rows.as_slice() else {
            panic!("one fill");
        };
        assert_eq!(weights(parts), [1.0], "the whole width");
        let under = with_progress(Some(-1.0), Emphasis::Tonal).view(&theme);
        assert!(fill_rows(&under).is_empty());
    }

    #[test]
    fn a_pill_with_progress_masks_its_ends_without_a_ripple() {
        let theme = Theme::default();
        let node = with_progress(Some(0.5), Emphasis::Tonal)
            .view_on(&theme, theme.scheme.surface_container);
        assert!(mask_count_in(&node, theme.scheme.surface_container) > 0);
        let ripples = crate::test_support::ripples_in(&node);
        assert!(ripples.is_empty(), "nothing presses the pill");
    }

    #[test]
    fn a_disabled_pill_shows_no_progress() {
        let node = PillButton {
            progress: Some(0.5),
            ..button(Availability::Disabled, None)
        }
        .view(&Theme::default());
        assert!(fill_rows(&node).is_empty());
    }

    #[test]
    fn the_label_stays_readable_over_the_fill() {
        let theme = Theme::default();
        let cases = [
            (
                theme.scheme.surface_container_highest,
                theme.scheme.on_surface,
            ),
            (
                theme.accent.primary_container,
                theme.accent.on_primary_container,
            ),
        ];
        for (body, label) in cases {
            let filled = Scheme::faded_over(body, label, PROGRESS_FILL);
            let ratio = wcag_ratio(label, filled);
            assert!(ratio >= 4.5, "a label at {ratio:.2}:1 over the fill");
            assert!(
                wcag_ratio(body, filled) >= 1.5,
                "a full fill is told from an empty one"
            );
        }
    }
}
