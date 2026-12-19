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

//! Finishing the setup on the device itself: whether the compositor takes it,
//! the dialog on the settings step, and the request it sends.

use std::net::Ipv4Addr;

use bmc_system_overlay::DeviceInfoRequest;

use crate::ui::SkipKey;
use crate::{DeviceInfoOverlay, Mode, Screen, SetupFinish, SetupSkip};

/// The dialog on the settings step, carried by its screen,
/// so a settings step built anew starts with it closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkipDialog {
    /// Only the button shows.
    Closed,
    Asking,
    Finishing,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinishSetupOffer {
    NotOffered,
    Offered,
}

#[derive(Debug)]
pub(crate) struct OnDeviceFinish {
    offer: FinishSetupOffer,
    request: Option<DeviceInfoRequest>,
}

impl Default for OnDeviceFinish {
    fn default() -> Self {
        Self {
            offer: FinishSetupOffer::NotOffered,
            request: None,
        }
    }
}

impl OnDeviceFinish {
    /// The compositor takes the request.
    pub(crate) fn offered(&mut self) {
        self.offer = FinishSetupOffer::Offered;
    }

    pub(crate) fn take_requests(&mut self) -> Vec<DeviceInfoRequest> {
        self.request.take().into_iter().collect()
    }
}

/// Whether the settings step offers Continue with defaults at all.
///
/// Off on `bmcpkgs/stable-26.12` only: finishing here keeps the stored time
/// zone, which the settings page would have taken from the browser, so a
/// Deck that was not set up at the factory would show the wrong time.
const OFFER_FINISH_ON_DEVICE: bool = false;

impl DeviceInfoOverlay {
    /// What the settings step at `ip` offers with `dialog` on it.
    /// Only a first setup has a settings step to finish here,
    /// a miner takes its pool on the settings page,
    /// and the button sits under the address.
    pub(super) fn setup_skip(&self, ip: Option<Ipv4Addr>, dialog: SkipDialog) -> SetupSkip {
        if !OFFER_FINISH_ON_DEVICE
            || self.on_device.offer == FinishSetupOffer::NotOffered
            || self.miner
            || self.mode != Mode::SetupPending
            || ip.is_none()
        {
            return SetupSkip::Unavailable;
        }
        match dialog {
            SkipDialog::Closed => SetupSkip::Offered,
            SkipDialog::Asking => SetupSkip::Asking,
            SkipDialog::Finishing => SetupSkip::Finishing,
            SkipDialog::Failed => SetupSkip::Failed,
        }
    }

    /// The settings step shows the button, so its touches are the tree's.
    pub(super) fn shows_skip_button(&self) -> bool {
        if let Screen::SetupConnectInfo { ip, dialog } = self.screen {
            self.setup_skip(ip, dialog) != SetupSkip::Unavailable
        } else {
            false
        }
    }

    /// Returns whether `key` changed anything.
    pub(super) fn tap_skip(&mut self, key: SkipKey) -> bool {
        let Screen::SetupConnectInfo { ip, dialog } = self.screen else {
            return false;
        };
        if self.setup_skip(ip, dialog) == SetupSkip::Unavailable {
            return false;
        }
        let next = match (dialog, key) {
            (SkipDialog::Closed, SkipKey::Open) => SkipDialog::Asking,
            (SkipDialog::Asking | SkipDialog::Failed, SkipKey::Back | SkipKey::Outside) => {
                SkipDialog::Closed
            }
            (SkipDialog::Asking | SkipDialog::Failed, SkipKey::Confirm) => {
                self.on_device.request = Some(DeviceInfoRequest::FinishSetup);
                SkipDialog::Finishing
            }
            (SkipDialog::Asking | SkipDialog::Failed, SkipKey::Open)
            | (SkipDialog::Closed, SkipKey::Back | SkipKey::Confirm | SkipKey::Outside)
            | (SkipDialog::Finishing, _) => return false,
        };
        self.screen = Screen::SetupConnectInfo { ip, dialog: next };
        true
    }

    /// Returns whether the screen changes.
    pub(super) fn finish_setup_failed(&mut self) -> bool {
        if let Screen::SetupConnectInfo { dialog, .. } = &mut self.screen
            && *dialog == SkipDialog::Finishing
        {
            *dialog = SkipDialog::Failed;
            return true;
        }
        // The browser finished the setup while the request was on its way:
        // its success arrived first, and bmc then refused the request.
        if let Screen::SetupCompleted { finish, .. } = &mut self.screen
            && *finish == SetupFinish::OnDevice
        {
            *finish = SetupFinish::InBrowser;
            return true;
        }
        false
    }

    /// Where the setup just finished: on this device if the settings step sent the request.
    pub(super) fn finished_where(&self) -> SetupFinish {
        if let Screen::SetupConnectInfo {
            dialog: SkipDialog::Finishing,
            ..
        } = self.screen
        {
            SetupFinish::OnDevice
        } else {
            SetupFinish::InBrowser
        }
    }
}
