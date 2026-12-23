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

//! A page's top bar: Back if the page has a parent, its title, any actions right beside the title,
//! and Close at the right end.
//!
//! It spans the width it is given.

use bmc_ui::{CrossAlign, Node, Span, col, props, row};

use crate::layout::line;
use crate::{IconButton, PillButton, Theme, TypeRole, icon_button};

/// As tall as the buttons it holds.
pub const HEIGHT: f32 = icon_button::SIZE;
const BACK_GAP: f32 = 20.0;
const ACTION_GAP: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeaderBar<'a> {
    pub back: Option<IconButton<'a>>,
    pub title: &'a str,
    /// Beside the title, in order.
    pub actions: &'a [PillButton<'a>],
    pub close: IconButton<'a>,
    pub width: f32,
}

impl HeaderBar<'_> {
    #[must_use]
    pub fn view(&self, theme: &Theme) -> Node {
        // Gaps, not spacers: an overflowing row shrinks an empty spacer along with the title.
        let mut words = vec![TypeRole::HEADLINE.cap_centred(
            props!(),
            line(
                TypeRole::HEADLINE.style(theme.scheme.on_surface),
                vec![Span::plain(self.title)],
            ),
        )];
        words.extend(self.actions.iter().map(|action| action.view(theme)));
        words.push(col(props!(flex: 1), []));
        let mut children: Vec<Node> = self.back.map(|back| back.view(theme)).into_iter().collect();
        children.push(row(
            props!(flex: 1, gap: ACTION_GAP, cross_align: CrossAlign::Center),
            words,
        ));
        children.push(self.close.view(theme));
        row(
            props!(width: self.width, height: HEIGHT, gap: BACK_GAP, cross_align: CrossAlign::Center),
            children,
        )
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::interaction_keys;

    use super::HeaderBar;
    use crate::state::Availability;
    use crate::test_support::paragraphs;
    use crate::{IconButton, PillButton, Theme};

    fn button(key: &'static str) -> IconButton<'static> {
        IconButton {
            icon: None,
            availability: Availability::Enabled,
            ripple: None,
            key,
        }
    }

    const ADD_ALARM: [PillButton<'static>; 1] = [PillButton::new("Add alarm", "add-alarm")];

    fn bar(back: bool, action: bool) -> HeaderBar<'static> {
        HeaderBar {
            back: back.then(|| button("back")),
            title: "Alarms",
            actions: if action { &ADD_ALARM } else { &[] },
            close: button("close"),
            width: 1232.0,
        }
    }

    #[test]
    fn a_sub_page_reads_back_title_action_close_from_the_left() {
        let node = bar(true, true).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["back", "add-alarm", "close"]);
    }

    #[test]
    fn actions_follow_the_title_in_order() {
        let actions = [
            PillButton::new("New scene", "new"),
            PillButton::new("Reorder", "reorder"),
        ];
        let node = HeaderBar {
            actions: &actions,
            ..bar(false, false)
        }
        .view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["new", "reorder", "close"]);
    }

    #[test]
    fn a_top_page_has_no_back() {
        let node = bar(false, false).view(&Theme::default());
        assert_eq!(interaction_keys(&node), ["close"]);
    }

    #[test]
    fn the_title_comes_before_the_action() {
        let node = bar(true, true).view(&Theme::default());
        let texts: Vec<String> = paragraphs(&node)
            .into_iter()
            .flat_map(|(_, spans)| spans.into_iter().map(|span| span.text))
            .collect();
        assert_eq!(texts.first().map(String::as_str), Some("Alarms"));
    }
}
