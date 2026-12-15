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

use bmc_forge_ui::Theme;
use bmc_intl::Intl;
use bmc_render::renderer::Renderer;
use bmc_system_overlay::{OverlayFrame, OverlayViewport, RenderOutcome};

use crate::ui::settings::system::{RestartHint, SystemView};
use crate::ui::settings::{
    Category, Connection, NetworkPage, ReconfigureHint, Screen, SettingsScreen,
};
use crate::ui::{Panel, WifiView};
use crate::{SettingsTrayRenderState, SettingsTrayView, icons, ui, wifi_view};

const PRESSABLE: [&str; 7] = [
    ui::VOLUME_DOWN_KEY,
    ui::VOLUME_UP_KEY,
    ui::BRIGHTNESS_DOWN_KEY,
    ui::BRIGHTNESS_UP_KEY,
    ui::NIGHT_MODE_KEY,
    ui::RESTART_KEY,
    ui::WIFI_RECONFIG_KEY,
];

/// The tree a tray at `viewport` draws for `view`, with `pressed` shown held down.
pub(crate) fn tray_tree(
    view: &SettingsTrayView,
    viewport: OverlayViewport,
    icons: icons::TrayIcons,
    intl: &Intl,
    pressed: Option<&str>,
) -> bmc_render::tree::Node {
    if ui::offers_settings(viewport.shape, viewport.width) {
        let theme = Theme::default();
        return match view.screen {
            Screen::Main => main_tree(view, viewport, icons, intl, &theme),
            Screen::Settings(category) => {
                settings_tree(view, viewport, icons, intl, &theme, category)
            }
        };
    }
    let controls = ui::Controls {
        brightness: view.show_brightness.then_some(view.brightness),
        volume: view.show_volume.then_some(view.volume),
        night_mode: view.night_mode.as_ref().map(|n| ui::NightMode {
            active: n.active,
            until: n.until.as_deref(),
        }),
        restart: view.show_restart,
        pressed,
    };
    ui::build_tree(
        intl,
        view.hostname.as_deref(),
        view.ip.as_deref(),
        view.wifi_signal,
        view.ssid.as_deref(),
        icons.wifi,
        Panel {
            shape: viewport.shape,
            width: viewport.width,
            height: viewport.height,
            wifi_button: view.wifi_button,
        },
        wifi_view(view),
        icons.controls,
        controls,
        view.status.as_ref(),
    )
}

/// The Deck's main page.
fn main_tree(
    view: &SettingsTrayView,
    viewport: OverlayViewport,
    icons: icons::TrayIcons,
    intl: &Intl,
    theme: &Theme,
) -> bmc_render::tree::Node {
    #[expect(
        clippy::cast_precision_loss,
        reason = "surface sizes are far below f32 mantissa precision"
    )]
    let (width, height) = (viewport.width as f32, viewport.height as f32);
    let alarms_line = ui::settings::alarms::summary_of(intl, &view.alarm_data, &view.alarm_list);
    ui::main_page::MainPage {
        intl,
        theme,
        width,
        height,
        icons: icons.main,
        volume: view.show_volume.then_some(view.volume),
        brightness: view
            .show_brightness
            .then(|| (view.brightness, ui::brightness_fraction(view.brightness))),
        dragging: view.dragging,
        night: view
            .night_mode
            .as_ref()
            .map(|night| ui::main_page::NightTile {
                state: night.active.into(),
                pending: view.night_pending,
                next_switch: night.until.as_deref(),
            }),
        alarms: view.offers_alarms.then_some(alarms_line.as_deref()),
        connection: connection(view),
        ip: view.ip.as_deref(),
        hostname: view.hostname.as_deref(),
        press: view
            .press
            .as_ref()
            .map(|(key, sample)| (key.as_str(), *sample)),
    }
    .view()
}

/// What the Deck is online through, as the main page and Settings name it.
fn connection(view: &SettingsTrayView) -> Connection<'_> {
    match wifi_view(view) {
        WifiView::Cable => Connection::Cable,
        WifiView::Setup { ap_ssid } => Connection::Setup(ap_ssid),
        WifiView::Idle => Connection::Wifi(view.ssid.as_deref()),
    }
}

/// The Settings screen on `category`'s page.
fn settings_tree(
    view: &SettingsTrayView,
    viewport: OverlayViewport,
    icons: icons::TrayIcons,
    intl: &Intl,
    theme: &Theme,
    category: Category,
) -> bmc_render::tree::Node {
    let connection = connection(view);
    #[expect(
        clippy::cast_precision_loss,
        reason = "surface sizes are far below f32 mantissa precision"
    )]
    let (width, height) = (viewport.width as f32, viewport.height as f32);
    SettingsScreen {
        intl,
        theme,
        width,
        height,
        category,
        categories: Category::offered(view.offers_alarms),
        icons: icons.forge,
        press: view
            .press
            .as_ref()
            .map(|(key, sample)| (key.as_str(), *sample)),
        network: NetworkPage {
            connection,
            ip: view.ip.as_deref(),
            hostname: view.hostname.as_deref(),
            hint: if view.wifi_button {
                view.reconfigure
            } else {
                ReconfigureHint::Unavailable
            },
            feedback: view.reconfigure_feedback,
        },
        system_version: view.system_version.as_deref(),
        product_name: view.product_name.as_deref(),
        alarms: &view.alarm_data,
        alarm_list: &view.alarm_list,
        editor: view.editor.as_ref(),
        system: &SystemView {
            icons: icons.system,
            hint: if view.show_restart {
                view.system.hint
            } else {
                RestartHint::Unavailable
            },
            ..view.system.clone()
        },
    }
    .view()
}

pub fn render_settings_tray(
    renderer: &mut dyn Renderer,
    viewport: OverlayViewport,
    state: &mut SettingsTrayRenderState,
    view: &SettingsTrayView,
    intl: &Intl,
    frame: OverlayFrame,
) -> RenderOutcome {
    let deck_pages = crate::ui::offers_settings(viewport.shape, viewport.width);
    let icons = state
        .icons
        .get(deck_pages, || icons::register_icons(renderer, viewport));

    let pressed = view
        .pressed_key
        .as_deref()
        .or_else(|| PRESSABLE.iter().copied().find(|k| state.tree.is_pressed(k)));

    let build = || tray_tree(view, viewport, icons, intl, pressed);

    match state
        .tree
        .render(frame, viewport.size(), renderer, intl, build)
    {
        Ok(tree_frame) => tree_frame.outcome(),
        Err(err) => {
            tracing::error!("settings-tray tree render failed: {err}");
            RenderOutcome::default()
        }
    }
}
