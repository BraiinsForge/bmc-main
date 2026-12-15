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

//! Compiles and registers the embedded tray icons into a renderer and returns
//! the resulting icon-id handles for use when building the UI tree.

use bmc_render::include_svg;
use bmc_render::renderer::Renderer;
use bmc_render::ui::{Svg, SvgId};
use bmc_system_overlay::{OverlayViewport, register_icon};

use bmc_forge_ui::icons as forge;

use crate::ui::main_page::MainIcons;
use crate::ui::settings::ForgeIcons;
use crate::ui::settings::system::SystemIcons;
use crate::ui::{ControlIcons, WifiIcons};

const SOUND_LOW: Svg = include_svg!("assets/controls/sound-low.svg");
const SOUND_HIGH: Svg = include_svg!("assets/controls/sound-high.svg");
const BRIGHTNESS_LOW: Svg = include_svg!("assets/controls/brightness-low.svg");
const BRIGHTNESS_HIGH: Svg = include_svg!("assets/controls/brightness-high.svg");
const NIGHT_MODE: Svg = include_svg!("assets/controls/nightmode.svg");
const RESTART: Svg = include_svg!("assets/controls/restart.svg");
// Resolved from the repo-root `assets/`, not this crate's.
const CLOSE: Svg = include_svg!("assets/icons/close.svg");
const ETHERNET: Svg = include_svg!("assets/icons/ethernet.svg");
const WIFI_SIGNAL_PROBLEM: Svg = include_svg!("assets/icons/wifi/signal-problem.svg");
const WIFI_SIGNAL_LOW: Svg = include_svg!("assets/icons/wifi/signal-low.svg");
const WIFI_SIGNAL_FAIR: Svg = include_svg!("assets/icons/wifi/signal-fair.svg");
const WIFI_SIGNAL_STRONG: Svg = include_svg!("assets/icons/wifi/signal-strong.svg");
/// The Deck as Settings › System draws it.
pub(crate) const DECK_ABOUT: Svg = include_svg!("assets/system/deck-about.svg");

/// All icon handles the tray renders with.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrayIcons {
    pub wifi: WifiIcons,
    pub controls: ControlIcons,
    pub forge: ForgeIcons,
    pub main: MainIcons,
    pub system: SystemIcons,
}

/// Registered icons, kept with the layout they were registered for,
/// as the Deck's pages draw another set than the compact and round layouts.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IconCache(Option<(bool, TrayIcons)>);

impl IconCache {
    /// The icons for a tray that does or does not draw the Deck's pages,
    /// registered by `register` the first time that layout asks.
    pub(crate) fn get(
        &mut self,
        deck_pages: bool,
        register: impl FnOnce() -> TrayIcons,
    ) -> TrayIcons {
        match self.0 {
            Some((registered_for, icons)) if registered_for == deck_pages => icons,
            Some(_) | None => {
                let icons = register();
                self.0 = Some((deck_pages, icons));
                icons
            }
        }
    }
}

/// The icons a tray at `viewport` draws: the Forge ones only where the Deck's pages show.
#[must_use]
pub fn register_icons(renderer: &mut dyn Renderer, viewport: OverlayViewport) -> TrayIcons {
    // include_svg! compiles the SVG XML into the binary form register_svg
    // consumes at build time; here we only hand the pre-compiled bytes to the
    // renderer. Registration returning None (parse failure or ID exhaustion)
    // leaves that icon's Option unset and the slot renders empty.
    let mut reg = |icon: &Svg| -> Option<SvgId> {
        register_icon(icon.name, || {
            renderer.register_svg(icon.name, icon.source.data())
        })
    };
    let deck_pages = crate::ui::offers_settings(viewport.shape, viewport.width);
    let (main, forge, system) = if deck_pages {
        let forge = ForgeIcons {
            add: reg(&forge::PLUS),
            alarm: reg(&forge::ALARM),
            back: reg(&forge::ARROW_LEFT),
            chevron_down: reg(&forge::CHEVRON_DOWN),
            chevron_up: reg(&forge::CHEVRON_UP),
            close: reg(&forge::CLOSE),
            cog: reg(&forge::COG),
            delete: reg(&forge::DELETE),
            ethernet: reg(&forge::ETHERNET),
            tag: reg(&forge::TAG_OUTLINE),
            web: reg(&forge::WEB),
            wifi: reg(&forge::WIFI),
        };
        let main = MainIcons {
            forge,
            brightness: reg(&forge::BRIGHTNESS),
            chevron: reg(&forge::CHEVRON_RIGHT),
            night: reg(&forge::WEATHER_NIGHT),
            volume: reg(&forge::VOLUME),
        };
        let system = SystemIcons {
            deck: reg(&DECK_ABOUT),
            restart: reg(&forge::RESTART),
        };
        (main, forge, system)
    } else {
        Default::default()
    };
    // The compact and round layouts' own icons, which the Deck's pages never draw.
    let mut bmm = |icon: &Svg| if deck_pages { None } else { reg(icon) };
    TrayIcons {
        main,
        forge,
        wifi: WifiIcons {
            problem: bmm(&WIFI_SIGNAL_PROBLEM),
            low: bmm(&WIFI_SIGNAL_LOW),
            fair: bmm(&WIFI_SIGNAL_FAIR),
            strong: bmm(&WIFI_SIGNAL_STRONG),
            cable: bmm(&ETHERNET),
        },
        controls: ControlIcons {
            sound_low: bmm(&SOUND_LOW),
            sound_high: bmm(&SOUND_HIGH),
            brightness_low: bmm(&BRIGHTNESS_LOW),
            brightness_high: bmm(&BRIGHTNESS_HIGH),
            night_mode: bmm(&NIGHT_MODE),
            night_mode_aspect: {
                let (w, h) = NIGHT_MODE.viewbox();
                w / h
            },
            restart: bmm(&RESTART),
            close: bmm(&CLOSE),
        },
        system,
    }
}

#[cfg(test)]
mod tests {
    use super::{IconCache, TrayIcons};

    #[test]
    fn a_layout_change_registers_that_layouts_icons() {
        let mut cache = IconCache::default();
        let mut registered = 0;
        for deck_pages in [false, false, true] {
            let _ = cache.get(deck_pages, || {
                registered += 1;
                TrayIcons::default()
            });
        }
        assert_eq!(registered, 2, "once for each layout");
    }
}
