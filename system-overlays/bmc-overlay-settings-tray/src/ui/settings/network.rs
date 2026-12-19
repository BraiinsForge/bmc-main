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
//! and the row that asks before it starts Wi-Fi setup over.

use bmc_forge_ui::list::{RowForm, RowSize, Trailing};
use bmc_forge_ui::{Availability, ListGroup, ListRow};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{Node, SvgId, col, props};

use super::{ForgeIcons, SettingsScreen};
use crate::ui::parts::{connection_label, ethernet, hostname_label, not_configured};

/// The Reconfigure Wi-Fi row, which asks before it starts setup.
pub const RECONFIGURE_KEY: &str = "settings_reconfigure";

/// Between the info rows and the Reconfigure Wi-Fi row.
const ACTION_GAP: f32 = 20.0;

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
    pub(crate) fn name(self, intl: &Intl) -> String {
        match self {
            Connection::Wifi(Some(ssid)) | Connection::Setup(ssid) => ssid.to_owned(),
            Connection::Wifi(None) => not_configured(intl),
            Connection::Cable => ethernet(intl),
        }
    }
}

/// What the Reconfigure Wi-Fi row says under its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconfigureHint {
    Rest,
    /// Setup was confirmed and bmc has not answered for a while.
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
            supporting: None,
            size: RowSize::Compact,
            trailing: Trailing::Value(value),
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
            description: "Settings › Network, the title of the row that asks before it starts Wi-Fi setup over",
        );
        let hint = self.hint_text(intl);
        let availability = match self.hint {
            ReconfigureHint::SetupRunning
            | ReconfigureHint::Unavailable
            | ReconfigureHint::Starting => Availability::Disabled,
            ReconfigureHint::Rest | ReconfigureHint::Failed => Availability::Enabled,
        };
        let action = ListGroup {
            rows: vec![ListRow {
                icon: icons.wifi,
                title: &title,
                supporting: hint.as_deref(),
                size: RowSize::Compact,
                trailing: Trailing::None,
                availability,
                ripple: screen.ripple(RECONFIGURE_KEY),
                key: RECONFIGURE_KEY,
                form: RowForm::Content,
            }],
            width,
        };
        col(
            props!(width: width),
            [
                info.view(screen.theme),
                col(props!(height: ACTION_GAP), []),
                action.view(screen.theme),
            ],
        )
    }

    fn hint_text(&self, intl: &Intl) -> Option<String> {
        let hint = match self.hint {
            ReconfigureHint::Rest => return None,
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
                default_message: "Setup is on: close Settings to continue",
                description: "Settings › Network, under Reconfigure Wi-Fi while Wi-Fi setup already runs on the device's own screen, behind Settings",
            ),
            ReconfigureHint::Unavailable => format_message!(
                intl,
                default_message: "Not available on this Deck",
                description: "Settings › Network, under Reconfigure Wi-Fi on a Deck that cannot start Wi-Fi setup from here",
            ),
        };
        Some(hint)
    }
}
