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

//! The Deck's main page: the sliders, the quick tiles, the address QR and the way into Settings.

#[cfg(test)]
mod tests;

use bmc_forge_ui::icons::IconPair;
use bmc_forge_ui::motion::RippleSample;
use bmc_forge_ui::slider::Grip;
use bmc_forge_ui::spacing::{BLOCK_GAP, SCREEN_MARGIN};
use bmc_forge_ui::toggle_tile::{Status, TileFeedback};
use bmc_forge_ui::{
    Availability, IconButton, NavTile, PillButton, QrCard, Slider, Theme, Toggle, ToggleTile,
    TypeRole,
};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{CrossAlign, Node, Span, SvgId, TextOverflow, col, props, row};

use super::settings::{Connection, ForgeIcons, OPEN_KEY};
use super::{BRIGHTNESS_SLIDER_KEY, CLOSE_KEY, NIGHT_MODE_KEY, NO_DATA_PLACEHOLDER};
use crate::motion::PressedControl;
use crate::ui::parts::{line, setup_badge};

/// The volume slider's touch key.
pub const VOLUME_SLIDER_KEY: &str = "volume_slider";
/// The Alarms tile, which opens Settings on its alarms.
pub const ALARMS_KEY: &str = "main_alarms";

/// One of the main page's sliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainSlider {
    Volume,
    Brightness,
}

impl MainSlider {
    pub const ALL: [Self; 2] = [Self::Volume, Self::Brightness];

    /// Its touch key.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Volume => VOLUME_SLIDER_KEY,
            Self::Brightness => crate::ui::BRIGHTNESS_SLIDER_KEY,
        }
    }
}

/// Each slider's and each tile's width.
const CELL_WIDTH: f32 = 400.0;
/// Where the right column starts: a margin after the two cells and the gap between them.
const COLUMN_X: f32 = SCREEN_MARGIN + CELL_WIDTH + BLOCK_GAP + CELL_WIDTH + SCREEN_MARGIN;
const QR_SIZE: f32 = 168.0;
/// Between the QR and the info lines under it.
const QR_GAP: f32 = 40.0;
const INFO_ICON: f32 = 24.0;
const INFO_LINE_HEIGHT: f32 = 42.0;
/// Between an info line's icon and its text.
const INFO_ICON_GAP: f32 = 16.0;
const SETUP_BADGE_SIZE: u32 = 18;

/// The night-mode tile: on or off, which way it is turning, and when it switches next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NightTile<'a> {
    pub state: Toggle,
    /// The request is out and has taken long enough to say so.
    pub pending: bool,
    /// "HH:MM" of the next switch, `None` without a schedule.
    pub next_switch: Option<&'a str>,
}

/// The tile that opens the alarm list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlarmsTile<'a> {
    /// The second line, such as when the next alarm rings.
    pub detail: Option<&'a str>,
}

/// The icons the main page draws.
#[derive(Debug, Clone, Copy, Default)]
pub struct MainIcons {
    pub forge: ForgeIcons,
    pub brightness: Option<SvgId>,
    pub chevron: Option<SvgId>,
    pub night: Option<SvgId>,
    pub volume: Option<SvgId>,
}

/// Everything the main page shows.
#[derive(Debug, Clone, Copy)]
pub struct MainPage<'a> {
    pub intl: &'a Intl,
    pub theme: &'a Theme,
    pub width: f32,
    pub height: f32,
    pub icons: MainIcons,
    /// `None` where the compositor has no volume.
    pub volume: Option<u8>,
    /// `None` where the compositor has no brightness.
    pub brightness: Option<u8>,
    /// The slider under the finger.
    pub dragging: Option<MainSlider>,
    pub night: Option<NightTile<'a>>,
    /// `None` on a device without alarms.
    pub alarms: Option<AlarmsTile<'a>>,
    pub connection: Connection<'a>,
    pub ip: Option<&'a str>,
    pub hostname: Option<&'a str>,
    /// The control under the finger and its ripple.
    pub press: Option<&'a PressedControl>,
}

impl MainPage<'_> {
    #[must_use]
    pub fn view(&self) -> Node {
        let mut children = vec![self.sliders(), self.tiles(), self.top_right()];
        children.push(match self.connection {
            Connection::Setup(ap_ssid) => self.setup_column(ap_ssid),
            Connection::Wifi(_) | Connection::Cable => self.address_column(),
        });
        col(
            props!(
                width: self.width,
                height: self.height,
                background: self.theme.scheme.surface,
            ),
            children,
        )
    }

    fn ripple(&self, key: &str) -> Option<RippleSample> {
        self.press?.ripple_on(key)
    }

    fn grip(&self, slider: MainSlider) -> Grip {
        if self.dragging == Some(slider) {
            Grip::Dragging
        } else {
            Grip::Idle
        }
    }

    fn sliders(&self) -> Node {
        let mut sliders = Vec::new();
        if let Some(volume) = self.volume {
            sliders.push(
                Slider {
                    icon: self.icons.volume,
                    value: f32::from(volume) / 100.0,
                    readout: Some(u16::from(volume)),
                    grip: self.grip(MainSlider::Volume),
                    availability: Availability::Enabled,
                    key: VOLUME_SLIDER_KEY,
                    width: CELL_WIDTH,
                }
                .view(self.theme),
            );
        }
        if let Some(brightness) = self.brightness {
            sliders.push(
                Slider {
                    icon: self.icons.brightness,
                    value: crate::ui::brightness_fraction(brightness),
                    readout: Some(u16::from(brightness)),
                    grip: self.grip(MainSlider::Brightness),
                    availability: Availability::Enabled,
                    key: BRIGHTNESS_SLIDER_KEY,
                    width: CELL_WIDTH,
                }
                .view(self.theme),
            );
        }
        row(
            props!(inset_top: SCREEN_MARGIN, inset_left: SCREEN_MARGIN, gap: BLOCK_GAP),
            sliders,
        )
    }

    fn tiles(&self) -> Node {
        let mut tiles = Vec::new();
        if let Some(night) = self.night {
            let words = night_words(self.intl, night);
            tiles.push(
                ToggleTile {
                    icons: IconPair::from_icon(self.icons.night),
                    title: &words.title,
                    state: night.state,
                    status: Status::Plain(&words.status),
                    detail: words.detail.as_deref(),
                    availability: Availability::Enabled,
                    feedback: TileFeedback {
                        ripple: self.ripple(NIGHT_MODE_KEY),
                        ..TileFeedback::default()
                    },
                    key: NIGHT_MODE_KEY,
                    width: CELL_WIDTH,
                }
                .view(self.theme),
            );
        }
        let alarms_title = format_message!(
            self.intl,
            default_message: "Alarms",
            description: "Settings tray main page, the title of the tile that opens the alarm list",
        );
        if let Some(alarms) = self.alarms {
            tiles.push(
                NavTile {
                    icon: self.icons.forge.alarm,
                    chevron: self.icons.chevron,
                    title: &alarms_title,
                    supporting: alarms.detail,
                    ripple: self.ripple(ALARMS_KEY),
                    key: ALARMS_KEY,
                    width: CELL_WIDTH,
                }
                .view(self.theme),
            );
        }
        let tiles_top = SCREEN_MARGIN + bmc_forge_ui::slider::HEIGHT + SCREEN_MARGIN;
        row(
            props!(inset_top: tiles_top, inset_left: SCREEN_MARGIN, gap: BLOCK_GAP),
            tiles,
        )
    }

    /// Settings and Close.
    fn top_right(&self) -> Node {
        let settings = format_message!(
            self.intl,
            default_message: "Settings",
            description: "Settings tray, the button at the top of the main page that opens Settings",
        );
        row(
            props!(
                inset_top: SCREEN_MARGIN,
                inset_right: SCREEN_MARGIN,
                gap: BLOCK_GAP,
                cross_align: CrossAlign::Center,
            ),
            [
                PillButton {
                    icon: self.icons.forge.cog,
                    ripple: self.ripple(OPEN_KEY),
                    ..PillButton::new(&settings, OPEN_KEY)
                }
                .view(self.theme),
                IconButton {
                    icon: self.icons.forge.close,
                    availability: Availability::Enabled,
                    ripple: self.ripple(CLOSE_KEY),
                    key: CLOSE_KEY,
                }
                .view(self.theme),
            ],
        )
    }

    /// The right column's frame: under the top row, from the cells' end to the margin.
    fn column(&self, children: Vec<Node>, cross_align: CrossAlign) -> Node {
        let top_row = bmc_forge_ui::pill_button::HEIGHT.max(bmc_forge_ui::icon_button::SIZE);
        let top = SCREEN_MARGIN + top_row + SCREEN_MARGIN;
        col(
            props!(
                inset_top: top,
                inset_left: COLUMN_X,
                width: self.column_width(),
                cross_align: cross_align,
            ),
            children,
        )
    }

    fn column_width(&self) -> f32 {
        self.width - COLUMN_X - SCREEN_MARGIN
    }

    /// The QR that opens the web app, and the addresses under it.
    fn address_column(&self) -> Node {
        let url = self.ip.map(|ip| format!("http://{ip}"));
        let mut children = vec![
            QrCard {
                payload: url.as_deref(),
                size: QR_SIZE,
            }
            .view(self.theme),
            col(props!(height: QR_GAP), []),
        ];
        let network = self.connection.name(self.intl);
        children.push(col(
            props!(),
            [
                self.info_line(self.icons.forge.web, self.ip.unwrap_or(NO_DATA_PLACEHOLDER)),
                self.info_line(
                    self.icons.forge.tag,
                    self.hostname.unwrap_or(NO_DATA_PLACEHOLDER),
                ),
                self.info_line(self.connection.icon(&self.icons.forge), &network),
            ],
        ));
        self.column(children, CrossAlign::Center)
    }

    fn info_line(&self, icon: Option<SvgId>, text: &str) -> Node {
        let scheme = &self.theme.scheme;
        row(
            props!(height: INFO_LINE_HEIGHT, gap: INFO_ICON_GAP, cross_align: CrossAlign::Center),
            [
                bmc_render::ui::canvas(
                    props!(width: INFO_ICON, height: INFO_ICON),
                    [bmc_render::ui::Draw::svg_id(
                        0.0,
                        0.0,
                        INFO_ICON,
                        INFO_ICON,
                        icon,
                        scheme.on_surface_variant,
                    )],
                ),
                line(TypeRole::BODY.style(scheme.on_surface), text),
            ],
        )
    }

    /// Setup mode's guidance in place of the addresses: join the setup network, then open its page.
    fn setup_column(&self, ap_ssid: &str) -> Node {
        let scheme = &self.theme.scheme;
        let join = format_message!(
            self.intl,
            default_message: "Join this Wi-Fi from your phone",
            description: "Settings tray main page in Wi-Fi setup mode, step 1; the network's name follows on the next line",
        );
        let open = format_message!(
            self.intl,
            default_message: "Open the page that appears",
            description: "Settings tray main page in Wi-Fi setup mode, step 2, after joining the setup network",
        );
        let address = self.ip.map(|ip| {
            format_message!(
                self.intl,
                default_message: "or go to {address}",
                description: "Settings tray main page in Wi-Fi setup mode, under step 2; address is the Deck's, such as 192.168.4.1",
                values: { address: ip },
            )
        });
        let width = self.column_width();
        let mut ssid_style = TypeRole::TITLE.style(scheme.on_surface);
        ssid_style.text_overflow = TextOverflow::Ellipsis;
        let mut children = vec![
            setup_badge(self.intl, SETUP_BADGE_SIZE),
            col(props!(height: BLOCK_GAP), []),
            step(self.theme, width, 1, &join, None),
            row(
                props!(
                    width: width,
                    height: INFO_LINE_HEIGHT,
                    gap: INFO_ICON_GAP,
                    cross_align: CrossAlign::Center,
                ),
                [
                    bmc_render::ui::canvas(
                        props!(width: INFO_ICON, height: INFO_ICON),
                        [bmc_render::ui::Draw::svg_id(
                            0.0,
                            0.0,
                            INFO_ICON,
                            INFO_ICON,
                            self.icons.forge.wifi,
                            scheme.on_surface,
                        )],
                    ),
                    Node::Paragraph {
                        props: props!(flex: 1),
                        base_style: ssid_style,
                        spans: vec![Span::plain(ap_ssid)],
                    },
                ],
            ),
            col(props!(height: BLOCK_GAP), []),
        ];
        children.push(step(self.theme, width, 2, &open, address.as_deref()));
        self.column(children, CrossAlign::Start)
    }
}

struct NightWords {
    title: String,
    status: String,
    /// When its schedule switches it next.
    detail: Option<String>,
}

fn night_words(intl: &Intl, night: NightTile<'_>) -> NightWords {
    let title = format_message!(
        intl,
        default_message: "Night Mode",
        description: "Settings tray main page, the night mode tile's title",
    );
    let status = match (night.state, night.pending) {
        (Toggle::On, false) => format_message!(
            intl,
            default_message: "On",
            description: "Settings tray main page, the state of a tile that is on, such as Night Mode; short",
        ),
        (Toggle::Off, false) => format_message!(
            intl,
            default_message: "Off",
            description: "Settings tray main page, the state of a tile that is off, such as Night Mode; short",
        ),
        (Toggle::On, true) => format_message!(
            intl,
            default_message: "Turning on…",
            description: "Settings tray main page, a tile's state while it waits to turn on, such as Night Mode",
        ),
        (Toggle::Off, true) => format_message!(
            intl,
            default_message: "Turning off…",
            description: "Settings tray main page, a tile's state while it waits to turn off, such as Night Mode",
        ),
    };
    let detail = night.next_switch.filter(|_| !night.pending).map(|time| match night.state {
        Toggle::On => format_message!(
            intl,
            default_message: "off at {time}",
            description: "Settings tray main page, after Night Mode's On: when its schedule turns it off; time is such as 06:30",
            values: { time: time },
        ),
        Toggle::Off => format_message!(
            intl,
            default_message: "on at {time}",
            description: "Settings tray main page, after Night Mode's Off: when its schedule turns it on; time is such as 22:00",
            values: { time: time },
        ),
    });
    NightWords {
        title,
        status,
        detail,
    }
}

/// A numbered setup step, with a quieter line under it.
fn step(theme: &Theme, width: f32, number: u8, words: &str, under: Option<&str>) -> Node {
    const DISC: f32 = 32.0;
    let scheme = &theme.scheme;
    let disc = bmc_render::ui::canvas(
        props!(width: DISC, height: DISC),
        [
            bmc_render::ui::Draw::circle(DISC / 2.0, DISC / 2.0, DISC / 2.0, scheme.on_surface),
            bmc_render::ui::Draw::text(
                DISC / 2.0,
                DISC / 2.0,
                number.to_string(),
                bmc_render::ui::TextStyle {
                    align: bmc_render::ui::TextAlign::Center,
                    vertical_align: bmc_render::ui::VerticalAlign::Center,
                    ..TypeRole::LABEL.style(scheme.surface)
                },
            ),
        ],
    );
    let mut lines = vec![line(TypeRole::BODY.style(scheme.on_surface), words)];
    if let Some(under) = under {
        lines.push(line(
            TypeRole::CAPTION.style(scheme.on_surface_variant),
            under,
        ));
    }
    row(
        props!(width: width, gap: INFO_ICON_GAP, cross_align: CrossAlign::Start),
        [disc, col(props!(flex: 1), lines)],
    )
}
