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

//! The Deck's Settings app: a header, the category column on the left
//! and the selected category's page beside it.

pub mod alarms;
pub mod clock;
pub mod confirm;
mod network;
pub mod scenes;
pub mod system;
#[cfg(test)]
mod tests;

use bmc_forge_ui::category_item::{self, Selection};
use bmc_forge_ui::motion::RippleSample;
use bmc_forge_ui::spacing::{ROW_GAP, SCREEN_MARGIN};
use bmc_forge_ui::{Availability, CategoryItem, HeaderBar, IconButton, Theme, TypeRole};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{CrossAlign, Node, Span, SvgId, TextOverflow, col, props, row};

use crate::motion::PressedControl;

pub use network::{Connection, NetworkPage, RECONFIGURE_KEY, ReconfigureHint};

use super::CLOSE_KEY;

/// Opens Settings from the main page.
pub const OPEN_KEY: &str = "settings_open";
/// Settings' Back, to the main page.
pub const BACK_KEY: &str = "settings_back";

/// Between Back and the title.
const BACK_GAP: f32 = 20.0;
/// From the pane's edge to its title, in line with the rows' content.
const PANE_TITLE_INSET: f32 = 24.0;

/// Where a request to bmc has got to, as its button and message show it;
/// `F` is what a failure tells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RequestView<F> {
    /// None out, or one out for less time than its pending label waits.
    #[default]
    Idle,
    /// Out long enough for its button to read the pending label.
    Pending,
    /// The last one failed.
    Failed(F),
}

/// Which screen the tray shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Screen {
    #[default]
    Main,
    Settings(Category),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Alarms,
    Scenes,
    Network,
    System,
}

impl Category {
    /// The categories a compositor offers, in the column's order:
    /// Alarms only where it lists alarms, Scenes only where it lists scenes.
    #[must_use]
    pub fn offered(alarms: bool, scenes: bool) -> &'static [Self] {
        match (alarms, scenes) {
            (true, true) => &[Self::Alarms, Self::Scenes, Self::Network, Self::System],
            (true, false) => &[Self::Alarms, Self::Network, Self::System],
            (false, true) => &[Self::Scenes, Self::Network, Self::System],
            (false, false) => &[Self::Network, Self::System],
        }
    }

    /// The touch key of the category's entry in the column.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Alarms => "settings_alarms",
            Self::Scenes => "settings_scenes",
            Self::Network => "settings_network",
            Self::System => "settings_system",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Alarms, Self::Scenes, Self::Network, Self::System]
            .into_iter()
            .find(|category| category.key() == key)
    }

    fn title(self, intl: &Intl) -> String {
        match self {
            Self::Alarms => format_message!(
                intl,
                default_message: "Alarms",
                description: "Settings, the alarms category: its entry in the category list and its page's title",
            ),
            Self::Scenes => format_message!(
                intl,
                default_message: "Scenes",
                description: "Settings, the scenes category: its entry in the category list and its page's title",
            ),
            Self::Network => format_message!(
                intl,
                default_message: "Network",
                description: "Settings, the network category: its entry in the category list and its page's title",
            ),
            Self::System => format_message!(
                intl,
                default_message: "System",
                description: "Settings, the system category: its entry in the category list and its page's title",
            ),
        }
    }
}

/// The library's icons the tray draws, as the renderer registered them.
#[derive(Debug, Clone, Copy, Default)]
pub struct ForgeIcons {
    pub add: Option<SvgId>,
    pub alarm: Option<SvgId>,
    pub back: Option<SvgId>,
    pub chevron_down: Option<SvgId>,
    pub chevron_up: Option<SvgId>,
    pub close: Option<SvgId>,
    pub cog: Option<SvgId>,
    pub delete: Option<SvgId>,
    pub ethernet: Option<SvgId>,
    pub move_down: Option<SvgId>,
    pub move_left: Option<SvgId>,
    pub move_right: Option<SvgId>,
    pub move_to_bottom: Option<SvgId>,
    pub move_to_top: Option<SvgId>,
    pub move_up: Option<SvgId>,
    /// Scenes taking turns, as cards in a carousel.
    pub scenes: Option<SvgId>,
    pub tag: Option<SvgId>,
    pub web: Option<SvgId>,
    pub wifi: Option<SvgId>,
}

/// Everything the Settings screen shows.
#[derive(Debug, Clone, Copy)]
pub struct SettingsScreen<'a> {
    pub intl: &'a Intl,
    pub theme: &'a Theme,
    pub width: f32,
    pub height: f32,
    pub category: Category,
    pub categories: &'a [Category],
    pub icons: ForgeIcons,
    /// The control under the finger and its ripple.
    pub press: Option<&'a PressedControl>,
    pub network: NetworkPage<'a>,
    pub product_name: Option<&'a str>,
    pub alarms: &'a alarms::AlarmData,
    pub alarm_list: &'a alarms::AlarmListView,
    /// The alarm editor, while it is open over the alarm list.
    pub editor: Option<&'a alarms::editor::EditorView>,
    pub scenes: &'a scenes::SceneData,
    pub system: &'a system::SystemView,
    /// The question open over the page, if it asks about this one.
    pub confirm: Option<&'a confirm::ConfirmView>,
}

impl SettingsScreen<'_> {
    #[must_use]
    pub fn view(&self) -> Node {
        if let (Category::Alarms, Some(editor)) = (self.category, self.editor) {
            return alarms::editor::page(self, editor);
        }
        if let (Category::Scenes, Some(editor)) = (self.category, self.scenes.editor.as_ref()) {
            return scenes::editor::page(self, editor);
        }
        let column_width = category_item::WIDTH;
        let pane_width = self.width - 2.0 * SCREEN_MARGIN - column_width - SCREEN_MARGIN;
        let page = col(
            props!(
                width: self.width,
                height: self.height,
                padding: SCREEN_MARGIN,
                gap: SCREEN_MARGIN,
                background: self.theme.scheme.surface,
            ),
            [
                row(
                    props!(gap: SCREEN_MARGIN),
                    [self.title_bar(column_width), self.pane_bar(pane_width)],
                ),
                row(
                    props!(gap: SCREEN_MARGIN),
                    [self.column(), self.pane(pane_width)],
                ),
            ],
        );
        match self.confirm {
            Some(question) if question.question.category() == self.category => {
                confirm::dialog(self, question, page)
            }
            Some(_) | None => page,
        }
    }

    pub(super) fn ripple(&self, key: &str) -> Option<RippleSample> {
        self.press?.ripple_on(key)
    }

    /// Back and "Settings", over the column.
    fn title_bar(&self, width: f32) -> Node {
        let title = format_message!(
            self.intl,
            default_message: "Settings",
            description: "Settings, the title at the top left, beside the Back button",
        );
        let mut style = TypeRole::HEADLINE.style(self.theme.scheme.on_surface);
        style.text_overflow = TextOverflow::Ellipsis;
        row(
            props!(width: width, height: bmc_forge_ui::header_bar::HEIGHT, cross_align: CrossAlign::Center),
            [
                IconButton {
                    icon: self.icons.back,
                    availability: Availability::Enabled,
                    ripple: self.ripple(BACK_KEY),
                    key: BACK_KEY,
                }
                .view(self.theme),
                col(props!(width: BACK_GAP), []),
                TypeRole::HEADLINE.cap_centred(
                    props!(flex: 1),
                    Node::Paragraph {
                        props: props!(),
                        base_style: style,
                        spans: vec![Span::plain(title)],
                    },
                ),
            ],
        )
    }

    /// The selected category's title and Close, over the pane.
    fn pane_bar(&self, width: f32) -> Node {
        let title = self.category.title(self.intl);
        let alarm_action = (self.category == Category::Alarms)
            .then(|| alarms::header_action(self))
            .flatten();
        let scene_actions = if self.category == Category::Scenes {
            scenes::header_actions(self)
        } else {
            Vec::new()
        };
        let actions: Vec<_> = match self.category {
            Category::Alarms => alarm_action
                .as_ref()
                .map(|action| action.button(self))
                .into_iter()
                .collect(),
            Category::Scenes => scene_actions
                .iter()
                .map(|action| action.button(self))
                .collect(),
            Category::Network | Category::System => Vec::new(),
        };
        row(
            props!(width: width),
            [
                col(props!(width: PANE_TITLE_INSET), []),
                HeaderBar {
                    back: None,
                    title: &title,
                    actions: &actions,
                    close: IconButton {
                        icon: self.icons.close,
                        availability: Availability::Enabled,
                        ripple: self.ripple(CLOSE_KEY),
                        key: CLOSE_KEY,
                    },
                    width: width - PANE_TITLE_INSET,
                }
                .view(self.theme),
            ],
        )
    }

    fn column(&self) -> Node {
        let entries: Vec<(Category, String, Option<String>)> = self
            .categories
            .iter()
            .map(|&category| (category, category.title(self.intl), self.summary(category)))
            .collect();
        col(
            props!(gap: ROW_GAP),
            entries.iter().map(|(category, title, summary)| {
                CategoryItem {
                    icon: self.category_icon(*category),
                    title,
                    supporting: summary.as_deref(),
                    selection: if *category == self.category {
                        Selection::Selected
                    } else {
                        Selection::Unselected
                    },
                    ripple: self.ripple(category.key()),
                    key: category.key(),
                }
                .view(self.theme)
            }),
        )
    }

    fn category_icon(&self, category: Category) -> Option<SvgId> {
        match category {
            Category::Alarms => self.icons.alarm,
            Category::Scenes => self.icons.scenes,
            Category::Network => self.icons.wifi,
            Category::System => self.icons.cog,
        }
    }

    /// The line under a category's title in the column.
    fn summary(&self, category: Category) -> Option<String> {
        match category {
            Category::Alarms => alarms::summary(self),
            Category::Scenes => scenes::summary(self),
            Category::Network => Some(self.network.connection.name(self.intl)),
            Category::System => None,
        }
    }

    fn pane(&self, width: f32) -> Node {
        match self.category {
            Category::Alarms => alarms::page(self, width),
            Category::Scenes => scenes::page(self, width),
            Category::Network => self.network.view(self, width),
            Category::System => system::page(self, width),
        }
    }
}
