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

//! Settings › Network: what the Deck is connected through,
//! and the hold that starts Wi-Fi setup over.

use bmc_forge_ui::list::{RowForm, RowSize, Trailing};
use bmc_forge_ui::{Availability, ListGroup, ListRow};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{Node, SvgId, col, props};

use super::hold_row::{HoldFeedback, HoldRow};
use super::{ForgeIcons, SettingsScreen};
use crate::ui::WIFI_RECONFIG_KEY;
use crate::ui::parts::{connection_label, ethernet, hostname_label, not_configured};

const HOLD_ROW_HEIGHT: f32 = 88.0;
/// Between the info rows and the hold row.
const HOLD_ROW_GAP: f32 = 20.0;

/// What the Deck is online through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection<'a> {
    /// A Wi-Fi network, `None` while none is configured.
    Wifi(Option<&'a str>),
    /// The setup network the Deck runs for a phone to join.
    Setup(&'a str),
    Cable,
}

impl Connection<'_> {
    /// The icon beside it: the cable's, or Wi-Fi's for a network the Deck is on or runs.
    pub(crate) fn icon(self, icons: &ForgeIcons) -> Option<SvgId> {
        match self {
            Connection::Cable => icons.ethernet,
            Connection::Wifi(_) | Connection::Setup(_) => icons.wifi,
        }
    }

    /// The name it goes by, as the Wi-Fi row and the column's summary show it.
    pub(super) fn name(self, intl: &Intl) -> String {
        match self {
            Connection::Wifi(Some(ssid)) | Connection::Setup(ssid) => ssid.to_owned(),
            Connection::Wifi(None) => not_configured(intl),
            Connection::Cable => ethernet(intl),
        }
    }
}

/// Where the Reconfigure Wi-Fi hold has got to, as its hint says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconfigureHint {
    Rest,
    Holding {
        seconds_left: u64,
    },
    /// The hold completed and bmc has not answered for a while.
    Starting,
    Failed,
    /// Setup is already running.
    SetupRunning,
    /// This Deck cannot start setup from the tray.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetworkPage<'a> {
    pub connection: Connection<'a>,
    pub ip: Option<&'a str>,
    pub hostname: Option<&'a str>,
    pub hint: ReconfigureHint,
    pub feedback: HoldFeedback,
}

impl NetworkPage<'_> {
    pub(super) fn view(&self, screen: &SettingsScreen<'_>, width: f32) -> Node {
        let intl = screen.intl;
        let icons = screen.icons;
        let connection_title = match self.connection {
            Connection::Cable => connection_label(intl),
            Connection::Wifi(_) | Connection::Setup(_) => format_message!(
                intl,
                default_message: "Wi-Fi",
                description: "Settings › Network, label of the Wi-Fi network the Deck is on",
            ),
        };
        let connection_icon = self.connection.icon(&icons);
        let connection_name = self.connection.name(intl);
        let ip_title = format_message!(
            intl,
            default_message: "IP address",
            description: "Settings › Network, label of the Deck's IP address",
        );
        let hostname_title = hostname_label(intl);
        let info_row = |icon, title, value, key| ListRow {
            icon,
            title,
            size: RowSize::Compact,
            trailing: Trailing::Navigate {
                value: Some(value),
                chevron: None,
            },
            availability: Availability::Enabled,
            ripple: None,
            key,
            form: RowForm::Content,
        };
        let info = ListGroup {
            rows: vec![
                info_row(
                    connection_icon,
                    &connection_title,
                    &connection_name,
                    "network_connection",
                ),
                info_row(
                    icons.web,
                    &ip_title,
                    self.ip.unwrap_or(crate::ui::NO_DATA_PLACEHOLDER),
                    "network_ip",
                ),
                info_row(
                    icons.tag,
                    &hostname_title,
                    self.hostname.unwrap_or(crate::ui::NO_DATA_PLACEHOLDER),
                    "network_hostname",
                ),
            ],
            width,
        };
        let title = format_message!(
            intl,
            default_message: "Reconfigure Wi-Fi",
            description: "Settings › Network, the title of the row a 5-second hold on starts Wi-Fi setup over",
        );
        let hint = self.hint_text(intl);
        let availability = match self.hint {
            ReconfigureHint::SetupRunning | ReconfigureHint::Unavailable => Availability::Disabled,
            ReconfigureHint::Rest
            | ReconfigureHint::Holding { .. }
            | ReconfigureHint::Starting
            | ReconfigureHint::Failed => Availability::Enabled,
        };
        // A hold under way or a failure reads at full strength;
        // a press let go early or refused lights the hint for a moment.
        let lit = match self.hint {
            ReconfigureHint::Holding { .. } | ReconfigureHint::Failed => 1.0,
            ReconfigureHint::Rest
            | ReconfigureHint::Starting
            | ReconfigureHint::SetupRunning
            | ReconfigureHint::Unavailable => self.feedback.lit,
        };
        col(
            props!(width: width),
            [
                info.view(screen.theme),
                col(props!(height: HOLD_ROW_GAP), []),
                HoldRow {
                    icon: icons.wifi,
                    title: &title,
                    hint: &hint,
                    feedback: HoldFeedback {
                        lit,
                        ..self.feedback
                    },
                    availability,
                    ripple: screen.ripple(WIFI_RECONFIG_KEY),
                    key: WIFI_RECONFIG_KEY,
                    width,
                    height: HOLD_ROW_HEIGHT,
                }
                .view(screen.theme),
            ],
        )
    }

    fn hint_text(&self, intl: &Intl) -> String {
        match self.hint {
            ReconfigureHint::Rest => format_message!(
                intl,
                default_message: "Hold {seconds} s to choose another network",
                description: "Settings › Network, under Reconfigure Wi-Fi at rest; seconds is how long to hold, such as 5",
                values: { seconds: crate::fsm::WIFI_HOLD.as_secs() },
            ),
            ReconfigureHint::Holding { seconds_left } => format_message!(
                intl,
                default_message: "Setup starts in {seconds} s · release to cancel",
                description: "Settings › Network, under Reconfigure Wi-Fi while it is held; seconds counts down to 1",
                values: { seconds: seconds_left },
            ),
            ReconfigureHint::Starting => format_message!(
                intl,
                default_message: "Starting setup…",
                description: "Settings › Network, under Reconfigure Wi-Fi while the Deck starts Wi-Fi setup",
            ),
            ReconfigureHint::Failed => format_message!(
                intl,
                default_message: "Couldn't start setup. Try again.",
                description: "Settings › Network, under Reconfigure Wi-Fi for a few seconds after Wi-Fi setup failed to start",
            ),
            ReconfigureHint::SetupRunning => format_message!(
                intl,
                default_message: "Setup is on: join its network from your phone",
                description: "Settings › Network, under Reconfigure Wi-Fi while Wi-Fi setup already runs; the network is named in the row above",
            ),
            ReconfigureHint::Unavailable => format_message!(
                intl,
                default_message: "Not available on this Deck",
                description: "Settings › Network, under Reconfigure Wi-Fi on a Deck that cannot start Wi-Fi setup from here",
            ),
        }
    }
}
