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
//! so the host lays the pill out and the press is drawn in canvases laid over it:
//! one over the whole pill for the ripple, and one pinned to each end for its corner masks.

use bmc_ui::{Color, CrossAlign, Node, SvgId, canvas, props, row, text, typography};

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
        let (fill, content, ripple_sample) = match (self.availability, self.emphasis) {
            (Availability::Enabled, Emphasis::Tonal) => (
                scheme.surface_container_highest,
                scheme.on_surface,
                self.ripple,
            ),
            (Availability::Enabled, Emphasis::Filled) => (
                theme.accent.primary_container,
                theme.accent.on_primary_container,
                self.ripple,
            ),
            (Availability::Disabled, _) => (
                Scheme::faded_over(backdrop, scheme.on_surface, DISABLED_BODY),
                Scheme::faded_over(backdrop, scheme.on_surface, DISABLED_LABEL),
                None,
            ),
        };
        let mut children = Vec::new();
        if let Some(icon) = self.icon {
            children.push(space(LEADING_PADDING_BESIDE_ICON));
            children.push(icon_slot(Some(icon), ICON_SIZE, content));
            children.push(space(ICON_GAP));
        } else {
            children.push(space(PADDING));
        }
        children.push(words(self.pending.unwrap_or(self.label), content));
        children.push(space(PADDING));
        if let Some(sample) = ripple_sample {
            children.extend(press(sample, theme, backdrop));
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

/// The ripple over the pill, then the masks at its two ends in `backdrop`.
/// Each pinned canvas is one end wide and draws the masks of a pill two ends wide,
/// so only that end's masks fall inside it.
fn press(sample: RippleSample, theme: &Theme, backdrop: Color) -> [Node; 3] {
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
    [
        canvas(over_the_whole(), [ripple(sample, theme)]),
        canvas(
            props!(inset_top: 0.0, inset_left: 0.0, width: radius, height: HEIGHT),
            end(0.0),
        ),
        canvas(
            props!(inset_top: 0.0, inset_right: 0.0, width: radius, height: HEIGHT),
            end(-radius),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use bmc_ui::{Color, Node, PropsData, interaction_keys};

    use super::{Emphasis, HEIGHT, ICON_SIZE, PillButton};
    use crate::Theme;
    use crate::contrast::wcag_ratio;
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
}
