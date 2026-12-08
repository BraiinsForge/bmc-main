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

//! The Wi-Fi setup's two ways, a switch apart:
//! the list, or a code for another device's browser.
//!
//! [`theme`] holds the look, [`parts`] the pieces,
//! and [`tree`] only arranges them.
//!
//! Paged rather than scrolled: a scroll
//! repaints the whole panel on every step.

mod manual;
mod parts;
mod theme;

#[cfg(test)]
pub(crate) use manual::ManualKey;
pub(super) use manual::{manual_keys, manual_tap, manual_tree};

use bmc_intl::Intl;
use bmc_render::ui::{Justify, Node, PropsData, col, fixed_height, row};
use bmc_system_overlay::WifiScanEntry;

pub(crate) use theme::Theme;

use super::{
    BrowserSetup, FailedJoin, FlowKind, SCREEN_EDGE_INSET, SetupMode, SetupWays, Switch, Tier,
    Uplinks, WifiTap, fixed_width, screen,
};
use crate::icons::DeviceInfoIcons;
use crate::wifi_list::Page;
use theme::{BACKGROUND, Layout};

/// A touch target the screen draws,
/// and the touch key it is drawn under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListKey {
    /// A row, named as the list tells its rows apart.
    Network {
        ssid: String,
        secured: bool,
    },
    Arrow(Arrow),
    Refresh,
    /// The switch's segment for this way.
    Mode(SetupMode),
    /// Anywhere on the failed join's dialog, which a touch closes.
    DismissFailure,
    OtherNetwork,
}

impl ListKey {
    const SECURED_PREFIX: &str = "wifi:network:secured:";
    const OPEN_PREFIX: &str = "wifi:network:open:";
    const PREVIOUS_PAGE: &str = "wifi:page:previous";
    const NEXT_PAGE: &str = "wifi:page:next";
    const REFRESH: &str = "wifi:refresh";
    const ON_DEVICE: &str = "wifi:mode:on-device";
    const IN_BROWSER: &str = "wifi:mode:browser";
    const DISMISS_FAILURE: &str = "wifi:failure:close";
    const OTHER_NETWORK: &str = "wifi:other";

    /// The row `network` is drawn as.
    pub(crate) fn network(network: &WifiScanEntry) -> Self {
        Self::Network {
            ssid: network.ssid.clone(),
            secured: network.secured,
        }
    }

    pub(crate) fn key(&self) -> String {
        match self {
            Self::Network {
                ssid,
                secured: true,
            } => format!("{}{ssid}", Self::SECURED_PREFIX),
            Self::Network {
                ssid,
                secured: false,
            } => format!("{}{ssid}", Self::OPEN_PREFIX),
            Self::Arrow(Arrow::Previous) => Self::PREVIOUS_PAGE.to_owned(),
            Self::Arrow(Arrow::Next) => Self::NEXT_PAGE.to_owned(),
            Self::Refresh => Self::REFRESH.to_owned(),
            Self::Mode(SetupMode::OnDevice) => Self::ON_DEVICE.to_owned(),
            Self::Mode(SetupMode::Browser) => Self::IN_BROWSER.to_owned(),
            Self::DismissFailure => Self::DISMISS_FAILURE.to_owned(),
            Self::OtherNetwork => Self::OTHER_NETWORK.to_owned(),
        }
    }

    /// The target `key` names, if it is one of the screen's.
    pub(super) fn parse(key: &str) -> Option<Self> {
        for (prefix, secured) in [(Self::SECURED_PREFIX, true), (Self::OPEN_PREFIX, false)] {
            if let Some(ssid) = key.strip_prefix(prefix) {
                let ssid = ssid.to_owned();
                return Some(Self::Network { ssid, secured });
            }
        }
        match key {
            Self::PREVIOUS_PAGE => Some(Self::Arrow(Arrow::Previous)),
            Self::NEXT_PAGE => Some(Self::Arrow(Arrow::Next)),
            Self::REFRESH => Some(Self::Refresh),
            Self::ON_DEVICE => Some(Self::Mode(SetupMode::OnDevice)),
            Self::IN_BROWSER => Some(Self::Mode(SetupMode::Browser)),
            Self::DISMISS_FAILURE => Some(Self::DismissFailure),
            Self::OTHER_NETWORK => Some(Self::OtherNetwork),
            _ => None,
        }
    }

    /// What a released touch on it asks for, on the page `shown`.
    /// A row picks the entry shown under it.
    pub(super) fn tap(self, shown: Page<'_>) -> Option<WifiTap> {
        match self {
            Self::Network { .. } => shown
                .networks
                .iter()
                .find(|network| Self::network(network) == self)
                .map(|network| WifiTap::Network { id: network.id }),
            Self::Arrow(arrow) => arrow.target(shown).map(WifiTap::ShowPage),
            Self::Refresh => Some(WifiTap::Refresh),
            Self::Mode(mode) => Some(WifiTap::ShowMode(mode)),
            Self::DismissFailure => Some(WifiTap::DismissFailure),
            Self::OtherNetwork => Some(WifiTap::OtherNetwork),
        }
    }

    /// Every target `page` and the switch may draw.
    pub(super) fn all_on(page: Page<'_>) -> impl Iterator<Item = Self> + '_ {
        let networks = page.networks.iter().map(Self::network);
        let arrows = [Arrow::Previous, Arrow::Next]
            .into_iter()
            .filter(move |arrow| arrow.target(page).is_some())
            .map(Self::Arrow);
        let modes = [SetupMode::OnDevice, SetupMode::Browser].map(Self::Mode);
        networks
            .chain(arrows)
            .chain([Self::Refresh, Self::OtherNetwork])
            .chain(modes)
    }
}

/// A pager arrow, and the page it leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrow {
    Previous,
    Next,
}

impl Arrow {
    /// The page this arrow leads to from `page`, or `None` at the end it points past.
    fn target(self, page: Page<'_>) -> Option<usize> {
        match self {
            Self::Previous => page.previous(),
            Self::Next => page.next(),
        }
    }
}

/// The text of the code that joins a client to the open network `ssid`,
/// in the `WIFI:` form phone cameras offer to join, with the characters
/// that form gives a meaning to escaped in the name.
fn wifi_join_payload(ssid: &str) -> String {
    let mut escaped = String::with_capacity(ssid.len());
    for c in ssid.chars() {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    format!("WIFI:S:{escaped};T:nopass;;")
}

#[expect(
    clippy::too_many_arguments,
    reason = "the formatter, the panel, the flow, the artwork, the page, whether it is refreshing, the ways in, the uplinks, the failed join, the language switch and the press"
)]
pub(super) fn tree(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    icons: &DeviceInfoIcons,
    page: Page<'_>,
    refreshing: bool,
    ways: &SetupWays,
    uplinks: Uplinks,
    failure: Option<&FailedJoin>,
    switch: Option<Switch<'_>>,
    pressed: Option<&str>,
) -> Node {
    let theme = tier.wifi_setup;
    let (browser, shown) = match ways {
        SetupWays::DeviceOnly => (None, None),
        SetupWays::Both { browser, shown } => (Some(browser), Some(*shown)),
    };
    // Over the cable, the browser's way
    // already offers the address.
    let offers_cable = uplinks.ethernet && !matches!(browser, Some(BrowserSetup::OverCable { .. }));
    let mut cable = offers_cable.then(|| parts::cable_hint(intl, theme));
    let on_device = !matches!(
        ways,
        SetupWays::Both {
            shown: SetupMode::Browser,
            ..
        }
    );
    let other = (on_device && matches!(theme.layout, Layout::Stacked))
        .then(|| parts::other_button(intl, theme, icons, pressed));
    let screen_parts = ScreenParts {
        flow: parts::flow(intl, theme, flow_kind),
        // Drawn before the AP is up too,
        // so the switch stays put when it comes.
        mode_switch: parts::switch(
            intl,
            theme,
            icons,
            shown.unwrap_or_default(),
            browser.is_some(),
            pressed,
        ),
        body: match ways {
            SetupWays::Both {
                browser,
                shown: SetupMode::Browser,
            } => {
                // Under the address, so the code can take the footer's height.
                let foot = match theme.layout {
                    Layout::Rail { .. } => None,
                    Layout::Stacked => cable.take(),
                };
                Body::Browser(parts::browser_way(intl, theme, browser, foot))
            }
            SetupWays::DeviceOnly
            | SetupWays::Both {
                shown: SetupMode::OnDevice,
                ..
            } => Body::Device(parts::device_way(
                intl, theme, icons, page, refreshing, pressed,
            )),
        },
        cable,
        other,
        languages: switch,
        dialog: failure.map(|failure| parts::failure_dialog(intl, theme, icons, failure)),
    };
    match theme.layout {
        Layout::Rail { width } => rail_screen(theme, width, screen_parts),
        Layout::Stacked => stacked_screen(tier, theme, screen_parts),
    }
}

/// What the screen shows, for the panel's layout to place.
struct ScreenParts<'a> {
    flow: Node,
    mode_switch: Node,
    cable: Option<Node>,
    /// "Other…" at the foot, where the layout has no title line beside the list for it.
    other: Option<Node>,
    body: Body,
    languages: Option<Switch<'a>>,
    /// Placed over the whole screen, so it takes no room in the flow.
    dialog: Option<Node>,
}

/// The way in use.
enum Body {
    Device(Vec<Node>),
    Browser(Node),
}

fn rail_screen(theme: Theme, width: f32, parts: ScreenParts<'_>) -> Node {
    let languages = parts.languages.map(|switch| {
        row(
            PropsData {
                justify_content: Justify::Center,
                ..PropsData::default()
            },
            [switch.centred_line()],
        )
    });
    let rail = col(
        PropsData {
            width,
            padding: theme.edge,
            gap: theme.band_gap,
            ..PropsData::default()
        },
        [
            Some(parts::band(theme, vec![parts.flow])),
            Some(parts.mode_switch),
            parts.cable,
        ]
        .into_iter()
        .flatten()
        .chain([parts::grow()])
        .chain(languages),
    );
    let body = col(
        PropsData {
            flex: 1.0,
            padding: theme.edge,
            gap: theme.band_gap,
            ..PropsData::default()
        },
        match parts.body {
            Body::Device(nodes) => nodes,
            // An empty top line, so the code starts level with the switch.
            Body::Browser(node) => vec![parts::band(theme, Vec::new()), node],
        },
    );
    row(
        PropsData {
            background: BACKGROUND,
            ..PropsData::default()
        },
        [rail, body].into_iter().chain(parts.dialog),
    )
}

fn stacked_screen(tier: Tier, theme: Theme, parts: ScreenParts<'_>) -> Node {
    let top_line = parts::band(
        theme,
        std::iter::once(parts.flow)
            .chain(parts.languages.map(|switch| switch.line_of(theme.control)))
            .collect(),
    );
    let foot = match (parts.cable, parts.other) {
        (cable, None) => cable,
        (cable, Some(other)) => Some(parts::band(
            theme,
            vec![
                col(
                    PropsData {
                        flex: 1.0,
                        width: 1.0,
                        ..PropsData::default()
                    },
                    cable,
                ),
                other,
            ],
        )),
    };
    stacked_frame(
        tier,
        theme,
        [top_line, parts.mode_switch]
            .into_iter()
            .chain(match parts.body {
                Body::Device(nodes) => nodes,
                Body::Browser(node) => vec![node],
            })
            .chain([parts::grow()])
            .chain(foot),
        parts.dialog,
    )
}

/// A panel too narrow for a rail: one column within the screen's edges, `over` placed over it.
fn stacked_frame(
    tier: Tier,
    theme: Theme,
    content: impl IntoIterator<Item = Node>,
    over: Option<Node>,
) -> Node {
    let column = col(
        PropsData {
            flex: 1.0,
            gap: theme.band_gap,
            ..PropsData::default()
        },
        std::iter::once(fixed_height(theme.edge))
            .chain(content)
            .chain([fixed_height(theme.edge)]),
    );
    screen(
        tier,
        [
            fixed_width(SCREEN_EDGE_INSET),
            column,
            fixed_width(SCREEN_EDGE_INSET),
        ]
        .into_iter()
        .chain(over)
        .collect(),
    )
}

#[cfg(test)]
mod tests;
