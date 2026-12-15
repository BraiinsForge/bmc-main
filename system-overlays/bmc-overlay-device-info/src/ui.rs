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

//! Screen composition for the device-info overlay: a pure view enum plus tree
//! builders, so every screen is renderable from a plain value (the gallery
//! renders the same trees the device does).

use std::f32::consts::{FRAC_1_SQRT_2, TAU};
use std::net::Ipv4Addr;
use std::time::Instant;

use bmc_forge_ui::RippleSample;
use bmc_forge_ui::spacing::BLOCK_GAP;
use bmc_intl::{Intl, Message, bold, format_lazy, format_message, message_descriptor, runs};
use bmc_render::renderer::Renderer;
use bmc_render::ui::{
    ArcCap, ArcFill, ArcSegments, BLACK, ButtonSize, ButtonStyle, CrossAlign, Draw, Fill,
    FontFamily, FontWeight, GRAY_40, GRAY_60, Justify, Node, PropsData, QrStyle, Span, TRANSPARENT,
    TextAlign, TextStyle, VIOLET_50, WHITE, col, fixed_height, paragraph, row, text,
};
use bmc_render_keyboard::KeySet;
use bmc_system_overlay::{
    AccessPoint, Language, NextFrame, OverlayFrame, RenderOutcome, TouchEvent, TreeUi,
    WifiConnectDeclined, WifiNetworkId, WifiSecurity,
};

use crate::icons::{DeviceInfoIcons, Icon, LanguageChoice};
use crate::motion::Press;
use crate::wifi_list::{Page, WifiList};

mod choose_wifi;
mod skip_setup;

use skip_setup::SkipControls;
pub(crate) use skip_setup::SkipKey;
pub use skip_setup::{SetupFinish, SetupSkip};

#[cfg(test)]
pub(crate) use choose_wifi::Arrow;
pub(crate) use choose_wifi::ListKey;
#[cfg(test)]
pub(crate) use choose_wifi::ManualKey;

/// Which uplinks the board offers, as far as the screens care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uplinks {
    pub wifi: bool,
    pub ethernet: bool,
}

impl Uplinks {
    /// The Deck: what the screens were written for,
    /// and what a board that cannot say what it has is taken to be.
    pub const WIFI_ONLY: Self = Self {
        wifi: true,
        ethernet: false,
    };
}

/// The connection a screen waits on or reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A Wi-Fi join, in flight or configured; the SSID once it is known.
    Wifi { ssid: Option<String> },
    /// No Wi-Fi join is under way: the device waits on its ethernet port.
    Cable,
}

/// What the overlay shows, derived from the FSM. Pure data so the gallery can
/// render every screen without a compositor or prober.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceInfoView {
    /// First-boot / reconfiguration AP screen; `None` while the AP is still
    /// coming up, when `uplinks` decides what the user is told to do instead.
    SetupStart {
        ap: Option<AccessPoint>,
        uplinks: Uplinks,
    },
    /// The network list, and the browser's way where there is one.
    ChooseWifi {
        networks: WifiList,
        page: usize,
        /// A scan the owner asked for with Refresh is under way.
        refreshing: bool,
        ways: SetupWays,
        uplinks: Uplinks,
        /// Over the list until the owner closes it.
        failure: Option<FailedJoin>,
    },
    /// A network typed in by hand,
    /// for one the list does not show.
    ManualWifi(ManualWifi),
    SetupConnecting {
        link: Link,
    },
    TurningApOff,
    SetupConnected {
        ssid: Option<String>,
    },
    /// Setup connect-info: the device address as text and QR. `ip` is `None`
    /// while the address is still being assigned, and the screen falls
    /// back to the connect progress for `link`.
    SetupConnectInfo {
        ip: Option<Ipv4Addr>,
        link: Link,
        skip: SetupSkip,
    },
    SetupCompleted {
        finish: SetupFinish,
    },
    /// A failed join. `dismissible` says whether the screen may close,
    /// which only an operational device's does; it decides the close glyph.
    SetupError {
        dismissible: bool,
    },
    /// Setup failure the overlay cannot clear on its own.
    /// `restarting` says whether bmc is restarting the device,
    /// i.e. whether the screen waits it out or asks the user to act.
    /// `dismissible` says whether the setup is done and the screen may close;
    /// it decides the close glyph.
    SetupFatal {
        restarting: bool,
        dismissible: bool,
    },
    /// Post-firmware-upgrade success, the operational flow's opening screen.
    UpgradeSuccess,
    /// Operational-boot connect progress.
    Connecting {
        link: Link,
    },
    /// Operational-boot connect info.
    Success {
        ip: Ipv4Addr,
    },
    Failed {
        link: Link,
    },
    /// Renders nothing (unmapped).
    Done,
}

/// Setting the device up from another device's browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserSetup {
    /// Nothing joined yet: the code joins the setup AP `ssid`.
    JoinAp { ssid: String },
    /// A client joined: the code opens the wizard at `url`, for a browser that did not.
    Wizard { url: String },
    /// Over the cable, with no AP: the wizard's address from the start.
    OverCable { url: String },
}

impl BrowserSetup {
    /// The browser's way through `ap`, which names no SSID over the cable.
    #[must_use]
    pub fn through(ap: &AccessPoint, client_joined: bool) -> Self {
        let url = ap.setup_url.clone();
        if ap.ssid.is_empty() {
            Self::OverCable { url }
        } else if client_joined {
            Self::Wizard { url }
        } else {
            Self::JoinAp {
                ssid: ap.ssid.clone(),
            }
        }
    }
}

/// The setup screen's two ways, each filling the screen, switched on purpose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SetupMode {
    /// The device's own list.
    #[default]
    OnDevice,
    /// Another device's browser, through the setup AP or over the cable.
    Browser,
}

/// The ways the setup screen can offer right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupWays {
    /// No browser's way yet: the switch shows it starting.
    DeviceOnly,
    /// Both, with the switch between them showing `shown`.
    Both {
        browser: BrowserSetup,
        shown: SetupMode,
    },
}

/// A tap the network list asks the overlay to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiTap {
    /// The scan entry `id` names was picked.
    Network {
        id: WifiNetworkId,
    },
    /// The pager asked for the page at this index, one the list has.
    ShowPage(usize),
    /// The user asked for a fresh scan.
    Refresh,
    /// The user switched the setup to this way.
    ShowMode(SetupMode),
    DismissFailure,
    /// Type in a network the list does not show.
    OtherNetwork,
    Manual(ManualTap),
}

/// A network typed in by hand, as its screens show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualWifi {
    pub ssid: String,
    pub security: WifiSecurity,
    /// The form shows dots, never the password.
    pub password_set: bool,
    pub screen: ManualScreen,
}

impl ManualWifi {
    /// The form a tap on "Other…" opens.
    #[must_use]
    pub fn blank() -> Self {
        Self {
            ssid: String::new(),
            security: WifiSecurity::Wpa2,
            password_set: false,
            screen: ManualScreen::Form,
        }
    }

    /// A name, and a password unless the network is open.
    #[must_use]
    pub fn ready(&self) -> bool {
        !self.ssid.trim().is_empty() && (self.security == WifiSecurity::None || self.password_set)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualScreen {
    Form,
    /// The security picker over the form.
    Security,
}

/// A tap on the form or its security picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualTap {
    /// Back to the list, the form dropped.
    ToNetworks,
    Connect,
    EditName,
    EditPassword,
    ChooseSecurity,
    /// From the picker, back to the form with this security.
    PickSecurity(WifiSecurity),
    /// From the picker, back to the form unchanged.
    KeepSecurity,
}

/// The security types the picker offers, in the web wizard's order.
pub const SECURITY_CHOICES: [WifiSecurity; 7] = [
    WifiSecurity::None,
    WifiSecurity::Wep,
    WifiSecurity::WepShared,
    WifiSecurity::Wpa,
    WifiSecurity::WpaWpa2,
    WifiSecurity::Wpa2,
    WifiSecurity::Wpa2Wpa3,
];

/// A join the list asked for that did not go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedJoin {
    /// `None` when the join failed before its network was named.
    pub ssid: Option<String>,
    pub why: JoinFailure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinFailure {
    /// The device refused to start it.
    Declined(WifiConnectDeclined),
    /// It started and did not connect.
    Failed,
}

/// Persistent render caches for the overlay's tree UI.
pub struct DeviceInfoRenderState {
    pub(crate) tree: TreeUi,
    /// Registered lazily on the first render (or eagerly by `prewarm`),
    /// so the gallery needs no separate warm-up path.
    icons: Option<DeviceInfoIcons>,
    /// Read from the packs on the first frame that draws the switch, and again after a new offer.
    languages: Option<Vec<LanguageChoice>>,
    /// What bmc offers, once the compositor names it;
    /// until then, every pack this process reads.
    offered: Option<Vec<Language>>,
    pub(crate) press: Option<Press>,
}

impl std::fmt::Debug for DeviceInfoRenderState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceInfoRenderState")
            .field("icons", &self.icons)
            .finish_non_exhaustive()
    }
}

impl DeviceInfoRenderState {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            tree: TreeUi::new(now),
            icons: None,
            languages: None,
            offered: None,
            press: None,
        }
    }

    /// Every element the last render drew that a touch can land on, by its touch key.
    #[cfg(feature = "scene")]
    pub fn touch_regions(&self) -> impl Iterator<Item = (&str, bmc_render::interaction::Rect)> {
        self.tree.touch_regions()
    }

    /// Show `offered` on the switch, in that order, from the next frame that draws it.
    pub fn offer_languages(&mut self, offered: &[Language]) {
        if self.offered.as_deref() != Some(offered) {
            self.offered = Some(offered.to_vec());
            self.languages = None;
        }
    }

    pub fn ensure_icons(&mut self, renderer: &mut dyn Renderer) -> DeviceInfoIcons {
        *self
            .icons
            .get_or_insert_with(|| crate::icons::register_icons(renderer))
    }

    fn ensure_languages(&mut self, renderer: &mut dyn Renderer) {
        if self.languages.is_none() {
            self.languages = Some(crate::icons::language_choices(
                renderer,
                self.offered.as_deref(),
            ));
        }
    }

    /// Queue a touch for the next render to hit-test against the tree.
    pub fn push_touch(&mut self, event: TouchEvent) {
        self.tree.push_touch(event);
    }

    /// Where the last render put the touch target `key`, if it drew one.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn element_bounds(&self, key: &str) -> Option<bmc_render::interaction::Rect> {
        self.tree.element_bounds(key)
    }
}

const EYEBROW_FIRST_BOOT: Message = message_descriptor!(
    default_message: "Initial Setup",
    description: "Device-info eyebrow above every first-boot setup screen",
);
const EYEBROW_WIFI_RECONFIGURATION: Message = message_descriptor!(
    default_message: "Reconfigure Wi-Fi",
    description: "Device-info eyebrow above the setup screens while a device redoes its Wi-Fi",
);

/// The flow the setup screens walk through, which their eyebrow names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowKind {
    FirstBoot,
    WifiReconfiguration,
}

const SETUP_AP_PENDING_TITLE: Message = message_descriptor!(
    default_message: "Starting setup Wi-Fi...",
    description: "Device-info setup title while the device's own network is coming up",
);
const CONNECTING_TITLE: Message = message_descriptor!(
    default_message: "Connecting to Wi-Fi...",
    description: "Device-info screen title while the device joins a Wi-Fi network",
);
const CONNECTING_CABLE_TITLE: Message = message_descriptor!(
    default_message: "Connecting to network...",
    description: "Device-info screen title while the device waits on its Ethernet cable, no Wi-Fi join under way",
);
const WAITING_FOR_IP: Message = message_descriptor!(
    default_message: "Waiting for IP address",
    description: "Device-info connect progress line while DHCP has not assigned an address yet",
);
const CABLE_HINT: Message = message_descriptor!(
    default_message: "or connect the Ethernet cable",
    description: "Device-info setup line under the Wi-Fi instructions, the wired alternative on a board with an Ethernet port",
);
const OPEN_BROWSER_AT: Message = message_descriptor!(
    default_message: "Open the web browser at",
    description: "Device-info wired setup, title above the setup wizard's address",
);
const CONNECT_CABLE_TITLE: Message = message_descriptor!(
    default_message: "Connect the Ethernet cable",
    description: "Device-info setup title on a board without Wi-Fi, before its cable is plugged in",
);
const NO_NETWORK_TITLE: Message = message_descriptor!(
    default_message: "No network connection",
    description: "Device-info title when the boot connect over the Ethernet cable got no address",
);
const CHECK_CABLE: Message = message_descriptor!(
    default_message: "Check the Ethernet cable",
    description: "Device-info line under the no-network title, asking to check the wired connection",
);
const UPGRADE_SUCCESS_TITLE: Message = message_descriptor!(
    default_message: "Update Finished",
    description: "Device-info title on the first boot after a firmware upgrade",
);
const SETUP_FATAL_TITLE: Message = message_descriptor!(
    default_message: "Problem Occurred",
    description: "Device-info screen title when setup failed and the device must restart",
);
/// Modules of white border around the QR (the legacy white plate).
const QR_QUIET_ZONE: u8 = 4;
/// Tap target around the close glyph, and the glyph inside it.
/// Both match the settings tray, which is the other overlay a touch closes.
const CLOSE_TARGET: f32 = 48.0;
const CLOSE_GLYPH: f32 = 24.0;
/// Keeps the corner affordances off the panel's edges.
const CORNER_INSET: f32 = 24.0;
/// Legacy `connect_info` spacing between the tray hint's parts.
const TRAY_HINT_GAP: f32 = 8.0;
/// Gap between a QR column's two headline lines, tight enough that the pair
/// reads as one sentence rather than two blocks.
const HEADLINE_GAP: f32 = 4.0;
/// Keeps a screen's outer columns off the panel edges, on top of the column gap.
const SCREEN_EDGE_INSET: f32 = 8.0;

/// Widest artwork a screen's leading icon may draw, one field per group of screens that share a size.
/// The groups follow what a screen puts around the icon, not the panel:
/// a column sharing the panel with a QR takes less than a screen holding the panel on its own.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IconWidths {
    /// The setup screen once the AP is up, whose icon column stands beside the
    /// QR column and so has the least room of any screen's.
    ap_up: f32,
    /// The address-and-QR screens: setup over a cable, the setup connect info
    /// and the operational connect info.
    connect_info: f32,
    /// The same setup screen while the AP is still coming up, which holds the
    /// panel on its own and so fits far more.
    ap_pending: f32,
    /// Every other screen, all of them the icon + text template.
    other: f32,
}

/// Which registered artwork the setup screen leads with once the AP is up.
/// [`IconWidths::ap_up`] says how wide it draws. The pending variant of the
/// same screen makes no such choice: it holds the panel on its own, so the
/// authored illustration fits whatever the panel.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SetupApIcon {
    /// The Wi-Fi join illustration the screen was authored with.
    WifiConnect,
    /// The plain Wi-Fi glyph the connect-progress screens lead with.
    Wifi,
}

impl SetupApIcon {
    fn pick(self, icons: &DeviceInfoIcons) -> Icon {
        match self {
            Self::WifiConnect => icons.wifi_connect,
            Self::Wifi => icons.wifi,
        }
    }
}

/// Where a screen puts the language switch.
#[derive(Debug, Clone, Copy)]
pub(crate) enum SwitchPlacement {
    /// The top-left corner, outside the screen's columns.
    Corner,
    /// After the last line of the screen's text column.
    Line,
}

/// Size-dependent metrics. The screens were authored for the Deck's 1280x480
/// panel; the compact tier refits the same layouts to small panels such as
/// the BMM101's 480x320.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tier {
    eyebrow: u32,
    title: u32,
    title_small: u32,
    subtitle: u32,
    content: u32,
    /// The standalone QR beside the connect-info text.
    qr: f32,
    /// The QR in a column that carries its own text: small enough that the
    /// headline above it and the address below still fit the panel's height.
    qr_column: f32,
    /// Width of the QR column, so the code and its text keep their proportions
    /// whatever the column beside them holds.
    qr_column_width: f32,
    icon_width: IconWidths,
    /// The artwork the setup screen leads with once the AP is up,
    /// a per-panel choice like the sizes.
    ap_up_icon: SetupApIcon,
    icon_margin: f32,
    /// Breathing room above the first line of a screen, and between its blocks.
    top_inset: f32,
    switch: SwitchPlacement,
    gap: f32,
    /// Gap between a label and the value it introduces, tighter than the gap
    /// separating the surrounding blocks.
    label_gap: f32,
    /// Gap between a split screen's columns and the rule between them.
    column_gap: f32,
    /// Height of the rule between two columns: most of the panel, not a tick.
    separator_height: f32,
    /// Edge inset either side of the connect-info screen's content.
    horizontal_space: f32,
    wifi_setup: choose_wifi::Theme,
    /// The keys text is typed on: the compact panel
    /// is too small for a full keyboard's.
    pub(crate) key_set: KeySet,
}

const TIER_WIDE: Tier = Tier {
    eyebrow: 24,
    title: 40,
    title_small: 30,
    subtitle: 36,
    content: 24,
    qr: 336.0,
    qr_column: 224.0,
    qr_column_width: 480.0,
    icon_width: IconWidths {
        ap_up: 520.0,
        connect_info: f32::MAX,
        ap_pending: f32::MAX,
        other: f32::MAX,
    },
    ap_up_icon: SetupApIcon::WifiConnect,
    icon_margin: 30.0,
    top_inset: 40.0,
    switch: SwitchPlacement::Corner,
    gap: 20.0,
    label_gap: 8.0,
    column_gap: 40.0,
    separator_height: 336.0,
    horizontal_space: 120.0,
    wifi_setup: choose_wifi::Theme::WIDE,
    key_set: KeySet::Full,
};

const TIER_COMPACT: Tier = Tier {
    eyebrow: 14,
    title: 22,
    title_small: 16,
    subtitle: 20,
    content: 14,
    qr: 150.0,
    qr_column: 120.0,
    qr_column_width: 190.0,
    icon_width: IconWidths {
        ap_up: 30.0,
        connect_info: 150.0,
        ap_pending: 350.0,
        other: 80.0,
    },
    ap_up_icon: SetupApIcon::Wifi,
    icon_margin: 8.0,
    top_inset: 50.0,
    // The compact columns reach into the corner the wide panel leaves free.
    switch: SwitchPlacement::Line,
    gap: 8.0,
    label_gap: 4.0,
    column_gap: 16.0,
    separator_height: 180.0,
    horizontal_space: 24.0,
    wifi_setup: choose_wifi::Theme::COMPACT,
    key_set: KeySet::MultiTap,
};

/// The Deck's authored layout above the tray's wide threshold,
/// the compact refit below it.
pub(crate) fn tier_for(size: (u32, u32)) -> Tier {
    if size.0 >= 960 {
        TIER_WIDE
    } else {
        TIER_COMPACT
    }
}

fn style(
    size: u32,
    color: bmc_render::ui::Color,
    weight: FontWeight,
    align: TextAlign,
) -> TextStyle {
    TextStyle {
        size,
        color,
        weight,
        align,
        family: FontFamily::DeckSans,
        line_height: 1.2,
        ..TextStyle::default()
    }
}

fn eyebrow(intl: &Intl, tier: Tier, flow_kind: FlowKind) -> Node {
    let message = match flow_kind {
        FlowKind::FirstBoot => &EYEBROW_FIRST_BOOT,
        FlowKind::WifiReconfiguration => &EYEBROW_WIFI_RECONFIGURATION,
    };
    text(
        format_lazy(intl, message),
        style(
            tier.eyebrow,
            GRAY_40,
            FontWeight::REGULAR,
            TextAlign::Center,
        ),
    )
}

fn title(tier: Tier, t: &str, align: TextAlign) -> Node {
    text(t, style(tier.title, WHITE, FontWeight::SEMIBOLD, align))
}

/// A title one step down the scale, for a heading that sits beside a screen's
/// own without competing with it.
fn title_small(tier: Tier, t: &str, align: TextAlign) -> Node {
    text(
        t,
        style(tier.title_small, WHITE, FontWeight::SEMIBOLD, align),
    )
}

fn content(tier: Tier, t: &str, align: TextAlign) -> Node {
    text(t, style(tier.content, GRAY_40, FontWeight::REGULAR, align))
}

fn subtitle(tier: Tier, t: &str, align: TextAlign) -> Node {
    text(
        t,
        style(tier.subtitle, VIOLET_50, FontWeight::SEMIBOLD, align),
    )
}

/// `icon` shrunk to `max_width` when the artwork is wider than its column.
/// The host scales the axes independently, so the box carries the aspect ratio.
fn icon_within(icon: Icon, max_width: f32) -> Node {
    let (authored_width, authored_height) = icon.size;
    let scale = (max_width / authored_width).min(1.0);
    let (width, height) = (authored_width * scale, authored_height * scale);
    Node::Canvas {
        props: PropsData {
            width,
            height,
            margin: 12.0,
            ..PropsData::default()
        },
        touch_key: None,
        draws: vec![Draw::Svg {
            x: 0.0,
            y: 0.0,
            w: width,
            h: height,
            color: icon.tint,
            icon_id: icon.id,
            anti_alias: true,
            fills: Vec::new(),
        }],
    }
}

/// A QR code on its white plate: the quiet zone is painted in the light color,
/// which reproduces the legacy white square without a separate rect.
fn qr(payload: &str, size: f32) -> Node {
    Node::Canvas {
        props: PropsData {
            width: size,
            height: size,
            ..PropsData::default()
        },
        touch_key: None,
        draws: vec![Draw::Qr {
            x: 0.0,
            y: 0.0,
            size,
            style: QrStyle {
                dark: BLACK,
                light: WHITE,
                quiet_zone: QR_QUIET_ZONE,
            },
            text: payload.to_owned(),
        }],
    }
}

fn spacer() -> Node {
    col(
        PropsData {
            flex: 1.0,
            ..PropsData::default()
        },
        [],
    )
}

fn fixed_width(width: f32) -> Node {
    row(
        PropsData {
            width,
            ..PropsData::default()
        },
        Vec::new(),
    )
}

/// The black backdrop a screen is laid out on, filled by its columns.
fn screen(tier: Tier, columns: Vec<Node>) -> Node {
    row(
        PropsData {
            background: BLACK,
            gap: tier.column_gap,
            ..PropsData::default()
        },
        columns,
    )
}

/// The close glyph in the top-right, absolutely positioned so it sits outside
/// the column layout and shifts nothing.
///
/// It carries no touch key: the whole screen already dismisses, and a target
/// that swallowed the touch would make the rest of the screen do nothing.
/// It is here so the screen says it can be closed.
pub(crate) fn close_affordance(icon_id: Icon) -> Node {
    let glyph_inset = (CLOSE_TARGET - CLOSE_GLYPH) / 2.0;
    Node::Canvas {
        props: PropsData {
            width: CLOSE_TARGET,
            height: CLOSE_TARGET,
            inset_top: CORNER_INSET,
            inset_right: CORNER_INSET,
            ..PropsData::default()
        },
        touch_key: None,
        draws: vec![Draw::Svg {
            x: glyph_inset,
            y: glyph_inset,
            w: CLOSE_GLYPH,
            h: CLOSE_GLYPH,
            color: GRAY_40,
            icon_id: icon_id.id,
            anti_alias: true,
            fills: Vec::new(),
        }],
    }
}

/// The settings-tray hint in the bottom-right, absolutely positioned so it sits
/// outside the column layout and shifts nothing. Carried over from the legacy
/// `connect_info` screen, which said the same thing about a swipe up.
fn tray_hint(intl: &Intl, tier: Tier, icon_id: Icon) -> Node {
    let hint = format_message!(
        intl,
        default_message: "To access the controls, IP and Wi-Fi info, <b>swipe down</b>",
        description: "Device-info connect screen, corner hint; <b> marks the gesture that opens the settings tray, drawn bold, and may go wherever the sentence needs it",
        values: { b: bold },
    );
    let hint = runs(&hint).into_iter().map(|run| Span {
        weight: run.bold.then_some(FontWeight::BOLD),
        color: run.bold.then_some(WHITE),
        ..Span::plain(run.text)
    });
    let (glyph_width, glyph_height) = icon_id.size;
    let glyph = Node::Canvas {
        props: PropsData {
            width: glyph_width,
            height: glyph_height,
            ..PropsData::default()
        },
        touch_key: None,
        draws: vec![Draw::Svg {
            x: 0.0,
            y: 0.0,
            w: glyph_width,
            h: glyph_height,
            color: WHITE,
            icon_id: icon_id.id,
            anti_alias: true,
            fills: Vec::new(),
        }],
    };
    row(
        PropsData {
            // The close target's own band, so the two corner affordances
            // sit on one line however tall the hint's own content is.
            height: CLOSE_TARGET,
            cross_align: CrossAlign::Center,
            gap: TRAY_HINT_GAP,
            inset_top: CORNER_INSET,
            inset_left: CORNER_INSET,
            ..PropsData::default()
        },
        [
            paragraph(
                style(tier.content, GRAY_40, FontWeight::REGULAR, TextAlign::Right).into(),
                hint,
            ),
            glyph,
        ],
    )
}

/// A flag's touch target, a third wider than the close glyph's:
/// it is tapped with a fingertip on the first screen, not felt for in a corner.
const FLAG_TARGET: f32 = 64.0;
/// A flag's diameter inside its target.
const FLAG_SIZE: f32 = 48.0;
/// Stroke of the black ring that crops a flag to its circle:
/// its inner edge is the circle, its outer edge as far as a flag may reach.
const FLAG_RING: f32 = 12.0;
const _: () = assert!(
    FLAG_SIZE / 2.0 + FLAG_RING >= FLAG_SIZE * FRAC_1_SQRT_2,
    "the ring must reach a square flag's corners"
);
/// How much of a flag not current is veiled.
const FLAG_DIM: f32 = 0.6;

/// The size a flag of `viewbox` draws at, centred on its circle:
/// covering the circle, unless that would push its corners past the ring.
fn flag_extent((width, height): (f32, f32)) -> (f32, f32) {
    let cover = FLAG_SIZE / width.min(height);
    let masked = (FLAG_SIZE + 2.0 * FLAG_RING) / width.hypot(height);
    let scale = cover.min(masked);
    (width * scale, height * scale)
}

const LANGUAGE_KEY_PREFIX: &str = "language:";

/// The touch key of a language's chip in the switch.
pub(crate) fn language_key(language: Language) -> String {
    format!("{LANGUAGE_KEY_PREFIX}{}", language.tag())
}

fn language_for_key(key: &str) -> Option<Language> {
    key.strip_prefix(LANGUAGE_KEY_PREFIX)
        .and_then(|tag| Language::parse(tag).ok())
}

/// Whether `view` offers the language switch: the screens a person reads
/// instructions from and may want in another language, not the ones that pass by themselves.
///
/// Kept beside the screens rather than derived from the FSM,
/// so adding a view forces an answer here.
pub(crate) fn offers_language_switch(view: &DeviceInfoView) -> bool {
    match view {
        // The AP's own screen and the wired address; without an AP, the board
        // that has no Wi-Fi waits on its cable while the other waits on the AP.
        DeviceInfoView::SetupStart { ap, uplinks } => ap.is_some() || !uplinks.wifi,
        DeviceInfoView::ChooseWifi { .. } => true,
        // Its header holds its own controls,
        // and the list offers the switch a tap back.
        DeviceInfoView::ManualWifi(_)
        // The screens before the settings step have offered the switch.
        | DeviceInfoView::SetupConnectInfo { .. }
        | DeviceInfoView::TurningApOff
        | DeviceInfoView::SetupConnecting { .. }
        | DeviceInfoView::SetupConnected { .. }
        | DeviceInfoView::SetupCompleted { .. }
        | DeviceInfoView::SetupError { .. }
        | DeviceInfoView::SetupFatal { .. }
        | DeviceInfoView::UpgradeSuccess
        | DeviceInfoView::Connecting { .. }
        | DeviceInfoView::Success { .. }
        | DeviceInfoView::Failed { .. }
        | DeviceInfoView::Done => false,
    }
}

/// A language with a flag: the flag in a `FLAG_TARGET` touch target,
/// cropped to a circle by a black ring, since the renderer has no clip and the screen is black.
/// The one not current is veiled rather than recoloured, since a flag's colours are the flag.
/// `flag_x` is the flag's offset within the target: centred, or flush with a column's edge.
/// `scale` shrinks the whole chip, target, flag and ring alike.
fn flag_chip(language: Language, flag: Icon, current: bool, flag_x: f32, scale: f32) -> Node {
    let (target, size, ring) = (FLAG_TARGET * scale, FLAG_SIZE * scale, FLAG_RING * scale);
    let (cx, cy) = (flag_x + size / 2.0, target / 2.0);
    let (w, h) = flag_extent(flag.size);
    let (w, h) = (w * scale, h * scale);
    let mut draws = vec![
        Draw::Svg {
            x: cx - w / 2.0,
            y: cy - h / 2.0,
            w,
            h,
            color: TRANSPARENT,
            icon_id: flag.id,
            anti_alias: true,
            fills: Vec::new(),
        },
        Draw::Arc {
            cx,
            cy,
            radius: f32::midpoint(size, ring),
            start_angle: 0.0,
            end_angle: TAU,
            width: ring,
            fill: ArcFill::Solid(BLACK),
            segments: ArcSegments::Continuous,
            cap: ArcCap::Butt,
        },
    ];
    if !current {
        draws.push(Draw::Circle {
            cx,
            cy,
            r: size / 2.0,
            fill: Fill::Solid(BLACK.with_alpha(FLAG_DIM)),
        });
    }
    Node::Canvas {
        props: PropsData {
            width: target,
            height: target,
            ..PropsData::default()
        },
        touch_key: Some(language_key(language)),
        draws,
    }
}

/// A language whose pack brings no flag, named in itself.
fn name_chip(choice: &LanguageChoice, current: bool) -> Node {
    Node::Button {
        id: language_key(choice.language),
        label: choice.native_name.clone(),
        style: if current {
            ButtonStyle::Secondary
        } else {
            ButtonStyle::Ghost
        },
        size: ButtonSize::Small,
        icon_id: None,
        disabled: false,
        stretch: false,
        skin: None,
    }
}

/// The language switch a screen places: it draws the chips and keys their touch targets;
/// the screen only says where.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Switch<'a> {
    pub(crate) choices: &'a [LanguageChoice],
    pub(crate) current: Option<Language>,
}

/// Whether a screen draws the language switch, and the chip it marks current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageSwitch {
    Hidden,
    /// `current` is `None` while the device speaks none of the languages it offers.
    Shown {
        current: Option<Language>,
    },
}

impl Switch<'_> {
    fn render(self, placement: PropsData, flag_x: f32, scale: f32) -> Node {
        row(
            PropsData {
                height: FLAG_TARGET * scale,
                cross_align: CrossAlign::Center,
                ..placement
            },
            self.choices.iter().map(|choice| {
                let current = Some(choice.language) == self.current;
                match choice.flag {
                    Some(flag) => flag_chip(choice.language, flag, current, flag_x, scale),
                    None => name_chip(choice, current),
                }
            }),
        )
    }

    fn line(self) -> Node {
        self.render(PropsData::default(), 0.0, 1.0)
    }

    fn centred_line(self) -> Node {
        self.render(PropsData::default(), (FLAG_TARGET - FLAG_SIZE) / 2.0, 1.0)
    }

    /// Chips `target` tall, each flag flush right so the last ends on the column's edge.
    fn line_of(self, target: f32) -> Node {
        let scale = target / FLAG_TARGET;
        self.render(
            PropsData::default(),
            (FLAG_TARGET - FLAG_SIZE) * scale,
            scale,
        )
    }

    fn corner(self) -> Node {
        self.render(
            PropsData {
                inset_top: CORNER_INSET,
                inset_left: CORNER_INSET,
                ..PropsData::default()
            },
            (FLAG_TARGET - FLAG_SIZE) / 2.0,
            1.0,
        )
    }

    fn placed(switch: Option<Self>, tier: Tier) -> (Option<Node>, Option<Node>) {
        match (switch, tier.switch) {
            (Some(switch), SwitchPlacement::Line) => (Some(switch.line()), None),
            (Some(switch), SwitchPlacement::Corner) => (None, Some(switch.corner())),
            (None, _) => (None, None),
        }
    }
}

fn cornered(tree: Node, corner: Option<Node>) -> Node {
    match corner {
        Some(corner) => overlaid(tree, corner),
        None => tree,
    }
}

/// Whether a touch anywhere on `view` closes it, which is what the close glyph
/// advertises.
///
/// The setup screens ignore touch, and the post-upgrade screen hands over
/// to the connect flow rather than closing, so on either an X would promise
/// something that does not happen. Kept beside the screens
/// rather than derived from the FSM so adding a view forces an answer here.
fn dismisses_on_touch(view: &DeviceInfoView) -> bool {
    match view {
        DeviceInfoView::Connecting { .. }
        | DeviceInfoView::Success { .. }
        | DeviceInfoView::Failed { .. } => true,
        // Only once the setup is done; the FSM decides, since the answer
        // turns on a lifecycle state no view carries.
        DeviceInfoView::SetupFatal { dismissible, .. }
        | DeviceInfoView::SetupError { dismissible } => *dismissible,
        DeviceInfoView::SetupStart { .. }
        | DeviceInfoView::ChooseWifi { .. }
        | DeviceInfoView::ManualWifi(_)
        | DeviceInfoView::TurningApOff
        | DeviceInfoView::SetupConnecting { .. }
        | DeviceInfoView::SetupConnected { .. }
        | DeviceInfoView::SetupConnectInfo { .. }
        | DeviceInfoView::SetupCompleted { .. }
        | DeviceInfoView::UpgradeSuccess
        | DeviceInfoView::Done => false,
    }
}

/// The touch keys a screen draws held while a finger is on them.
struct Presses(Vec<String>);

impl Presses {
    fn on(view: &DeviceInfoView, wifi_page: Option<Page<'_>>) -> Self {
        if let DeviceInfoView::ManualWifi(manual) = view {
            return Self(choose_wifi::manual_keys(manual));
        }
        Self(
            wifi_page
                .into_iter()
                .flat_map(ListKey::all_on)
                .map(|target| target.key())
                .collect(),
        )
    }

    /// The one under a finger, as the tree last hit-tested it.
    fn held(&self, tree: &TreeUi) -> Option<&str> {
        self.0
            .iter()
            .find(|key| tree.is_pressed(key))
            .map(String::as_str)
    }
}

/// The page of networks `view` shows on `tier`:
/// the only screen with controls that show a press or turn a page.
fn shown_wifi_page(view: &DeviceInfoView, tier: Tier) -> Option<Page<'_>> {
    match view {
        DeviceInfoView::ChooseWifi { networks, page, .. } => {
            Some(networks.page(*page, tier.wifi_setup.rows))
        }
        DeviceInfoView::SetupStart { .. }
        | DeviceInfoView::ManualWifi(_)
        | DeviceInfoView::TurningApOff
        | DeviceInfoView::SetupConnecting { .. }
        | DeviceInfoView::SetupConnected { .. }
        | DeviceInfoView::SetupConnectInfo { .. }
        | DeviceInfoView::SetupCompleted { .. }
        | DeviceInfoView::SetupError { .. }
        | DeviceInfoView::SetupFatal { .. }
        | DeviceInfoView::UpgradeSuccess
        | DeviceInfoView::Connecting { .. }
        | DeviceInfoView::Success { .. }
        | DeviceInfoView::Failed { .. }
        | DeviceInfoView::Done => None,
    }
}

/// Put an absolutely-positioned node on a screen, outside its column layout.
fn overlaid(tree: Node, node: Node) -> Node {
    let Node::Row(props, mut columns) = tree else {
        panic!("BUG: every screen is rooted in a row");
    };
    columns.push(node);
    Node::Row(props, columns)
}

/// Put the close glyph on a screen, outside its column layout.
fn dismissable(tree: Node, icon_id: Icon) -> Node {
    overlaid(tree, close_affordance(icon_id))
}

/// One full-height column of a screen: its blocks packed under the top inset,
/// or centered in the full height.
fn screen_column(tier: Tier, justify: Justify, children: Vec<Node>) -> Node {
    let mut nodes = match justify {
        Justify::Start => vec![fixed_height(tier.top_inset)],
        Justify::Center | Justify::End | Justify::SpaceBetween => Vec::new(),
    };
    nodes.extend(children);
    col(
        PropsData {
            flex: 1.0,
            cross_align: CrossAlign::Center,
            justify_content: justify,
            gap: tier.gap,
            ..PropsData::default()
        },
        nodes,
    )
}

/// A label stacked tightly above the value it introduces.
fn labeled(tier: Tier, label: &str, value: Node) -> Node {
    col(
        PropsData {
            cross_align: CrossAlign::Center,
            gap: tier.label_gap,
            ..PropsData::default()
        },
        [content(tier, label, TextAlign::Center), value],
    )
}

fn ssid_line(intl: &Intl, tier: Tier, ssid: &str) -> Node {
    let label = format_message!(
        intl,
        default_message: "Wi-Fi SSID",
        description: "Device-info label above the name of the Wi-Fi network joined or offered",
    );
    labeled(
        tier,
        &label,
        text(
            ssid,
            style(
                tier.subtitle,
                VIOLET_50,
                FontWeight::REGULAR,
                TextAlign::Center,
            ),
        ),
    )
}

fn ssid_lines(intl: &Intl, tier: Tier, ssid: Option<&str>) -> Vec<Node> {
    if let Some(ssid) = ssid {
        vec![ssid_line(intl, tier, ssid)]
    } else {
        let waiting = format_message!(
            intl,
            default_message: "Waiting for Wi-Fi connection",
            description: "Device-info connect progress line while no network is joined yet",
        );
        vec![content(tier, &waiting, TextAlign::Center)]
    }
}

/// The icon + text stack both templates are built from.
fn template_children(
    intl: &Intl,
    tier: Tier,
    flow_kind: Option<FlowKind>,
    icon_node: Node,
    title_text: &str,
    lines: Vec<Node>,
) -> Vec<Node> {
    let mut children = Vec::new();
    if let Some(flow_kind) = flow_kind {
        children.push(eyebrow(intl, tier, flow_kind));
    }
    children.push(icon_node);
    children.push(title(tier, title_text, TextAlign::Center));
    children.extend(lines);
    children
}

/// The icon + text template shared by the simple screens.
fn template_tree(
    intl: &Intl,
    tier: Tier,
    justify: Justify,
    flow_kind: Option<FlowKind>,
    icon_id: Icon,
    title_text: &str,
    lines: Vec<Node>,
) -> Node {
    template_tree_with_icon_width(
        intl,
        tier,
        tier.icon_width.other,
        justify,
        flow_kind,
        icon_id,
        title_text,
        lines,
    )
}

/// `template_tree` for a screen that sizes its artwork on its own.
#[expect(
    clippy::too_many_arguments,
    reason = "`template_tree`'s arguments and the icon width it would otherwise pick"
)]
fn template_tree_with_icon_width(
    intl: &Intl,
    tier: Tier,
    icon_width: f32,
    justify: Justify,
    flow_kind: Option<FlowKind>,
    icon_id: Icon,
    title_text: &str,
    lines: Vec<Node>,
) -> Node {
    screen(
        tier,
        vec![screen_column(
            tier,
            justify,
            template_children(
                intl,
                tier,
                flow_kind,
                icon_within(icon_id, icon_width),
                title_text,
                lines,
            ),
        )],
    )
}

/// A screen of two columns either side of a rule, the right one `qr_column_width` wide.
fn split_screen(tier: Tier, left: Node, right: Node) -> Node {
    screen(
        tier,
        vec![
            fixed_width(SCREEN_EDGE_INSET),
            left,
            vertical_separator(tier),
            row(
                PropsData {
                    width: tier.qr_column_width,
                    ..PropsData::default()
                },
                [right],
            ),
            fixed_width(SCREEN_EDGE_INSET),
        ],
    )
}

/// `template_tree` with the setup wizard's QR column to its right.
/// The setup screen with its AP up is the only screen laid out this way,
/// so the eyebrow is on, the stack packs to the top,
/// and it is that screen's icon width the stack draws within.
fn template_tree_with_qr(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    icon_id: Icon,
    title_text: &str,
    lines: Vec<Node>,
    setup_url: &str,
) -> Node {
    split_screen(
        tier,
        screen_column(
            tier,
            Justify::Start,
            template_children(
                intl,
                tier,
                Some(flow_kind),
                icon_within(icon_id, tier.icon_width.ap_up),
                title_text,
                lines,
            ),
        ),
        qr_column(intl, tier, setup_url),
    )
}

/// The setup wizard's address as a QR code under a headline for a client
/// that joined the AP but did not open the wizard, and spelled out under it.
/// Centered rather than packed, since its stack leaves no room for a top inset.
fn qr_column(intl: &Intl, tier: Tier, setup_url: &str) -> Node {
    let nothing_happens = format_message!(
        intl,
        default_message: "Connected but nothing happens?",
        description: "Device-info setup, first line of the headline above the QR code",
    );
    let scan = format_message!(
        intl,
        default_message: "Scan the code!",
        description: "Device-info setup, second line of the headline above the QR code",
    );
    let open_directly = format_message!(
        intl,
        default_message: "Or open directly in browser:",
        description: "Device-info QR column, label above the address the code encodes",
    );
    let headline = col(
        PropsData {
            cross_align: CrossAlign::Center,
            gap: HEADLINE_GAP,
            ..PropsData::default()
        },
        [nothing_happens, scan].map(|line| title_small(tier, &line, TextAlign::Center)),
    );
    screen_column(
        tier,
        Justify::Center,
        vec![
            headline,
            qr(setup_url, tier.qr_column),
            labeled(
                tier,
                &open_directly,
                content(tier, setup_url, TextAlign::Center),
            ),
        ],
    )
}

/// The rule between the two columns of a split screen, centered on the panel.
fn vertical_separator(tier: Tier) -> Node {
    col(
        PropsData {
            justify_content: Justify::Center,
            ..PropsData::default()
        },
        [Node::Canvas {
            props: PropsData {
                width: 1.0,
                height: tier.separator_height,
                ..PropsData::default()
            },
            touch_key: None,
            draws: vec![Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: tier.separator_height,
                fill: Fill::Solid(GRAY_60),
            }],
        }],
    )
}

fn connected_info_tree(
    intl: &Intl,
    tier: Tier,
    icon_id: Icon,
    title_text: &str,
    ip: Ipv4Addr,
    switch: Option<Switch<'_>>,
    action: Option<Node>,
) -> Node {
    connected_info_url_tree(
        intl,
        tier,
        icon_id,
        title_text,
        &format!("http://{ip}/"),
        switch,
        action,
    )
}

/// `action` goes under the lines, a control rather than another way to the page.
fn connected_info_url_tree(
    intl: &Intl,
    tier: Tier,
    icon_id: Icon,
    title_text: &str,
    url: &str,
    switch: Option<Switch<'_>>,
    action: Option<Node>,
) -> Node {
    let or_scan = format_message!(
        intl,
        default_message: "or scan the QR code",
        description: "Device-info connect screen, under the address: the QR code beside it opens the same page",
    );
    // The action's lines take their room from the icon's margin,
    // keeping the column clear of the panel's edges.
    let icon_margin = if action.is_some() {
        tier.icon_margin * 2.0 / 3.0
    } else {
        tier.icon_margin
    };
    let logo = col(
        PropsData {
            margin: icon_margin,
            ..PropsData::default()
        },
        [icon_within(icon_id, tier.icon_width.connect_info)],
    );

    let (switch_line, switch_corner) = Switch::placed(switch, tier);
    let text_section = col(
        PropsData::default(),
        [
            logo,
            title(tier, title_text, TextAlign::Left),
            subtitle(tier, url, TextAlign::Left),
            title(tier, &or_scan, TextAlign::Left),
        ]
        .into_iter()
        .chain(
            action
                .into_iter()
                .flat_map(|action| [fixed_height(BLOCK_GAP), action]),
        )
        // Set off by two block gaps, so it reads as a control under the lines, not a fourth one.
        .chain(
            switch_line
                .into_iter()
                .flat_map(|line| [fixed_height(2.0 * tier.gap), line]),
        ),
    );

    let qr_section = col(PropsData::default(), [qr(url, tier.qr)]);

    let tree = row(
        PropsData {
            background: BLACK,
            cross_align: CrossAlign::Center,
            ..PropsData::default()
        },
        [
            fixed_width(tier.horizontal_space),
            text_section,
            spacer(),
            qr_section,
            fixed_width(tier.horizontal_space),
        ],
    );
    cornered(tree, switch_corner)
}

/// Icon, title and detail lines of a connect-progress screen for `link`.
fn connecting_parts(
    intl: &Intl,
    tier: Tier,
    icons: &DeviceInfoIcons,
    link: &Link,
) -> (Icon, String, Vec<Node>) {
    match link {
        Link::Wifi { ssid } => (
            icons.wifi,
            format_lazy(intl, &CONNECTING_TITLE),
            ssid_lines(intl, tier, ssid.as_deref()),
        ),
        Link::Cable => (
            icons.ethernet,
            format_lazy(intl, &CONNECTING_CABLE_TITLE),
            Vec::new(),
        ),
    }
}

/// The setup flow's connect progress: shown while joining the chosen network,
/// and again while the uplink's address is still pending.
fn setup_connecting_tree(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    icons: &DeviceInfoIcons,
    link: &Link,
) -> Node {
    let (icon_id, title_text, lines) = connecting_parts(intl, tier, icons, link);
    template_tree(
        intl,
        tier,
        Justify::Start,
        Some(flow_kind),
        icon_id,
        &title_text,
        lines,
    )
}

/// The operational flow's connect progress: the setup screen's parts, centered
/// and saying what the device is still waiting for.
fn connecting_tree(intl: &Intl, tier: Tier, icons: &DeviceInfoIcons, link: &Link) -> Node {
    let (icon_id, title_text, mut lines) = connecting_parts(intl, tier, icons, link);
    lines.push(content(
        tier,
        &format_lazy(intl, &WAITING_FOR_IP),
        TextAlign::Center,
    ));
    template_tree(
        intl,
        tier,
        Justify::Center,
        None,
        icon_id,
        &title_text,
        lines,
    )
}

/// First-boot / reconfiguration AP screen.
/// The pending variant shows while the AP is still coming up,
/// or asks for the cable where there is no AP to wait for.
#[expect(
    clippy::too_many_arguments,
    reason = "the formatter, the panel, the flow, the artwork, the device, its AP and uplinks, and the switch"
)]
fn setup_start_tree(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    icons: &DeviceInfoIcons,
    device_icon: Icon,
    device_name: &str,
    ap: Option<&AccessPoint>,
    uplinks: Uplinks,
    switch: Option<Switch<'_>>,
) -> Node {
    let cable_hint = || content(tier, &format_lazy(intl, &CABLE_HINT), TextAlign::Center);
    match ap {
        // Setup over a wired uplink: no AP to join, so no WiFi column -
        // only the wizard address as text and QR code.
        Some(ap) if ap.ssid.is_empty() => {
            let open_at = format_lazy(intl, &OPEN_BROWSER_AT);
            connected_info_url_tree(
                intl,
                tier,
                device_icon,
                &open_at,
                &ap.setup_url,
                switch,
                None,
            )
        }
        Some(ap) => {
            let join = format_message!(
                intl,
                default_message: "Connect to {device_name} Wi-Fi",
                description: "Device-info setup title asking to join the device's own network; device_name is the product name",
                values: { device_name: device_name },
            );
            let (switch_line, switch_corner) = Switch::placed(switch, tier);
            let mut lines = vec![ssid_line(intl, tier, &ap.ssid)];
            if uplinks.ethernet {
                lines.push(cable_hint());
            }
            lines.extend(switch_line);
            let tree = template_tree_with_qr(
                intl,
                tier,
                flow_kind,
                tier.ap_up_icon.pick(icons),
                &join,
                lines,
                &ap.setup_url,
            );
            cornered(tree, switch_corner)
        }
        None if !uplinks.wifi => {
            let connect_cable = format_lazy(intl, &CONNECT_CABLE_TITLE);
            let (switch_line, switch_corner) = Switch::placed(switch, tier);
            let tree = template_tree(
                intl,
                tier,
                Justify::Start,
                Some(flow_kind),
                device_icon,
                &connect_cable,
                switch_line.into_iter().collect(),
            );
            cornered(tree, switch_corner)
        }
        // The authored illustration on every tier, unlike the screen above:
        // this variant holds the panel on its own, so there is nothing per-panel
        // to choose between.
        None => template_tree_with_icon_width(
            intl,
            tier,
            tier.icon_width.ap_pending,
            Justify::Start,
            Some(flow_kind),
            icons.wifi_connect,
            &format_lazy(intl, &SETUP_AP_PENDING_TITLE),
            uplinks.ethernet.then(cable_hint).into_iter().collect(),
        ),
    }
}

/// The device's address for the wizard, or the connect progress while it has none.
#[expect(
    clippy::too_many_arguments,
    reason = "the formatter, the panel, the flow, the artwork, the device and its name, its address and link, the controls that skip the settings, and the switch"
)]
fn setup_connect_info_tree(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    icons: &DeviceInfoIcons,
    device_icon: Icon,
    ip: Option<Ipv4Addr>,
    link: &Link,
    skip: SkipControls<'_>,
    device_name: &str,
    panel: (u32, u32),
    switch: Option<Switch<'_>>,
) -> Node {
    match ip {
        Some(ip) => {
            let title_text = format_message!(
                intl,
                default_message: "Complete the setup{br}by accessing",
                description: "Device-info setup title above the device address; {br} is the line break between its two lines",
                values: { br: "\n" },
            );
            let page = connected_info_tree(
                intl,
                tier,
                device_icon,
                &title_text,
                ip,
                switch,
                skip_setup::button(intl, tier, skip),
            );
            skip_setup::dialog_over(page, intl, skip, device_name, panel)
        }
        None => setup_connecting_tree(intl, tier, flow_kind, icons, link),
    }
}

/// Setup failure the overlay cannot clear: waiting out bmc's restart,
/// or asking the user for one.
fn setup_fatal_tree(
    intl: &Intl,
    tier: Tier,
    icons: &DeviceInfoIcons,
    device_name: &str,
    restarting: bool,
) -> Node {
    let (icon_id, line) = if restarting {
        let line = format_message!(
            intl,
            default_message: "Restarting {device_name}...",
            description: "Device-info setup failure line while the BMC application restarts the device; device_name is the product name",
            values: { device_name: device_name },
        );
        (icons.refresh, line)
    } else {
        let line = format_message!(
            intl,
            default_message: "Restart {device_name} to try again",
            description: "Device-info setup failure line asking the user to restart; device_name is the product name",
            values: { device_name: device_name },
        );
        (icons.error, line)
    };
    template_tree(
        intl,
        tier,
        Justify::Center,
        None,
        icon_id,
        &format_lazy(intl, &SETUP_FATAL_TITLE),
        vec![content(tier, &line, TextAlign::Center)],
    )
}

fn turning_ap_off_tree(intl: &Intl, tier: Tier, flow_kind: FlowKind, ethernet: Icon) -> Node {
    let title_text = match flow_kind {
        FlowKind::FirstBoot => format_message!(
            intl,
            default_message: "Your device is being set up...",
            description: "Device-info title while a miner leaves its setup network for the chosen one",
        ),
        FlowKind::WifiReconfiguration => format_message!(
            intl,
            default_message: "Switching to the Ethernet cable...",
            description: "Device-info title while a device redoing its Wi-Fi gives up its setup network and continues over its Ethernet cable",
        ),
    };
    template_tree(
        intl,
        tier,
        Justify::Start,
        Some(flow_kind),
        ethernet,
        &title_text,
        Vec::new(),
    )
}

fn setup_connected_tree(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    wifi: Icon,
    device_name: &str,
    ssid: Option<&str>,
) -> Node {
    let title_text = format_message!(
        intl,
        default_message: "Your {device_name} is connected!",
        description: "Device-info setup title once the chosen Wi-Fi is joined; device_name is the product name",
        values: { device_name: device_name },
    );
    template_tree(
        intl,
        tier,
        Justify::Start,
        Some(flow_kind),
        wifi,
        &title_text,
        ssid_lines(intl, tier, ssid),
    )
}

fn setup_completed_tree(
    intl: &Intl,
    tier: Tier,
    flow_kind: FlowKind,
    icons: &DeviceInfoIcons,
    device_name: &str,
    finish: SetupFinish,
) -> Node {
    let title_text = format_message!(
        intl,
        default_message: "{device_name} is ready!",
        description: "Device-info title once setup is complete; device_name is the product name",
        values: { device_name: device_name },
    );
    match finish {
        SetupFinish::InBrowser => {
            let login = format_message!(
                intl,
                default_message: "Login to continue",
                description: "Device-info line under the ready title, pointing at the web UI login",
            );
            template_tree(
                intl,
                tier,
                Justify::Start,
                Some(flow_kind),
                icons.success,
                &title_text,
                vec![content(tier, &login, TextAlign::Center)],
            )
        }
        SetupFinish::OnDevice => {
            let tree = template_tree(
                intl,
                tier,
                Justify::Center,
                // The tray hint takes the top edge the flow's name would share.
                None,
                icons.success,
                &title_text,
                Vec::new(),
            );
            overlaid(tree, tray_hint(intl, tier, icons.swipe_down))
        }
    }
}

fn setup_error_tree(intl: &Intl, tier: Tier, flow_kind: FlowKind, wifi_error: Icon) -> Node {
    let title_text = format_message!(
        intl,
        default_message: "Could not connect. Please try again.",
        description: "Device-info setup title when joining the chosen Wi-Fi failed",
    );
    template_tree(
        intl,
        tier,
        Justify::Start,
        Some(flow_kind),
        wifi_error,
        &title_text,
        Vec::new(),
    )
}

fn upgrade_success_tree(intl: &Intl, tier: Tier, success: Icon) -> Node {
    template_tree(
        intl,
        tier,
        Justify::Center,
        None,
        success,
        &format_lazy(intl, &UPGRADE_SUCCESS_TITLE),
        Vec::new(),
    )
}

/// Operational-boot connect info, with the hint to the tray in its corner.
fn success_tree(
    intl: &Intl,
    tier: Tier,
    device_icon: Icon,
    swipe_down: Icon,
    ip: Ipv4Addr,
) -> Node {
    let title_text = format_message!(
        intl,
        default_message: "Access the device at",
        description: "Device-info connect-info title above the device address after boot",
    );
    overlaid(
        connected_info_tree(intl, tier, device_icon, &title_text, ip, None, None),
        tray_hint(intl, tier, swipe_down),
    )
}

/// The boot connect that got no address: over Wi-Fi, the network it tried;
/// over the cable, a pointer at the cable.
fn failed_tree(intl: &Intl, tier: Tier, icons: &DeviceInfoIcons, link: &Link) -> Node {
    let (icon_id, title_text, lines) = match link {
        Link::Wifi { ssid } => {
            let title_text = format_message!(
                intl,
                default_message: "Problem with connection",
                description: "Device-info title when the boot connect got no address",
            );
            let no_ip = format_message!(
                intl,
                default_message: "No IP address assigned",
                description: "Device-info line under the connection-problem title",
            );
            let mut lines = ssid_lines(intl, tier, ssid.as_deref());
            lines.push(content(tier, &no_ip, TextAlign::Center));
            (icons.wifi_error, title_text, lines)
        }
        Link::Cable => {
            let check_cable = format_lazy(intl, &CHECK_CABLE);
            let lines = vec![content(tier, &check_cable, TextAlign::Center)];
            (
                icons.ethernet_error,
                format_lazy(intl, &NO_NETWORK_TITLE),
                lines,
            )
        }
    };
    template_tree(
        intl,
        tier,
        Justify::Center,
        None,
        icon_id,
        &title_text,
        lines,
    )
}

/// `panel` is the whole screen's size, which a dialog lays itself out in.
/// `pressed` is the touch key under a finger, for the screens that show one held.
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "the formatter, the view, its artwork and panel, the device, the flow, the switch, and the press and its ripple"
)]
pub fn build_device_info_tree(
    intl: &Intl,
    view: &DeviceInfoView,
    icons: &DeviceInfoIcons,
    tier: Tier,
    panel: (u32, u32),
    device_name: &str,
    miner: bool,
    flow_kind: FlowKind,
    switch: Option<Switch<'_>>,
    pressed: Option<&str>,
    ripple: Option<(&str, RippleSample)>,
) -> Option<Node> {
    // The screens picture the device itself; a miner is not a desktop clock.
    let device_icon = if miner {
        icons.miner
    } else {
        icons.desktop_clock
    };
    let switch = switch.filter(|_| offers_language_switch(view));
    let tree = match view {
        DeviceInfoView::SetupStart { ap, uplinks } => setup_start_tree(
            intl,
            tier,
            flow_kind,
            icons,
            device_icon,
            device_name,
            ap.as_ref(),
            *uplinks,
            switch,
        ),
        DeviceInfoView::ChooseWifi {
            networks,
            page,
            refreshing,
            ways,
            uplinks,
            failure,
        } => choose_wifi::tree(
            intl,
            tier,
            flow_kind,
            icons,
            networks.page(*page, tier.wifi_setup.rows),
            *refreshing,
            ways,
            *uplinks,
            failure.as_ref(),
            switch,
            pressed,
        ),
        DeviceInfoView::ManualWifi(manual) => {
            choose_wifi::manual_tree(intl, tier, icons, manual, pressed)
        }
        DeviceInfoView::TurningApOff => turning_ap_off_tree(intl, tier, flow_kind, icons.ethernet),
        DeviceInfoView::SetupConnecting { link } => {
            setup_connecting_tree(intl, tier, flow_kind, icons, link)
        }
        DeviceInfoView::SetupConnected { ssid } => setup_connected_tree(
            intl,
            tier,
            flow_kind,
            icons.wifi,
            device_name,
            ssid.as_deref(),
        ),
        DeviceInfoView::SetupConnectInfo { ip, link, skip } => setup_connect_info_tree(
            intl,
            tier,
            flow_kind,
            icons,
            device_icon,
            *ip,
            link,
            SkipControls {
                stage: *skip,
                ripple,
            },
            device_name,
            panel,
            switch,
        ),
        DeviceInfoView::SetupCompleted { finish } => {
            setup_completed_tree(intl, tier, flow_kind, icons, device_name, *finish)
        }
        DeviceInfoView::SetupError { .. } => {
            setup_error_tree(intl, tier, flow_kind, icons.wifi_error)
        }
        DeviceInfoView::SetupFatal { restarting, .. } => {
            setup_fatal_tree(intl, tier, icons, device_name, *restarting)
        }
        DeviceInfoView::UpgradeSuccess => upgrade_success_tree(intl, tier, icons.success),
        DeviceInfoView::Connecting { link } => connecting_tree(intl, tier, icons, link),
        DeviceInfoView::Success { ip } => {
            success_tree(intl, tier, device_icon, icons.swipe_down, *ip)
        }
        DeviceInfoView::Failed { link } => failed_tree(intl, tier, icons, link),
        DeviceInfoView::Done => return None,
    };
    Some(if dismisses_on_touch(view) {
        dismissable(tree, icons.close)
    } else {
        tree
    })
}

/// A drawn frame: what it asks of the schedule,
/// and what its touches released on, if anything.
#[derive(Debug, Default)]
pub struct DeviceInfoFrame {
    pub outcome: RenderOutcome,
    pub picked: Option<Language>,
    pub wifi_tap: Option<WifiTap>,
    pub(crate) skip_tap: Option<SkipKey>,
    /// The page of networks drawn, after a shorter list moved it to its last.
    pub shown_page: Option<usize>,
}

/// Draw `view`, with the language switch where `language_switch` shows it.
#[expect(
    clippy::too_many_arguments,
    reason = "the view, its wording, the board it addresses, the flow, the language switch and the frame"
)]
pub fn render_device_info(
    r: &mut dyn Renderer,
    size: (u32, u32),
    state: &mut DeviceInfoRenderState,
    view: &DeviceInfoView,
    intl: &Intl,
    device_name: &str,
    miner: bool,
    flow_kind: FlowKind,
    language_switch: LanguageSwitch,
    frame: OverlayFrame,
) -> DeviceInfoFrame {
    let icons = state.ensure_icons(r);

    if *view == DeviceInfoView::Done {
        state.tree.clear();
        state.press = None;
        return DeviceInfoFrame::default();
    }
    let switch = match language_switch {
        LanguageSwitch::Hidden => None,
        LanguageSwitch::Shown { current } => {
            if offers_language_switch(view) {
                state.ensure_languages(r);
            }
            Some(Switch {
                choices: state.languages.as_deref().unwrap_or_default(),
                current,
            })
        }
    };
    let tier = tier_for(size);
    let wifi_page = shown_wifi_page(view, tier);
    // Under a dialog the list only shows.
    let dialog_up = matches!(
        view,
        DeviceInfoView::ChooseWifi {
            failure: Some(_),
            ..
        }
    );
    let touches = state.tree.resolve_input();
    Press::track(&mut state.press, &touches, frame.now);
    let ripple = state.press.as_ref().and_then(|press| {
        let sample = press.sample(frame.now)?;
        Some((press.key.as_str(), sample))
    });
    // The dialog closes on a touch and draws no press.
    let presses = Presses::on(view, wifi_page.filter(|_| !dialog_up));
    let pressed = presses.held(&state.tree);
    let build = || {
        build_device_info_tree(
            intl,
            view,
            &icons,
            tier,
            size,
            device_name,
            miner,
            flow_kind,
            switch,
            pressed,
            ripple,
        )
        .expect("BUG: every view but Done has a tree")
    };
    let clicked = touches.click.as_ref().map(|(key, _)| key.as_str());
    let rippling = state
        .press
        .as_ref()
        .is_some_and(|press| press.moving(frame.now));
    match state.tree.render(frame, size, r, intl, build) {
        Ok(tree_frame) => {
            // A control the frame just built no longer draws takes no tap.
            let clicked = clicked.filter(|key| state.tree.element_bounds(key).is_some());
            DeviceInfoFrame {
                outcome: if rippling {
                    RenderOutcome {
                        next: NextFrame::Rebuild,
                        ..tree_frame.outcome()
                    }
                } else {
                    tree_frame.outcome()
                },
                picked: clicked.and_then(language_for_key),
                wifi_tap: clicked.and_then(|key| {
                    if let DeviceInfoView::ManualWifi(manual) = view {
                        choose_wifi::manual_tap(key, manual)
                    } else {
                        ListKey::parse(key)?.tap(wifi_page?)
                    }
                }),
                skip_tap: clicked.and_then(SkipKey::parse),
                shown_page: wifi_page.map(|shown| shown.index),
            }
        }
        Err(err) => {
            tracing::error!("device-info tree render failed: {err}");
            DeviceInfoFrame::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AccessPoint, BrowserSetup, DeviceInfoRenderState, DeviceInfoView, FLAG_RING, FLAG_SIZE,
        FlowKind, Language, LanguageChoice, LanguageSwitch, Link, ManualScreen, ManualWifi,
        SetupApIcon, SetupFinish, SetupMode, SetupSkip, SetupWays, Switch, TIER_COMPACT, TIER_WIDE,
        Tier, Uplinks, build_device_info_tree, dismisses_on_touch, flag_extent, render_device_info,
        tier_for, tray_hint,
    };
    use crate::fixtures;
    use crate::wifi_list::WifiList;
    use bmc_render::partition::test_support::{add_animated_draw, move_dynamic_content};
    use bmc_render::partition::tree_static_key;
    use bmc_render::renderer::test_support::ShapingRecorder;
    use bmc_system_overlay::{FrameKind, OverlayFrame};
    use std::time::Instant;

    /// The name and panel the screens were authored against.
    const DEVICE_NAME: &str = "Braiins Deck";
    const DECK_PANEL: (u32, u32) = (1_280, 480);
    const COMPACT_PANEL: (u32, u32) = (480, 320);
    use crate::icons::{DeviceInfoIcons, Icon};
    use bmc_intl::Intl;
    use bmc_render::ui::{Draw, FontWeight, Node, SvgId, TRANSPARENT, WHITE};
    use std::net::Ipv4Addr;

    pub(super) fn english() -> Intl {
        bmc_intl::formatter(bmc_intl::Language::default())
    }

    #[test]
    fn the_tray_hint_sets_its_gesture_apart_within_one_sentence() {
        let hint = tray_hint(
            &english(),
            TIER_WIDE,
            Icon {
                id: None,
                size: (24.0, 24.0),
                tint: TRANSPARENT,
            },
        );
        let Node::Row(_, children) = &hint else {
            panic!("BUG: the hint is a row: {hint:?}");
        };
        let Some(Node::Paragraph { spans, .. }) = children.first() else {
            panic!("BUG: the hint leads with its sentence: {children:?}");
        };
        let drawn: Vec<_> = spans
            .iter()
            .map(|span| (span.text.as_str(), span.weight, span.color))
            .collect();
        assert_eq!(
            drawn,
            [
                ("To access the controls, IP and Wi-Fi info, ", None, None),
                ("swipe down", Some(FontWeight::BOLD), Some(WHITE)),
            ]
        );
    }

    const IP: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 5);
    const SETUP_URL: &str = "http://10.0.0.21/";
    const SETUP_SSID: &str = "Deck setup";
    /// The BMM101 and the BMM100.
    const BOTH: Uplinks = Uplinks {
        wifi: true,
        ethernet: true,
    };
    const CABLE_ONLY: Uplinks = Uplinks {
        wifi: false,
        ethernet: true,
    };

    fn wifi(ssid: Option<&str>) -> Link {
        Link::Wifi {
            ssid: ssid.map(str::to_owned),
        }
    }

    fn setup_ap() -> AccessPoint {
        AccessPoint {
            ssid: SETUP_SSID.to_owned(),
            setup_url: SETUP_URL.to_owned(),
        }
    }

    fn choose_wifi_views() -> [DeviceInfoView; 4] {
        let both = |joined, shown| SetupWays::Both {
            browser: BrowserSetup::through(&setup_ap(), joined),
            shown,
        };
        let view = |networks, ways, uplinks| DeviceInfoView::ChooseWifi {
            networks,
            page: 0,
            refreshing: false,
            ways,
            uplinks,
            failure: None,
        };
        [
            view(
                WifiList::new(fixtures::scan(SETUP_SSID), Some(SETUP_SSID)),
                both(false, SetupMode::OnDevice),
                Uplinks::WIFI_ONLY,
            ),
            view(
                WifiList::default(),
                both(false, SetupMode::Browser),
                Uplinks::WIFI_ONLY,
            ),
            view(
                WifiList::default(),
                both(true, SetupMode::Browser),
                Uplinks::WIFI_ONLY,
            ),
            view(WifiList::default(), SetupWays::DeviceOnly, BOTH),
        ]
    }

    /// Every view the gallery has a cell for, `Done` included.
    fn all_views() -> Vec<DeviceInfoView> {
        let mut views = vec![
            DeviceInfoView::SetupStart {
                ap: None,
                uplinks: Uplinks::WIFI_ONLY,
            },
            DeviceInfoView::SetupStart {
                ap: None,
                uplinks: BOTH,
            },
            DeviceInfoView::SetupStart {
                ap: None,
                uplinks: CABLE_ONLY,
            },
            DeviceInfoView::SetupStart {
                ap: Some(setup_ap()),
                uplinks: Uplinks::WIFI_ONLY,
            },
            DeviceInfoView::SetupStart {
                ap: Some(setup_ap()),
                uplinks: BOTH,
            },
            DeviceInfoView::SetupStart {
                ap: Some(AccessPoint {
                    ssid: String::new(),
                    setup_url: SETUP_URL.to_owned(),
                }),
                uplinks: BOTH,
            },
            DeviceInfoView::SetupConnecting { link: wifi(None) },
            DeviceInfoView::SetupConnecting { link: Link::Cable },
            DeviceInfoView::TurningApOff,
            DeviceInfoView::SetupConnected { ssid: None },
            DeviceInfoView::SetupConnectInfo {
                ip: None,
                link: wifi(None),
                skip: SetupSkip::Unavailable,
            },
            DeviceInfoView::SetupCompleted {
                finish: SetupFinish::InBrowser,
            },
            DeviceInfoView::SetupCompleted {
                finish: SetupFinish::OnDevice,
            },
            DeviceInfoView::SetupError { dismissible: false },
            DeviceInfoView::SetupError { dismissible: true },
            DeviceInfoView::SetupFatal {
                restarting: true,
                dismissible: false,
            },
            DeviceInfoView::SetupFatal {
                restarting: false,
                dismissible: false,
            },
            DeviceInfoView::SetupFatal {
                restarting: false,
                dismissible: true,
            },
            DeviceInfoView::UpgradeSuccess,
            DeviceInfoView::Connecting { link: wifi(None) },
            DeviceInfoView::Connecting { link: Link::Cable },
            DeviceInfoView::Success { ip: IP },
            DeviceInfoView::Failed { link: wifi(None) },
            DeviceInfoView::Failed { link: Link::Cable },
            DeviceInfoView::Done,
        ];
        views.extend(choose_wifi_views());
        views.extend(
            [
                SetupSkip::Unavailable,
                SetupSkip::Offered,
                SetupSkip::Asking,
                SetupSkip::Finishing,
                SetupSkip::Failed,
            ]
            .map(|skip| DeviceInfoView::SetupConnectInfo {
                ip: Some(IP),
                link: wifi(None),
                skip,
            }),
        );
        let filled = ManualWifi {
            ssid: "Hidden".to_owned(),
            password_set: true,
            ..ManualWifi::blank()
        };
        views.extend([
            DeviceInfoView::ManualWifi(ManualWifi::blank()),
            DeviceInfoView::ManualWifi(filled.clone()),
            DeviceInfoView::ManualWifi(ManualWifi {
                screen: ManualScreen::Security,
                ..filled
            }),
        ]);
        views
    }

    /// The views a board waiting on its cable shows.
    fn cable_views() -> Vec<DeviceInfoView> {
        all_views().into_iter().filter(waits_on_a_cable).collect()
    }

    /// Whether `view` is one a board waiting on its cable shows.
    /// Every variant answers for itself rather than falling through a pattern,
    /// so a new screen cannot join `all_views` and quietly escape the check.
    fn waits_on_a_cable(view: &DeviceInfoView) -> bool {
        match view {
            DeviceInfoView::SetupStart { uplinks, .. } => !uplinks.wifi,
            DeviceInfoView::SetupConnecting { link }
            | DeviceInfoView::SetupConnectInfo { link, .. }
            | DeviceInfoView::Connecting { link }
            | DeviceInfoView::Failed { link } => *link == Link::Cable,
            // Nothing here names how the device is reached: the screens that
            // do name a network are reporting a Wi-Fi join that happened.
            // The network list only ever lists Wi-Fi.
            DeviceInfoView::ChooseWifi { .. }
            | DeviceInfoView::ManualWifi(_)
            | DeviceInfoView::TurningApOff
            | DeviceInfoView::SetupConnected { .. }
            | DeviceInfoView::SetupCompleted { .. }
            | DeviceInfoView::SetupError { .. }
            | DeviceInfoView::SetupFatal { .. }
            | DeviceInfoView::UpgradeSuccess
            | DeviceInfoView::Success { .. }
            | DeviceInfoView::Done => false,
        }
    }

    /// Direct children of a container node, if any.
    pub(super) fn children(node: &Node) -> Option<&[Node]> {
        match node {
            Node::Column(_, kids)
            | Node::Row(_, kids)
            | Node::Center(_, kids)
            | Node::Scroll { children: kids, .. } => Some(kids),
            Node::Tag { content, .. } | Node::Dimmed { child: content, .. } => {
                Some(std::slice::from_ref(&**content))
            }
            Node::Paragraph { .. }
            | Node::Button { .. }
            | Node::Spacer { .. }
            | Node::Canvas { .. }
            | Node::Notification { .. }
            | Node::RelTime { .. }
            | Node::Modal { .. }
            | Node::ProgressBar { .. }
            | Node::Switcher { .. }
            | Node::Skeleton(_) => None,
        }
    }

    /// Every span the screen puts on the panel, in render order.
    pub(super) fn texts(node: &Node) -> Vec<String> {
        let mut out = Vec::new();
        if let Node::Paragraph { spans, .. } = node {
            out.extend(spans.iter().map(|span| span.text.clone()));
        }
        for kid in children(node).unwrap_or_default() {
            out.extend(texts(kid));
        }
        out
    }

    /// Every draw the screen issues, from every canvas in the tree.
    fn draws(node: &Node) -> Vec<&Draw> {
        let mut out = Vec::new();
        if let Node::Canvas { draws: own, .. } = node {
            out.extend(own.iter());
        }
        for kid in children(node).unwrap_or_default() {
            out.extend(draws(kid));
        }
        out
    }

    /// What the screen's QR codes encode.
    pub(super) fn qr_payloads(tree: &Node) -> Vec<&str> {
        draws(tree)
            .into_iter()
            .filter_map(|draw| {
                if let Draw::Qr { text, .. } = draw {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Which registered icons the screen draws.
    pub(super) fn icon_ids(tree: &Node) -> Vec<SvgId> {
        draws(tree)
            .into_iter()
            .filter_map(|draw| {
                if let Draw::Svg { icon_id, .. } = draw {
                    *icon_id
                } else {
                    None
                }
            })
            .collect()
    }

    /// Icons whose IDs all differ, so a screen reaching for the wrong one fails
    /// instead of matching the `None` every default icon shares.
    pub(super) fn distinct_icons() -> DeviceInfoIcons {
        let mut next = 1;
        let mut id = || {
            let icon = Icon {
                id: SvgId::from_wire(next),
                size: (24.0, 24.0),
                tint: TRANSPARENT,
            };
            next += 1;
            icon
        };
        DeviceInfoIcons {
            wifi: id(),
            miner: id(),
            ethernet: id(),
            ethernet_error: id(),
            wifi_connect: id(),
            wifi_error: id(),
            success: id(),
            refresh: id(),
            desktop_clock: id(),
            error: id(),
            close: id(),
            swipe_down: id(),
            wifi_signal_problem: id(),
            wifi_signal_low: id(),
            wifi_signal_fair: id(),
            wifi_signal_strong: id(),
            lock_closed: id(),
            lock_open: id(),
            refresh_glyph: id(),
            touch: id(),
            globe: id(),
            chevron_left: id(),
            chevron_right: id(),
            add: id(),
            wifi_glyph: id(),
        }
    }

    fn tree_for(view: &DeviceInfoView) -> Node {
        tree_for_flow(view, FlowKind::FirstBoot)
    }

    fn tree_for_flow(view: &DeviceInfoView, flow_kind: FlowKind) -> Node {
        build_device_info_tree(
            &english(),
            view,
            &distinct_icons(),
            tier_for(DECK_PANEL),
            DECK_PANEL,
            DEVICE_NAME,
            false,
            flow_kind,
            None,
            None,
            None,
        )
        .expect("BUG: every view but Done builds a tree")
    }

    /// The close glyph is the only absolutely positioned node on a screen.
    fn has_close(tree: &Node) -> bool {
        let Node::Row(_, columns) = tree else {
            panic!("BUG: every screen is rooted in a row");
        };
        columns
            .iter()
            .any(|node| matches!(node, Node::Canvas { props, .. } if props.inset_right.is_finite()))
    }

    #[test]
    fn every_view_but_done_builds_a_tree() {
        for view in all_views() {
            let tree = build_device_info_tree(
                &english(),
                &view,
                &DeviceInfoIcons::default(),
                tier_for(DECK_PANEL),
                DECK_PANEL,
                DEVICE_NAME,
                false,
                FlowKind::FirstBoot,
                None,
                None,
                None,
            );
            assert_eq!(
                tree.is_some(),
                view != DeviceInfoView::Done,
                "view {view:?}"
            );
        }
    }

    #[test]
    fn every_screen_renders_its_own_words() {
        let cases: Vec<(DeviceInfoView, &[&str])> = vec![
            (
                DeviceInfoView::SetupStart {
                    ap: None,
                    uplinks: Uplinks::WIFI_ONLY,
                },
                &["Initial Setup", "Starting setup Wi-Fi..."],
            ),
            (
                DeviceInfoView::SetupStart {
                    ap: Some(setup_ap()),
                    uplinks: Uplinks::WIFI_ONLY,
                },
                &[
                    "Connect to Braiins Deck Wi-Fi",
                    "Wi-Fi SSID",
                    SETUP_SSID,
                    "Scan the code!",
                    SETUP_URL,
                ],
            ),
            (
                DeviceInfoView::SetupConnecting { link: wifi(None) },
                &["Connecting to Wi-Fi...", "Waiting for Wi-Fi connection"],
            ),
            (
                DeviceInfoView::SetupConnected {
                    ssid: Some("home".to_owned()),
                },
                &["Your Braiins Deck is connected!", "Wi-Fi SSID", "home"],
            ),
            (
                DeviceInfoView::SetupConnectInfo {
                    ip: Some(IP),
                    link: wifi(None),
                    skip: SetupSkip::Unavailable,
                },
                &[
                    "Complete the setup\nby accessing",
                    "http://10.0.0.5/",
                    "or scan the QR",
                ],
            ),
            (
                DeviceInfoView::SetupConnectInfo {
                    ip: None,
                    link: wifi(Some("home")),
                    skip: SetupSkip::Unavailable,
                },
                &["Connecting to Wi-Fi...", "home"],
            ),
            (
                DeviceInfoView::SetupCompleted {
                    finish: SetupFinish::InBrowser,
                },
                &["Braiins Deck is ready!", "Login to continue"],
            ),
            (
                DeviceInfoView::SetupError { dismissible: false },
                &["Could not connect. Please try again."],
            ),
            (
                DeviceInfoView::SetupFatal {
                    restarting: true,
                    dismissible: false,
                },
                &["Problem Occurred", "Restarting Braiins Deck..."],
            ),
            (
                DeviceInfoView::SetupFatal {
                    restarting: false,
                    dismissible: false,
                },
                &["Problem Occurred", "Restart Braiins Deck to try again"],
            ),
            (DeviceInfoView::UpgradeSuccess, &["Update Finished"]),
            (
                DeviceInfoView::Connecting {
                    link: wifi(Some("home")),
                },
                &["Connecting to Wi-Fi...", "Wi-Fi SSID", "home"],
            ),
            (
                DeviceInfoView::Success { ip: IP },
                &[
                    "Access the device at",
                    "http://10.0.0.5/",
                    "To access the controls, IP and Wi-Fi info",
                    "swipe down",
                ],
            ),
            (
                DeviceInfoView::Failed { link: wifi(None) },
                &["Problem with connection", "No IP address assigned"],
            ),
        ];
        assert_screens_say(cases);
    }

    #[test]
    fn a_setup_finished_on_the_device_points_at_the_tray_instead_of_a_login() {
        let view = DeviceInfoView::SetupCompleted {
            finish: SetupFinish::OnDevice,
        };
        assert_screens_say(vec![(
            view.clone(),
            &[
                "Braiins Deck is ready!",
                "To access the controls, IP and Wi-Fi info",
                "swipe down",
            ],
        )]);
        let rendered = texts(&tree_for(&view));
        assert!(
            !rendered.iter().any(|line| line.contains("Login")),
            "no browser has the settings page open to log in from: {rendered:?}"
        );
    }

    #[test]
    fn every_cable_screen_renders_its_own_words() {
        let cases: Vec<(DeviceInfoView, &[&str])> = vec![
            (
                DeviceInfoView::SetupStart {
                    ap: None,
                    uplinks: BOTH,
                },
                &["Starting setup Wi-Fi...", "or connect the Ethernet cable"],
            ),
            (
                DeviceInfoView::SetupStart {
                    ap: None,
                    uplinks: CABLE_ONLY,
                },
                &["Initial Setup", "Connect the Ethernet cable"],
            ),
            (
                DeviceInfoView::SetupStart {
                    ap: Some(setup_ap()),
                    uplinks: BOTH,
                },
                &["Wi-Fi SSID", SETUP_SSID, "or connect the Ethernet cable"],
            ),
            (
                DeviceInfoView::SetupConnecting { link: Link::Cable },
                &["Initial Setup", "Connecting to network..."],
            ),
            (
                DeviceInfoView::Connecting { link: Link::Cable },
                &["Connecting to network...", "Waiting for IP address"],
            ),
            (
                DeviceInfoView::Failed { link: Link::Cable },
                &["No network connection", "Check the Ethernet cable"],
            ),
        ];
        assert_screens_say(cases);
    }

    #[test]
    fn a_wifi_reconfiguration_is_never_called_the_initial_setup() {
        let views = [
            DeviceInfoView::SetupStart {
                ap: Some(setup_ap()),
                uplinks: Uplinks::WIFI_ONLY,
            },
            DeviceInfoView::SetupStart {
                ap: None,
                uplinks: Uplinks::WIFI_ONLY,
            },
            DeviceInfoView::SetupConnecting {
                link: Link::Wifi { ssid: None },
            },
            DeviceInfoView::SetupConnected { ssid: None },
            DeviceInfoView::SetupError { dismissible: true },
            DeviceInfoView::TurningApOff,
        ];
        for view in views {
            let rendered = texts(&tree_for_flow(&view, FlowKind::WifiReconfiguration));
            assert!(
                rendered.iter().any(|line| line == "Reconfigure Wi-Fi"),
                "{view:?} never names the reconfiguration; it says {rendered:?}"
            );
            assert!(
                !rendered.iter().any(|line| line.contains("Initial Setup")),
                "{view:?} calls a reconfiguration the initial setup; it says {rendered:?}"
            );
        }
    }

    #[test]
    fn a_reconfiguration_switching_to_its_cable_does_not_claim_a_setup() {
        let rendered = texts(&tree_for_flow(
            &DeviceInfoView::TurningApOff,
            FlowKind::WifiReconfiguration,
        ));
        assert!(
            rendered
                .iter()
                .any(|line| line == "Switching to the Ethernet cable..."),
            "{rendered:?}"
        );
        assert!(
            !rendered.iter().any(|line| line.contains("being set up")),
            "{rendered:?}"
        );
    }

    fn assert_screens_say(cases: Vec<(DeviceInfoView, &[&str])>) {
        for (view, wanted) in cases {
            let rendered = texts(&tree_for(&view));
            for want in wanted {
                assert!(
                    rendered.iter().any(|line| line.contains(want)),
                    "{view:?} never says {want:?}; it says {rendered:?}"
                );
            }
        }
    }

    #[test]
    fn a_board_waiting_on_its_cable_is_never_told_about_wifi() {
        for view in cable_views() {
            let rendered = texts(&tree_for(&view));
            assert!(
                !rendered.iter().any(|line| line.contains("Wi-Fi")),
                "{view:?} mentions Wi-Fi: {rendered:?}"
            );
        }
    }

    #[test]
    fn a_wifi_only_board_reads_as_it_always_did() {
        // The cable hint is for boards that have a port to plug into.
        for view in [
            DeviceInfoView::SetupStart {
                ap: None,
                uplinks: Uplinks::WIFI_ONLY,
            },
            DeviceInfoView::SetupStart {
                ap: Some(setup_ap()),
                uplinks: Uplinks::WIFI_ONLY,
            },
        ] {
            let rendered = texts(&tree_for(&view));
            assert!(
                !rendered.iter().any(|line| line.contains("Ethernet")),
                "{view:?} mentions a cable: {rendered:?}"
            );
        }
    }

    #[test]
    fn the_qr_codes_carry_the_address_printed_beside_them() {
        // The setup screen reads its label and its code from different fields,
        // so a swap between them is the one mismatch that is possible here.
        let tree = tree_for(&DeviceInfoView::SetupStart {
            ap: Some(setup_ap()),
            uplinks: Uplinks::WIFI_ONLY,
        });
        assert_eq!(
            qr_payloads(&tree),
            [SETUP_URL],
            "the setup code opens the wizard, not the SSID"
        );

        // Skip-WiFi switchover on a miner: a neutral progress screen.
        let tree = build_device_info_tree(
            &english(),
            &DeviceInfoView::TurningApOff,
            &distinct_icons(),
            tier_for(DECK_PANEL),
            DECK_PANEL,
            DEVICE_NAME,
            true,
            FlowKind::FirstBoot,
            None,
            None,
            None,
        )
        .expect("BUG: view builds a tree");
        assert!(
            texts(&tree)
                .iter()
                .any(|line| line.contains("being set up")),
            "miner skip shows the switchover text"
        );

        // Wired-uplink setup (empty SSID): the wizard address alone,
        // whatever the board could otherwise offer.
        for uplinks in [Uplinks::WIFI_ONLY, BOTH, CABLE_ONLY] {
            let tree = tree_for(&DeviceInfoView::SetupStart {
                ap: Some(AccessPoint {
                    ssid: String::new(),
                    setup_url: SETUP_URL.to_owned(),
                }),
                uplinks,
            });
            assert_eq!(qr_payloads(&tree), [SETUP_URL]);
            let rendered = texts(&tree);
            assert!(
                rendered.iter().any(|line| line.contains(SETUP_URL)),
                "the wired setup screen prints the address it encodes"
            );
            assert!(
                !rendered.iter().any(|line| line.contains("Wi-Fi SSID")),
                "no AP to join, so no SSID line: {rendered:?}"
            );
        }

        let url = format!("http://{IP}/");
        for view in [
            DeviceInfoView::SetupConnectInfo {
                ip: Some(IP),
                link: wifi(None),
                skip: SetupSkip::Unavailable,
            },
            DeviceInfoView::Success { ip: IP },
        ] {
            let tree = tree_for(&view);
            assert_eq!(qr_payloads(&tree), [url.as_str()], "{view:?}");
            assert!(
                texts(&tree).iter().any(|line| line.contains(&url)),
                "{view:?} prints the address it encodes"
            );
        }
    }

    #[test]
    fn each_screen_leads_with_its_own_icon() {
        let icons = distinct_icons();
        for (view, wanted) in [
            (
                DeviceInfoView::SetupStart {
                    ap: None,
                    uplinks: Uplinks::WIFI_ONLY,
                },
                icons.wifi_connect,
            ),
            (
                DeviceInfoView::SetupStart {
                    ap: None,
                    uplinks: CABLE_ONLY,
                },
                icons.desktop_clock,
            ),
            (
                DeviceInfoView::SetupConnecting { link: wifi(None) },
                icons.wifi,
            ),
            (
                DeviceInfoView::SetupConnecting { link: Link::Cable },
                icons.ethernet,
            ),
            (DeviceInfoView::TurningApOff, icons.ethernet),
            (DeviceInfoView::SetupConnected { ssid: None }, icons.wifi),
            (
                DeviceInfoView::SetupConnectInfo {
                    ip: Some(IP),
                    link: wifi(None),
                    skip: SetupSkip::Unavailable,
                },
                icons.desktop_clock,
            ),
            (
                DeviceInfoView::SetupCompleted {
                    finish: SetupFinish::InBrowser,
                },
                icons.success,
            ),
            (
                DeviceInfoView::SetupError { dismissible: false },
                icons.wifi_error,
            ),
            (
                DeviceInfoView::SetupFatal {
                    restarting: true,
                    dismissible: false,
                },
                icons.refresh,
            ),
            (
                DeviceInfoView::SetupFatal {
                    restarting: false,
                    dismissible: false,
                },
                icons.error,
            ),
            (DeviceInfoView::UpgradeSuccess, icons.success),
            (DeviceInfoView::Connecting { link: wifi(None) }, icons.wifi),
            (
                DeviceInfoView::Connecting { link: Link::Cable },
                icons.ethernet,
            ),
            (DeviceInfoView::Success { ip: IP }, icons.desktop_clock),
            (
                DeviceInfoView::Failed { link: wifi(None) },
                icons.wifi_error,
            ),
            (
                DeviceInfoView::Failed { link: Link::Cable },
                icons.ethernet_error,
            ),
        ] {
            let drawn = icon_ids(&tree_for(&view));
            let wanted = wanted.id.expect("BUG: fixture icons carry an ID");
            assert!(
                drawn.contains(&wanted),
                "{view:?} draws {drawn:?}, which does not include its own icon {wanted:?}"
            );
        }
    }

    #[test]
    fn the_setup_screen_leads_with_the_icon_its_tier_names() {
        let icons = distinct_icons();
        for (choice, wanted) in [
            (SetupApIcon::WifiConnect, icons.wifi_connect),
            (SetupApIcon::Wifi, icons.wifi),
        ] {
            let tier = Tier {
                ap_up_icon: choice,
                ..TIER_WIDE
            };
            let tree = build_device_info_tree(
                &english(),
                &DeviceInfoView::SetupStart {
                    ap: Some(setup_ap()),
                    uplinks: Uplinks::WIFI_ONLY,
                },
                &icons,
                tier,
                DECK_PANEL,
                DEVICE_NAME,
                false,
                FlowKind::FirstBoot,
                None,
                None,
                None,
            )
            .expect("BUG: the setup screen builds a tree");
            let wanted = wanted.id.expect("BUG: fixture icons carry an ID");
            let drawn = icon_ids(&tree);
            assert!(
                drawn.contains(&wanted),
                "{choice:?} draws {drawn:?}, which does not include {wanted:?}"
            );
        }
    }

    #[test]
    fn the_close_glyph_follows_dismissability() {
        for view in all_views() {
            let Some(tree) = build_device_info_tree(
                &english(),
                &view,
                &DeviceInfoIcons::default(),
                tier_for(DECK_PANEL),
                DECK_PANEL,
                DEVICE_NAME,
                false,
                FlowKind::FirstBoot,
                None,
                None,
                None,
            ) else {
                continue;
            };
            assert_eq!(
                has_close(&tree),
                dismisses_on_touch(&view),
                "a screen offers a close exactly when a touch closes it: {view:?}"
            );
        }
    }

    #[test]
    fn the_post_upgrade_screen_offers_no_close() {
        // A touch there hands over to the connect flow instead of closing.
        assert!(!dismisses_on_touch(&DeviceInfoView::UpgradeSuccess));
    }

    #[test]
    fn the_setup_screens_offer_no_close() {
        // They hold until bmc moves them on,
        // so an X would be a button that does nothing.
        for view in [
            DeviceInfoView::SetupStart {
                ap: None,
                uplinks: Uplinks::WIFI_ONLY,
            },
            DeviceInfoView::SetupConnecting { link: wifi(None) },
            DeviceInfoView::TurningApOff,
            DeviceInfoView::SetupConnected { ssid: None },
            DeviceInfoView::SetupConnectInfo {
                ip: None,
                link: wifi(None),
                skip: SetupSkip::Unavailable,
            },
            DeviceInfoView::SetupCompleted {
                finish: SetupFinish::InBrowser,
            },
            DeviceInfoView::SetupError { dismissible: false },
            DeviceInfoView::SetupFatal {
                restarting: false,
                dismissible: false,
            },
        ] {
            assert!(!dismisses_on_touch(&view), "view {view:?}");
        }
    }

    #[test]
    fn only_a_dismissible_fatal_screen_offers_a_close() {
        // A pending restart is waited out whatever is behind the screen.
        for (restarting, dismissible, expected) in [
            (false, true, true),
            (false, false, false),
            (true, false, false),
        ] {
            let view = DeviceInfoView::SetupFatal {
                restarting,
                dismissible,
            };
            assert_eq!(dismisses_on_touch(&view), expected, "view {view:?}");
        }
    }

    fn render_frame(state: &mut DeviceInfoRenderState, view: &DeviceInfoView, frame: FrameKind) {
        let mut recorder = ShapingRecorder::new(1_280.0, 480.0);
        let _ = render_device_info(
            &mut recorder,
            DECK_PANEL,
            state,
            view,
            &english(),
            DEVICE_NAME,
            false,
            FlowKind::FirstBoot,
            LanguageSwitch::Hidden,
            OverlayFrame::unlayered(frame),
        );
    }

    #[test]
    fn an_animation_only_frame_replays_the_device_info_tree() {
        let mut state = DeviceInfoRenderState::new(Instant::now());
        render_frame(
            &mut state,
            &DeviceInfoView::UpgradeSuccess,
            FrameKind::Fresh,
        );
        render_frame(
            &mut state,
            &DeviceInfoView::UpgradeSuccess,
            FrameKind::AnimationOnly,
        );
        assert!(state.tree.replayed_last_frame());
    }

    #[test]
    fn the_done_view_drops_the_device_info_tree() {
        let mut state = DeviceInfoRenderState::new(Instant::now());
        render_frame(
            &mut state,
            &DeviceInfoView::UpgradeSuccess,
            FrameKind::Fresh,
        );
        render_frame(&mut state, &DeviceInfoView::Done, FrameKind::AnimationOnly);
        render_frame(
            &mut state,
            &DeviceInfoView::UpgradeSuccess,
            FrameKind::AnimationOnly,
        );
        assert!(
            !state.tree.replayed_last_frame(),
            "a view shown after Done must not replay the tree from before it"
        );
    }

    fn static_key(tree: &Node) -> bmc_render::partition::StaticBytesKey {
        tree_static_key(tree).expect("BUG: every device info screen decodes")
    }

    #[test]
    fn a_screen_change_moves_the_static_key() {
        assert_ne!(
            static_key(&tree_for(&DeviceInfoView::Success { ip: IP })),
            static_key(&tree_for(&DeviceInfoView::Success {
                ip: Ipv4Addr::new(10, 0, 0, 6),
            })),
        );
    }

    /// No screen animates yet, so each gains a spinner to move.
    #[test]
    fn every_screen_holds_its_static_key_when_only_dynamic_content_moves() {
        for view in all_views()
            .iter()
            .filter(|view| **view != DeviceInfoView::Done)
        {
            let mut tree = tree_for(view);
            assert!(add_animated_draw(&mut tree), "{view:?} has no canvas");
            let mut moved = tree.clone();
            assert!(move_dynamic_content(&mut moved) > 0, "{view:?}");
            assert_eq!(static_key(&tree), static_key(&moved), "{view:?}");
        }
    }

    #[test]
    fn every_screen_on_every_tier_has_a_static_key() {
        for view in all_views()
            .iter()
            .filter(|view| **view != DeviceInfoView::Done)
        {
            for (tier, panel) in [(TIER_WIDE, DECK_PANEL), (TIER_COMPACT, COMPACT_PANEL)] {
                for miner in [false, true] {
                    let tree = build_device_info_tree(
                        &english(),
                        view,
                        &distinct_icons(),
                        tier,
                        panel,
                        DEVICE_NAME,
                        miner,
                        FlowKind::FirstBoot,
                        None,
                        None,
                        None,
                    )
                    .expect("BUG: every view but Done builds a tree");
                    assert!(tree_static_key(&tree).is_ok(), "{view:?} miner={miner}");
                }
            }
        }
    }

    const NON_SQUARE_FLAGS: [(f32, f32); 4] = [(3.0, 2.0), (2.0, 1.0), (2.0, 3.0), (1.0, 2.0)];

    #[test]
    fn a_square_flag_fills_its_circle() {
        let (w, h) = flag_extent((512.0, 512.0));
        assert!(
            (w - FLAG_SIZE).abs() < 1e-3 && (h - FLAG_SIZE).abs() < 1e-3,
            "{w}×{h} is not the circle's {FLAG_SIZE}"
        );
    }

    #[test]
    fn a_flag_keeps_its_aspect_ratio() {
        for (vw, vh) in NON_SQUARE_FLAGS {
            let (w, h) = flag_extent((vw, vh));
            assert!((w / h - vw / vh).abs() < 1e-4, "{vw}:{vh} drew at {w}×{h}");
        }
    }

    #[test]
    fn no_flag_reaches_past_its_ring() {
        for (vw, vh) in NON_SQUARE_FLAGS.into_iter().chain([(1.0, 1.0)]) {
            let (w, h) = flag_extent((vw, vh));
            assert!(
                w.hypot(h) / 2.0 <= FLAG_SIZE / 2.0 + FLAG_RING + 1e-3,
                "{vw}:{vh} drew at {w}×{h}, its corners outside the ring"
            );
        }
    }

    /// Each flag as (its target's width, centre x, radius).
    fn flag_circles(line: &Node) -> Vec<(f32, f32, f32)> {
        children(line)
            .unwrap_or_default()
            .iter()
            .filter_map(|chip| {
                let Node::Canvas { props, draws, .. } = chip else {
                    return None;
                };
                draws.iter().find_map(|draw| {
                    if let Draw::Arc {
                        cx, radius, width, ..
                    } = draw
                    {
                        Some((props.width, *cx, radius - width / 2.0))
                    } else {
                        None
                    }
                })
            })
            .collect()
    }

    #[test]
    fn every_line_of_flags_keeps_each_flag_inside_its_target() {
        let choices = ["en", "zh"].map(|tag| LanguageChoice {
            language: Language::parse(tag).expect("BUG: a known language tag"),
            flag: Some(Icon {
                id: None,
                size: (512.0, 512.0),
                tint: TRANSPARENT,
            }),
            native_name: tag.to_owned(),
        });
        let switch = Switch {
            choices: &choices,
            current: None,
        };
        for (name, line) in [
            ("line", switch.line()),
            ("centred", switch.centred_line()),
            ("compact", switch.line_of(34.0)),
        ] {
            let circles = flag_circles(&line);
            assert_eq!(circles.len(), choices.len(), "{name}: {circles:?}");
            for (target, cx, r) in circles {
                assert!(
                    cx - r >= -1e-3 && cx + r <= target + 1e-3,
                    "{name}: a flag at {cx}±{r} leaves its {target} px target"
                );
            }
        }
        for (target, cx, _) in flag_circles(&switch.centred_line()) {
            assert!(
                (cx - target / 2.0).abs() < 1e-3,
                "a centred line's flag sits at {cx} of {target}"
            );
        }
        for (target, cx, r) in flag_circles(&switch.line_of(34.0)) {
            assert!(
                (cx + r - target).abs() < 1e-3,
                "a compact line's flag ends at {} of {target}",
                cx + r
            );
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod static_layer_gl;
