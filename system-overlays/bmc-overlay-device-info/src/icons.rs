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

//! Compiles and registers the embedded device-info icons into a renderer
//! and returns the resulting icon-id handles for use when building the UI tree.
//! The SVGs are the stable-26.02 `init_setup` set,
//! carried over so the screens keep the legacy design.

use bmc_intl::Translations;
use bmc_render::include_svg;
use bmc_render::renderer::Renderer;
use bmc_render::ui::{Color, Svg, SvgId, TRANSPARENT, VIOLET_60, svg::svg_viewbox};
use bmc_system_overlay::{Language, register_icon};

const WIFI: Svg = include_svg!("assets/wifi.svg");
const WIFI_CONNECT: Svg = include_svg!("assets/wifi_connect.svg");
const WIFI_ERROR: Svg = include_svg!("assets/wifi_error.svg");
const SUCCESS: Svg = include_svg!("assets/success.svg");
const REFRESH: Svg = include_svg!("assets/refresh.svg");
const DESKTOP_CLOCK: Svg = include_svg!("assets/desktop_clock.svg");
/// Miner device outline (BMM101), shown where the Deck screens show the clock.
const MINER: Svg = include_svg!("assets/miner.svg");
/// The cable itself, for the screens that wait on one instead of picturing the board.
/// Resolves to the repo-root `assets/`, shared with the settings tray.
const ETHERNET: Svg = include_svg!("assets/icons/ethernet.svg");
const ETHERNET_ERROR: Svg = include_svg!("assets/ethernet_error.svg");

/// How large the 140 px pictures draw their art within their padding,
/// so a cropped picture drawn at it matches them.
const PICTURE_ART: f32 = 124.0;
/// Its own artwork, since the legacy init-setup set
/// has no icon for a failure that is not about WiFi.
const ERROR: Svg = include_svg!("assets/error.svg");
/// Resolves to the repo-root `assets/`, shared with the settings tray.
const CLOSE: Svg = include_svg!("assets/icons/close.svg");
const SWIPE_DOWN: Svg = include_svg!("assets/swipe_down.svg");
// Resolved from the repo-root `assets/`, shared with the settings tray.
const WIFI_SIGNAL_PROBLEM: Svg = include_svg!("assets/icons/wifi/signal-problem.svg");
const WIFI_SIGNAL_LOW: Svg = include_svg!("assets/icons/wifi/signal-low.svg");
const WIFI_SIGNAL_FAIR: Svg = include_svg!("assets/icons/wifi/signal-fair.svg");
const WIFI_SIGNAL_STRONG: Svg = include_svg!("assets/icons/wifi/signal-strong.svg");
const LOCK_CLOSED: Svg = include_svg!("assets/icons/lock-closed.svg");
const LOCK_OPEN: Svg = include_svg!("assets/icons/lock-open.svg");
/// A glyph for a button, unlike `REFRESH`, the restart screen's artwork.
const REFRESH_GLYPH: Svg = include_svg!("assets/icons/refresh.svg");
const TOUCH: Svg = include_svg!("assets/icons/touch.svg");
const GLOBE: Svg = include_svg!("assets/icons/globe.svg");
const CHEVRON_LEFT: Svg = include_svg!("assets/icons/chevron-left.svg");
const CHEVRON_RIGHT: Svg = include_svg!("assets/icons/chevron-right.svg");
const ADD: Svg = include_svg!("assets/icons/add.svg");
const WIFI_GLYPH: Svg = include_svg!("assets/icons/wifi.svg");

/// A registered icon and the viewBox it was authored at.
/// The host scales X and Y independently,
/// so a screen that ignores the viewBox stretches the glyph.
#[derive(Debug, Clone, Copy, Default)]
pub struct Icon {
    pub id: Option<SvgId>,
    pub size: (f32, f32),
    /// The colour it is drawn in as a screen's picture.
    /// `TRANSPARENT` keeps the artwork's own colours.
    pub tint: Color,
}

/// All icon handles the device-info screens render with.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeviceInfoIcons {
    pub wifi: Icon,
    pub wifi_connect: Icon,
    pub wifi_error: Icon,
    pub success: Icon,
    pub refresh: Icon,
    pub desktop_clock: Icon,
    pub miner: Icon,
    pub ethernet: Icon,
    pub ethernet_error: Icon,
    pub error: Icon,
    pub close: Icon,
    pub swipe_down: Icon,
    pub wifi_signal_problem: Icon,
    pub wifi_signal_low: Icon,
    pub wifi_signal_fair: Icon,
    pub wifi_signal_strong: Icon,
    pub lock_closed: Icon,
    pub lock_open: Icon,
    pub refresh_glyph: Icon,
    pub touch: Icon,
    pub globe: Icon,
    pub chevron_left: Icon,
    pub chevron_right: Icon,
    pub add: Icon,
    pub wifi_glyph: Icon,
}

#[must_use]
pub fn register_icons(renderer: &mut dyn Renderer) -> DeviceInfoIcons {
    // Registration returning None (parse failure or ID exhaustion)
    // leaves that icon's Option unset and the slot renders empty.
    let mut reg = |icon: &Svg| -> Icon {
        Icon {
            id: register_icon(icon.name, || {
                renderer.register_svg(icon.name, icon.source.data())
            }),
            size: icon.viewbox(),
            tint: TRANSPARENT,
        }
    };
    DeviceInfoIcons {
        wifi: reg(&WIFI),
        wifi_connect: reg(&WIFI_CONNECT),
        wifi_error: reg(&WIFI_ERROR),
        success: reg(&SUCCESS),
        refresh: reg(&REFRESH),
        desktop_clock: reg(&DESKTOP_CLOCK),
        miner: reg(&MINER),
        // Its art fills its 24 px box, while screens
        // draw a picture at its authored size.
        ethernet: Icon {
            tint: VIOLET_60,
            size: (PICTURE_ART, PICTURE_ART),
            ..reg(&ETHERNET)
        },
        ethernet_error: reg(&ETHERNET_ERROR),
        error: reg(&ERROR),
        close: reg(&CLOSE),
        swipe_down: reg(&SWIPE_DOWN),
        wifi_signal_problem: reg(&WIFI_SIGNAL_PROBLEM),
        wifi_signal_low: reg(&WIFI_SIGNAL_LOW),
        wifi_signal_fair: reg(&WIFI_SIGNAL_FAIR),
        wifi_signal_strong: reg(&WIFI_SIGNAL_STRONG),
        lock_closed: reg(&LOCK_CLOSED),
        lock_open: reg(&LOCK_OPEN),
        refresh_glyph: reg(&REFRESH_GLYPH),
        touch: reg(&TOUCH),
        globe: reg(&GLOBE),
        chevron_left: reg(&CHEVRON_LEFT),
        chevron_right: reg(&CHEVRON_RIGHT),
        add: reg(&ADD),
        wifi_glyph: reg(&WIFI_GLYPH),
    }
}

/// A language the switch offers: its pack's flag where it brings one, and its name in itself.
#[derive(Debug, Clone)]
pub struct LanguageChoice {
    pub language: Language,
    pub flag: Option<Icon>,
    pub native_name: String,
}

/// `offered`, or every language the packs this process reads name
/// when there is no such list, each presented as those packs present it.
///
/// A flag that does not register, or a pack this process
/// cannot read, leaves its language named instead.
#[must_use]
pub fn language_choices(
    renderer: &mut dyn Renderer,
    offered: Option<&[Language]>,
) -> Vec<LanguageChoice> {
    let translations = Translations::shared();
    offered
        .map_or_else(|| translations.languages(), <[Language]>::to_vec)
        .into_iter()
        .map(|language| {
            let flag = match translations.flag_bin(language) {
                Ok(Some(compiled)) => {
                    let name = format!("flag-{}", language.tag());
                    register_icon(&name, || renderer.register_svg(&name, &compiled)).map(|id| {
                        Icon {
                            id: Some(id),
                            size: svg_viewbox(&compiled).unwrap_or((1.0, 1.0)),
                            tint: TRANSPARENT,
                        }
                    })
                }
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(%error, %language, "language flag unreadable");
                    None
                }
            };
            LanguageChoice {
                language,
                flag,
                native_name: translations.info(language).native_name,
            }
        })
        .collect()
}
