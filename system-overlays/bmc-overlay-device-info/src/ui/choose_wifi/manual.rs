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

//! A network typed in by hand: the form, and the security picker over it.

use bmc_intl::{Intl, format_message};
use bmc_render::ui::{
    Color, CrossAlign, FontWeight, Justify, Node, PropsData, TRANSPARENT, TextAlign, TextOverflow,
    TextStyle, col, fixed_height, row, text, touchable,
};
use bmc_system_overlay::WifiSecurity;

use super::parts::{
    ButtonLook, band, drop_of, dropped, fill_insets, gap_of, glyph, grow, labelled_button,
};
use super::theme::{
    BACKGROUND, CONTROL_FILL, CONTROL_PRESSED, INK, Layout, PRIMARY, QUIET_INK, Theme, VALUE_INK,
};
use crate::icons::DeviceInfoIcons;
use crate::ui::{ManualScreen, ManualTap, ManualWifi, SECURITY_CHOICES, Tier, WifiTap, style};

/// How many masks stand for a typed password, whatever its length.
const PASSWORD_MASKS: usize = 8;
const FORM_DIVIDER: f32 = 2.0;

/// A touch target on the form or the picker,
/// and the touch key it is drawn under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManualKey {
    ToNetworks,
    Connect,
    Name,
    Security,
    Password,
    Pick(WifiSecurity),
    KeepSecurity,
}

impl ManualKey {
    const TO_NETWORKS: &str = "wifi:manual:networks";
    const CONNECT: &str = "wifi:manual:connect";
    const NAME: &str = "wifi:manual:name";
    const SECURITY: &str = "wifi:manual:security";
    const PASSWORD: &str = "wifi:manual:password";
    const PICK_PREFIX: &str = "wifi:security:";
    const KEEP_SECURITY: &str = "wifi:security:back";

    pub(crate) fn key(self) -> String {
        match self {
            Self::ToNetworks => Self::TO_NETWORKS.to_owned(),
            Self::Connect => Self::CONNECT.to_owned(),
            Self::Name => Self::NAME.to_owned(),
            Self::Security => Self::SECURITY.to_owned(),
            Self::Password => Self::PASSWORD.to_owned(),
            Self::Pick(security) => format!("{}{}", Self::PICK_PREFIX, u32::from(security)),
            Self::KeepSecurity => Self::KEEP_SECURITY.to_owned(),
        }
    }

    fn parse(key: &str) -> Option<Self> {
        match key {
            Self::TO_NETWORKS => Some(Self::ToNetworks),
            Self::CONNECT => Some(Self::Connect),
            Self::NAME => Some(Self::Name),
            Self::SECURITY => Some(Self::Security),
            Self::PASSWORD => Some(Self::Password),
            Self::KEEP_SECURITY => Some(Self::KeepSecurity),
            _ => {
                let raw: u32 = key.strip_prefix(Self::PICK_PREFIX)?.parse().ok()?;
                let security = WifiSecurity::try_from(raw).ok()?;
                SECURITY_CHOICES
                    .contains(&security)
                    .then_some(Self::Pick(security))
            }
        }
    }

    /// The targets the screen `manual` draws, each live.
    fn all_on(manual: &ManualWifi) -> Vec<Self> {
        match manual.screen {
            ManualScreen::Form => [Self::ToNetworks, Self::Name, Self::Security]
                .into_iter()
                .chain((manual.security != WifiSecurity::None).then_some(Self::Password))
                .chain(manual.ready().then_some(Self::Connect))
                .collect(),
            ManualScreen::Security => SECURITY_CHOICES
                .into_iter()
                .map(Self::Pick)
                .chain([Self::KeepSecurity])
                .collect(),
        }
    }

    fn tap(self) -> ManualTap {
        match self {
            Self::ToNetworks => ManualTap::ToNetworks,
            Self::Connect => ManualTap::Connect,
            Self::Name => ManualTap::EditName,
            Self::Security => ManualTap::ChooseSecurity,
            Self::Password => ManualTap::EditPassword,
            Self::Pick(security) => ManualTap::PickSecurity(security),
            Self::KeepSecurity => ManualTap::KeepSecurity,
        }
    }
}

/// The touch keys the screen `manual` draws live.
pub(crate) fn manual_keys(manual: &ManualWifi) -> Vec<String> {
    ManualKey::all_on(manual)
        .into_iter()
        .map(ManualKey::key)
        .collect()
}

/// What a released touch on `key` asks for,
/// if the screen shows it live.
pub(crate) fn manual_tap(key: &str, manual: &ManualWifi) -> Option<WifiTap> {
    let target = ManualKey::parse(key)?;
    ManualKey::all_on(manual)
        .contains(&target)
        .then(|| WifiTap::Manual(target.tap()))
}

pub(crate) fn manual_tree(
    intl: &Intl,
    tier: Tier,
    icons: &DeviceInfoIcons,
    manual: &ManualWifi,
    pressed: Option<&str>,
) -> Node {
    let theme = tier.wifi_setup;
    let children = match manual.screen {
        ManualScreen::Form => form(intl, theme, icons, manual, pressed),
        ManualScreen::Security => picker(intl, theme, icons, manual, pressed),
    };
    if let Layout::Stacked = theme.layout {
        return super::stacked_frame(tier, theme, children, None);
    }
    row(
        PropsData {
            background: BACKGROUND,
            ..PropsData::default()
        },
        [col(
            PropsData {
                flex: 1.0,
                padding: theme.edge,
                gap: theme.band_gap,
                ..PropsData::default()
            },
            children,
        )],
    )
}

fn form(
    intl: &Intl,
    theme: Theme,
    icons: &DeviceInfoIcons,
    manual: &ManualWifi,
    pressed: Option<&str>,
) -> Vec<Node> {
    let title = format_message!(
        intl,
        default_message: "Enter Wi-Fi details manually",
        description: "Device-info Wi-Fi setup, the title of the form a network the list does not show, such as a hidden one, is typed into",
    );
    let networks = format_message!(
        intl,
        default_message: "Networks",
        description: "Device-info Wi-Fi setup, a button that leaves a screen for the list of networks; keep it short",
    );
    let connect = format_message!(
        intl,
        default_message: "Connect",
        description: "Device-info Wi-Fi setup, the button that joins the network typed into the form; keep it short",
    );
    let (connect_key, connect_look, wifi_ink) = if manual.ready() {
        (Some(ManualKey::Connect.key()), ButtonLook::Primary, INK)
    } else {
        (None, ButtonLook::Inactive, QUIET_INK)
    };
    let action_theme = Theme {
        control: theme.form_action,
        ..theme
    };
    let back = labelled_button(
        action_theme,
        Some(&ManualKey::ToNetworks.key()),
        ButtonLook::Plain,
        glyph(icons.chevron_left, theme.button_glyph, INK),
        &networks,
        pressed,
    );
    let connect = labelled_button(
        action_theme,
        connect_key.as_deref(),
        connect_look,
        glyph(icons.wifi_glyph, theme.button_glyph, wifi_ink),
        &connect,
        pressed,
    );
    let title = text(
        &title,
        style(
            theme.title_size,
            INK,
            FontWeight::BOLD,
            theme.layout.align(),
        ),
    );
    let rows = form_rows(intl, theme, icons, manual, pressed);
    match theme.layout {
        Layout::Rail { .. } => vec![header(theme, back, title, connect), rows],
        Layout::Stacked => vec![
            band(theme, vec![title]),
            rows,
            grow(),
            foot(theme, back, Some(connect)),
        ],
    }
}

fn form_rows(
    intl: &Intl,
    theme: Theme,
    icons: &DeviceInfoIcons,
    manual: &ManualWifi,
    pressed: Option<&str>,
) -> Node {
    let not_set = format_message!(
        intl,
        default_message: "Not set",
        description: "Device-info Wi-Fi setup, in place of a value the form has not been given yet, such as the network's name",
    );
    let row_theme = Theme {
        control: theme.form_row,
        ..theme
    };
    let name = if manual.ssid.is_empty() {
        (not_set.as_str(), QUIET_INK)
    } else {
        (manual.ssid.as_str(), INK)
    };
    let name_label = format_message!(
        intl,
        default_message: "Network name",
        description: "Device-info Wi-Fi setup, the label of the form's row for the name of the network typed in by hand",
    );
    let security_row_label = format_message!(
        intl,
        default_message: "Security",
        description: "Device-info Wi-Fi setup, the label of the form's row for how the network typed in by hand is secured, such as WPA2",
    );
    let security = security_label(intl, manual.security);
    let password_label = format_message!(
        intl,
        default_message: "Password",
        description: "Device-info Wi-Fi setup, the label of the form's row for the password of the network typed in by hand",
    );
    // As the password keyboard masks it.
    let masked = bmc_render_keyboard::MASK.repeat(PASSWORD_MASKS);
    let password = if manual.password_set {
        (masked.as_str(), INK)
    } else {
        (not_set.as_str(), QUIET_INK)
    };
    let mut lines = vec![
        (ManualKey::Name, name_label.as_str(), name),
        (
            ManualKey::Security,
            security_row_label.as_str(),
            (security.as_str(), INK),
        ),
    ];
    if manual.security != WifiSecurity::None {
        lines.push((ManualKey::Password, password_label.as_str(), password));
    }
    let last = lines.len() - 1;
    let rows = lines
        .into_iter()
        .enumerate()
        .map(|(at, (target, label, value))| {
            let outer = at == 0 || at == last;
            form_row(row_theme, icons, outer, target, label, value, pressed)
        });
    grouped(theme, rows)
}

/// One card with the rows inside it,
/// split by lines of the background.
fn grouped(theme: Theme, rows: impl Iterator<Item = Node>) -> Node {
    let divider = || {
        col(
            PropsData {
                height: FORM_DIVIDER,
                background: BACKGROUND,
                ..PropsData::default()
            },
            [],
        )
    };
    let mut children = Vec::new();
    for row in rows {
        if !children.is_empty() {
            children.push(divider());
        }
        children.push(row);
    }
    col(
        PropsData {
            background: CONTROL_FILL,
            border_radius: theme.radius,
            ..PropsData::default()
        },
        children,
    )
}

/// The buttons sharing the bottom line half and half, `end` left empty for a screen with one.
fn foot(theme: Theme, start: Node, end: Option<Node>) -> Node {
    let half = |button: Option<Node>| {
        col(
            PropsData {
                flex: 1.0,
                width: 1.0,
                ..PropsData::default()
            },
            button,
        )
    };
    row(
        PropsData {
            gap: theme.row_gap,
            ..PropsData::default()
        },
        [half(Some(start)), half(end)],
    )
}

/// Back on the left, the title centred
/// on the screen, the action on the right.
fn header(theme: Theme, back: Node, title: Node, action: Node) -> Node {
    let side = |cross_align, child| {
        col(
            PropsData {
                flex: 1.0,
                width: 1.0,
                cross_align,
                ..PropsData::default()
            },
            [child],
        )
    };
    band(
        theme,
        vec![
            side(CrossAlign::Start, back),
            title,
            side(CrossAlign::End, action),
        ],
    )
}

/// The label right-aligned in a column
/// of its own, the value a gap after it.
/// Its card draws the fill without clipping it,
/// so a held `outer` row keeps the card's round corners.
fn form_row(
    theme: Theme,
    icons: &DeviceInfoIcons,
    outer: bool,
    target: ManualKey,
    label: &str,
    (value, ink): (&str, Color),
    pressed: Option<&str>,
) -> Node {
    let key = target.key();
    let label = col(
        PropsData {
            width: theme.form_label_column,
            ..PropsData::default()
        },
        [
            fixed_height(2.0 * drop_of(theme, label)),
            text(
                label,
                TextStyle {
                    text_overflow: TextOverflow::Ellipsis,
                    ..style(
                        theme.row_text_size,
                        QUIET_INK,
                        FontWeight::REGULAR,
                        TextAlign::Right,
                    )
                },
            ),
        ],
    );
    let value_text = text(
        value,
        TextStyle {
            text_overflow: TextOverflow::Ellipsis,
            ..style(theme.row_text_size, ink, FontWeight::BOLD, TextAlign::Left)
        },
    );
    let held = pressed == Some(key.as_str());
    row(
        PropsData {
            height: theme.control,
            padding: theme.row_inset,
            gap: theme.row_gap,
            cross_align: CrossAlign::Center,
            background: if held { CONTROL_PRESSED } else { TRANSPARENT },
            border_radius: if outer { theme.radius } else { 0.0 },
            ..PropsData::default()
        },
        [
            label,
            gap_of(theme.icon_gap),
            dropped(theme, value, value_text),
            glyph(icons.chevron_right, theme.row_arrow, QUIET_INK),
            touchable(&key, fill_insets(), []),
        ],
    )
}

/// Every type on one screen: a tap picks and returns to the form.
fn picker(
    intl: &Intl,
    theme: Theme,
    icons: &DeviceInfoIcons,
    manual: &ManualWifi,
    pressed: Option<&str>,
) -> Vec<Node> {
    let back = format_message!(
        intl,
        default_message: "Back",
        description: "Device-info Wi-Fi setup, a button that leaves the security picker for the form unchanged; keep it short",
    );
    let label = format_message!(
        intl,
        default_message: "Security",
        description: "Device-info Wi-Fi setup, the title of the screen that picks how the network typed in by hand is secured, such as WPA2; the network's name follows it",
    );
    let hint = format_message!(
        intl,
        default_message: "Pick the security your router uses. Most use WPA2.",
        description: "Device-info Wi-Fi setup, a quiet line under the security types to pick from; WPA2 is a product name",
    );
    // The name is a value beside the label, not part
    // of a sentence: it is any text the owner typed.
    let title = row(
        PropsData {
            gap: theme.icon_gap,
            cross_align: CrossAlign::Center,
            ..PropsData::default()
        },
        [
            Some(text(
                &label,
                style(theme.title_size, INK, FontWeight::BOLD, TextAlign::Left),
            )),
            (!manual.ssid.is_empty()).then(|| {
                text(
                    &manual.ssid,
                    style(
                        theme.title_size,
                        VALUE_INK,
                        FontWeight::REGULAR,
                        TextAlign::Left,
                    ),
                )
            }),
        ]
        .into_iter()
        .flatten(),
    );
    let back = labelled_button(
        Theme {
            control: theme.form_action,
            ..theme
        },
        Some(&ManualKey::KeepSecurity.key()),
        ButtonLook::Plain,
        glyph(icons.chevron_left, theme.button_glyph, INK),
        &back,
        pressed,
    );
    let choices: Vec<Node> = SECURITY_CHOICES
        .into_iter()
        .map(|security| choice(intl, theme, security, manual.security == security, pressed))
        .collect();
    let (mut lines, foot_line) = match theme.layout {
        Layout::Rail { .. } => (vec![header(theme, back, title, gap_of(0.0))], None),
        Layout::Stacked => (
            vec![band(theme, vec![title])],
            Some(foot(theme, back, None)),
        ),
    };
    for line in choices.chunks(PICKER_COLUMNS) {
        let fillers = PICKER_COLUMNS - line.len();
        lines.push(row(
            PropsData {
                gap: theme.row_gap,
                ..PropsData::default()
            },
            line.iter()
                .cloned()
                .chain(std::iter::repeat_with(spacer).take(fillers)),
        ));
    }
    let hint = text(
        &hint,
        style(
            theme.label_size,
            QUIET_INK,
            FontWeight::REGULAR,
            theme.layout.align(),
        ),
    );
    match foot_line {
        None => lines.extend([grow(), hint]),
        Some(foot_line) => lines.extend([hint, grow(), foot_line]),
    }
    lines
}

const PICKER_COLUMNS: usize = 4;

fn spacer() -> Node {
    col(
        PropsData {
            flex: 1.0,
            width: 1.0,
            ..PropsData::default()
        },
        [],
    )
}

fn choice(
    intl: &Intl,
    theme: Theme,
    security: WifiSecurity,
    current: bool,
    pressed: Option<&str>,
) -> Node {
    let key = ManualKey::Pick(security).key();
    let fill = if current {
        PRIMARY
    } else if pressed == Some(key.as_str()) {
        CONTROL_PRESSED
    } else {
        CONTROL_FILL
    };
    col(
        PropsData {
            flex: 1.0,
            width: 1.0,
            height: theme.control * 1.5,
            justify_content: Justify::Center,
            cross_align: CrossAlign::Center,
            background: fill,
            border_radius: theme.radius,
            ..PropsData::default()
        },
        [
            text(
                security_label(intl, security),
                style(
                    theme.row_text_size,
                    INK,
                    FontWeight::REGULAR,
                    TextAlign::Center,
                ),
            ),
            touchable(&key, fill_insets(), []),
        ],
    )
}

/// The web wizard's names for the types.
fn security_label(intl: &Intl, security: WifiSecurity) -> String {
    match security {
        WifiSecurity::None => format_message!(
            intl,
            default_message: "None",
            description: "Device-info Wi-Fi setup, a security type: an open network with no password",
        ),
        WifiSecurity::Wep => format_message!(
            intl,
            default_message: "WEP",
            description: "Device-info Wi-Fi setup, a security type; WEP is a product name",
        ),
        WifiSecurity::WepShared => format_message!(
            intl,
            default_message: "WEP Shared",
            description: "Device-info Wi-Fi setup, a security type: WEP with shared-key authentication; WEP is a product name",
        ),
        WifiSecurity::Wpa => format_message!(
            intl,
            default_message: "WPA",
            description: "Device-info Wi-Fi setup, a security type; WPA is a product name",
        ),
        WifiSecurity::WpaWpa2 => format_message!(
            intl,
            default_message: "WPA / WPA2",
            description: "Device-info Wi-Fi setup, a security type: WPA and WPA2 mixed; both are product names",
        ),
        WifiSecurity::Wpa2 => format_message!(
            intl,
            default_message: "WPA2",
            description: "Device-info Wi-Fi setup, a security type; WPA2 is a product name",
        ),
        WifiSecurity::Wpa2Wpa3 => format_message!(
            intl,
            default_message: "WPA2 / WPA3",
            description: "Device-info Wi-Fi setup, a security type: WPA2 and WPA3 mixed; both are product names",
        ),
        other => format!("{other:?}"),
    }
}
