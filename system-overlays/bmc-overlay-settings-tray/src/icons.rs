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
use bmc_system_overlay::register_icon;

use bmc_forge_ui::icons as forge;

use crate::ui::main_page::MainIcons;
use crate::ui::settings::ForgeIcons;
use crate::ui::settings::system::SystemIcons;
use crate::ui::{ControlIcons, TrayLayout, WifiIcons};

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
const SCENES: Svg = include_svg!("assets/settings/scenes.svg");
/// The Deck as Settings › System draws it.
pub(crate) const DECK_ABOUT: Svg = include_svg!("assets/system/deck-about.svg");

/// The icons the tray draws with, for the layout they were registered for.
#[derive(Debug, Clone, Copy)]
pub enum TrayIcons {
    Deck(DeckIcons),
    Small(SmallIcons),
}

/// The Deck's pages' icons.
#[derive(Debug, Clone, Copy, Default)]
pub struct DeckIcons {
    pub main: MainIcons,
    pub system: SystemIcons,
}

/// The compact and round layouts' icons.
#[derive(Debug, Clone, Copy, Default)]
pub struct SmallIcons {
    pub wifi: WifiIcons,
    pub controls: ControlIcons,
}

impl TrayIcons {
    #[must_use]
    pub fn layout(self) -> TrayLayout {
        match self {
            Self::Deck(_) => TrayLayout::Deck,
            Self::Small(_) => TrayLayout::Small,
        }
    }
}

/// The registered icons, kept until the tray draws another layout.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IconCache(Option<TrayIcons>);

impl IconCache {
    /// The icons `layout` draws, registered by `register` the first time that layout asks.
    pub(crate) fn get(
        &mut self,
        layout: TrayLayout,
        register: impl FnOnce() -> TrayIcons,
    ) -> TrayIcons {
        match self.0 {
            Some(icons) if icons.layout() == layout => icons,
            Some(_) | None => {
                let icons = register();
                self.0 = Some(icons);
                icons
            }
        }
    }
}

/// Registers the icons `layout` draws.
#[must_use]
pub fn register_icons(renderer: &mut dyn Renderer, layout: TrayLayout) -> TrayIcons {
    // include_svg! compiles the SVG XML into the binary form register_svg
    // consumes at build time; here we only hand the pre-compiled bytes to the
    // renderer. Registration returning None (parse failure or ID exhaustion)
    // leaves that icon's Option unset and the slot renders empty.
    let mut reg = |icon: &Svg| -> Option<SvgId> {
        register_icon(icon.name, || {
            renderer.register_svg(icon.name, icon.source.data())
        })
    };
    match layout {
        TrayLayout::Deck => {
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
                move_down: reg(&forge::ARROW_DOWN),
                move_left: reg(&forge::ARROW_LEFT),
                move_right: reg(&forge::ARROW_RIGHT),
                move_to_bottom: reg(&forge::ARROW_COLLAPSE_DOWN),
                move_to_top: reg(&forge::ARROW_COLLAPSE_UP),
                move_up: reg(&forge::ARROW_UP),
                scenes: reg(&SCENES),
                tag: reg(&forge::TAG_OUTLINE),
                web: reg(&forge::WEB),
                wifi: reg(&forge::WIFI),
            };
            TrayIcons::Deck(DeckIcons {
                main: MainIcons {
                    forge,
                    brightness: reg(&forge::BRIGHTNESS),
                    chevron: reg(&forge::CHEVRON_RIGHT),
                    night: reg(&forge::WEATHER_NIGHT),
                    volume: reg(&forge::VOLUME),
                },
                system: SystemIcons {
                    deck: reg(&DECK_ABOUT),
                    restart: reg(&forge::RESTART),
                },
            })
        }
        TrayLayout::Small => TrayIcons::Small(SmallIcons {
            wifi: WifiIcons {
                problem: reg(&WIFI_SIGNAL_PROBLEM),
                low: reg(&WIFI_SIGNAL_LOW),
                fair: reg(&WIFI_SIGNAL_FAIR),
                strong: reg(&WIFI_SIGNAL_STRONG),
                cable: reg(&ETHERNET),
            },
            controls: ControlIcons {
                sound_low: reg(&SOUND_LOW),
                sound_high: reg(&SOUND_HIGH),
                brightness_low: reg(&BRIGHTNESS_LOW),
                brightness_high: reg(&BRIGHTNESS_HIGH),
                night_mode: reg(&NIGHT_MODE),
                night_mode_aspect: {
                    let (w, h) = NIGHT_MODE.viewbox();
                    w / h
                },
                restart: reg(&RESTART),
                close: reg(&CLOSE),
            },
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{DeckIcons, IconCache, SmallIcons, TrayIcons, TrayLayout};

    #[test]
    fn a_layout_change_registers_that_layouts_icons() {
        let mut cache = IconCache::default();
        let mut registered = 0;
        for layout in [TrayLayout::Small, TrayLayout::Small, TrayLayout::Deck] {
            let _ = cache.get(layout, || {
                registered += 1;
                match layout {
                    TrayLayout::Deck => TrayIcons::Deck(DeckIcons::default()),
                    TrayLayout::Small => TrayIcons::Small(SmallIcons::default()),
                }
            });
        }
        assert_eq!(registered, 2, "once for each layout");
    }
}
