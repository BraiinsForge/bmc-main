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

//! The overlay's side of the Wi-Fi setup: when the list shows and scans,
//! a join under way and given up, and the keyboard over the list.

use bmc_render::renderer::Renderer;
use bmc_system_overlay::{FrameKind, OverlayFrame, OverlayViewport, RenderOutcome, WifiJoinTicket};

use crate::{
    BrowserSetup, DeviceInfoOverlay, FailedJoin, JoinFailure, Mode, Screen, SetupMode, SetupWays,
    TextFrame, render_text_entry,
};

impl DeviceInfoOverlay {
    /// The setup opens on the network list where the board offers it.
    pub(super) fn shows_wifi_list(&self) -> bool {
        self.screen == Screen::SetupStart && self.wifi.offered()
    }

    /// The ways the list screen offers, as the owner last switched them.
    pub(super) fn setup_ways(&self) -> SetupWays {
        match &self.ap {
            None => SetupWays::DeviceOnly,
            Some(ap) => SetupWays::Both {
                browser: BrowserSetup::through(ap, self.wifi.client_joined()),
                shown: self.wifi.mode(),
            },
        }
    }

    /// Only while the list is in sight and nothing relies
    /// on the setup AP, which a scan takes off the air.
    pub(super) fn scans_on_its_own(&self) -> bool {
        let list_in_use = match self.setup_ways() {
            SetupWays::DeviceOnly => true,
            SetupWays::Both { shown, .. } => shown == SetupMode::OnDevice,
        };
        self.shows_wifi_list()
            && list_in_use
            && !self.wifi.typing()
            && self.wifi.manual().is_none()
            && !self.wifi.awaiting_ap()
            && !self.wifi.client_joined()
    }

    /// Shows a join under way at once, ahead of bmc's progress.
    pub(super) fn follow_join(&mut self) {
        if let Some(ssid) = self.wifi.take_started() {
            self.target_ssid = Some(ssid);
            self.screen = Screen::SetupConnecting;
            self.dirty = true;
        }
    }

    /// Back to the list the overlay's own join `ticket` left, with `why` over it.
    /// A join whose screen bmc's progress took over is not this list's to give up.
    pub(super) fn give_up_join(&mut self, ticket: WifiJoinTicket, why: JoinFailure) {
        let Some(ssid) = self.wifi.take_pending(ticket) else {
            return;
        };
        if self.screen != Screen::SetupConnecting || !self.fails_onto_the_list() {
            return;
        }
        self.target_ssid = None;
        self.wifi.fail_join(FailedJoin {
            ssid: Some(ssid),
            why,
        });
        self.screen = Screen::SetupStart;
        self.dirty = true;
    }

    /// Only in a setup the list leads, not a join from Settings.
    pub(super) fn fails_onto_the_list(&self) -> bool {
        self.wifi.offered() && matches!(self.mode, Mode::FactoryDefault | Mode::WifiReconfiguration)
    }

    /// `None` once its confirm or cancel key,
    /// or a screen change, closed it.
    pub(super) fn render_keyboard(
        &mut self,
        r: &mut dyn Renderer,
        viewport: OverlayViewport,
        frame: FrameKind,
    ) -> Option<RenderOutcome> {
        let entry = self.wifi.text_entry()?;
        match render_text_entry(
            r,
            viewport.size(),
            &mut self.render_state,
            entry,
            self.localized.intl(),
            OverlayFrame::on_surface(frame),
        ) {
            TextFrame::Drawn(outcome) => return Some(outcome),
            TextFrame::Confirmed(text) => {
                self.wifi.typed(text);
                self.follow_join();
            }
            TextFrame::Cancelled => self.wifi.close_keyboard(),
        }
        None
    }
}
