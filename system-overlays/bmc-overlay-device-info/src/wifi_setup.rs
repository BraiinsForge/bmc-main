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

//! Joining Wi-Fi from the device's own screen:
//! whether the device offers it, what the last scan found,
//! and what the list asks the backend for.

use std::time::{Duration, Instant};

use bmc_system_overlay::{WifiJoinTicket, WifiScanEntry, WifiSecurity, WifiSetupRequest};

use crate::text_entry::{TextEntry, Typing};
use crate::wifi_list::WifiList;
use crate::{FailedJoin, ManualScreen, ManualTap, ManualWifi, SetupMode, Uplinks, WifiTap};

#[derive(Default)]
pub(crate) struct WifiSetup {
    /// The board was confirmed to have Wi-Fi.
    /// An Ethernet port does not count against it:
    /// a cable may be there for something else, or not plugged in at all.
    board_has_wifi: bool,
    /// The compositor offers `deck_wifi_setup_v1`.
    protocol_offered: bool,
    setup_client: SetupClient,
    /// The last scan that finished.
    scan: Vec<WifiScanEntry>,
    /// The scan under way, shown once it finishes,
    /// so the list never redraws mid-scan.
    incoming: Vec<WifiScanEntry>,
    page: usize,
    /// The way the owner last switched the setup to.
    mode: SetupMode,
    /// When the list asks for its next scan,
    /// `None` while it does not scan on its own.
    next_scan: Option<Instant>,
    /// The keyboard, over the list or the form.
    typing: Option<TextEntry>,
    /// A network typed in by hand, in place of the list.
    manual: Option<ManualForm>,
    /// The form as last left, by Connect or by "Networks", without its password.
    /// "Other…" reopens it, so neither a failed join nor an edit is typed again.
    manual_left: Option<ManualForm>,
    /// A join that did not go through,
    /// shown until the owner closes it.
    failure: Option<FailedJoin>,
    /// The network a join was just asked for,
    /// until the overlay shows it under way.
    started: Option<String>,
    /// The join asked for last, until bmc answers it,
    /// any join's progress takes the screen, or a new setup begins.
    pending: Option<PendingJoin>,
    next_ticket: u64,
    setup_ap: SetupAp,
    /// The scan asked for, until its answer comes.
    /// One at a time: each takes the setup AP off the air for a moment.
    scan_out: Option<ScanOut>,
    requests: Vec<WifiSetupRequest>,
}

/// Whether a client has joined the setup network,
/// as the last `setup_client` said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SetupClient {
    /// No `setup_client` has come yet.
    #[default]
    Unheard,
    Joined,
    Absent,
}

/// Whether the setup AP is there for the list's scans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SetupAp {
    #[default]
    Up,
    /// After a failed join, until bmc has it back up.
    Returning,
}

struct PendingJoin {
    ticket: WifiJoinTicket,
    ssid: String,
}

struct ScanOut {
    /// Stamped by the first tick after the ask.
    asked: Option<Instant>,
    by: ScanAsker,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScanAsker {
    /// The list's own rescan.
    List,
    /// The owner, with Refresh, which turns until the answer.
    Refresh,
}

/// What the scans want from a tick.
pub(crate) struct ScanTick {
    /// When to wake for the next rescan or for a lost answer's bound.
    pub(crate) wake: Option<Instant>,
    /// Whether a refresh stopped turning.
    pub(crate) changed: bool,
}

/// What the form holds so far.
#[derive(Clone)]
struct ManualForm {
    ssid: String,
    security: WifiSecurity,
    password: String,
    screen: ManualScreen,
}

impl ManualForm {
    fn new() -> Self {
        let blank = ManualWifi::blank();
        Self {
            ssid: blank.ssid,
            security: blank.security,
            password: String::new(),
            screen: blank.screen,
        }
    }

    fn view(&self) -> ManualWifi {
        ManualWifi {
            ssid: self.ssid.clone(),
            security: self.security,
            password_set: !self.password.is_empty(),
            screen: self.screen,
        }
    }
}

/// How often the list scans again on its own.
/// The nl80211 driver serves scans from a 5 s cache,
/// so this waits out at least one fresh scan between asks.
const RESCAN: Duration = Duration::from_secs(10);
/// bmc answers every scan, a failed one too, so this bound
/// only ends a wait for an answer lost on the way.
const SCAN_ANSWER: Duration = Duration::from_secs(30);

impl WifiSetup {
    pub(crate) fn confirm_board(&mut self, uplinks: Uplinks) {
        self.board_has_wifi = uplinks.wifi;
    }

    /// The board has Wi-Fi and the compositor offers the protocol.
    /// Short of both, the setup keeps the screen that works on every board.
    pub(crate) fn offered(&self) -> bool {
        self.board_has_wifi && self.protocol_offered
    }

    /// Returns whether what the screen shows changed.
    pub(crate) fn set_protocol_offered(&mut self) -> bool {
        !std::mem::replace(&mut self.protocol_offered, true)
    }

    pub(crate) fn add_entry(&mut self, entry: &WifiScanEntry) {
        self.incoming.push(entry.clone());
    }

    /// Returns whether what the list shows changed.
    pub(crate) fn finish_scan(&mut self) -> bool {
        let finished = std::mem::take(&mut self.incoming);
        let changed = finished != self.scan;
        self.scan = finished;
        self.answer_scan() || changed
    }

    /// Keeps the last scan's list.
    /// Returns whether what the list shows changed.
    pub(crate) fn fail_scan(&mut self) -> bool {
        self.incoming.clear();
        self.answer_scan()
    }

    /// Returns whether a refresh stopped turning.
    fn answer_scan(&mut self) -> bool {
        self.scan_out
            .take()
            .is_some_and(|out| out.by == ScanAsker::Refresh)
    }

    pub(crate) fn refreshing(&self) -> bool {
        self.scan_out
            .as_ref()
            .is_some_and(|out| out.by == ScanAsker::Refresh)
    }

    /// The scan out stays out, but no longer shows on Refresh.
    fn stop_refresh(&mut self) {
        if let Some(out) = self.scan_out.as_mut() {
            out.by = ScanAsker::List;
        }
    }

    /// Returns whether what the screen shows changed.
    pub(crate) fn set_client_joined(&mut self, joined: bool) -> bool {
        let heard = if joined {
            SetupClient::Joined
        } else {
            SetupClient::Absent
        };
        std::mem::replace(&mut self.setup_client, heard) != heard
    }

    pub(crate) fn client_joined(&self) -> bool {
        self.setup_client == SetupClient::Joined
    }

    /// The last scan as the list shows it,
    /// without the setup network named `setup_ssid`.
    pub(crate) fn list(&self, setup_ssid: Option<&str>) -> WifiList {
        WifiList::new(self.scan.iter().cloned(), setup_ssid)
    }

    pub(crate) fn page(&self) -> usize {
        self.page
    }

    /// Keep the page a frame drew, so a list that shrank under
    /// the user does not jump back to their page once it grows.
    pub(crate) fn keep_shown_page(&mut self, page: usize) {
        self.page = page;
    }

    pub(crate) fn mode(&self) -> SetupMode {
        self.mode
    }

    /// A new setup opens on the device's own way, with nothing over it,
    /// on the first page of the next scan.
    pub(crate) fn start_flow(&mut self) {
        self.page = 0;
        self.scan.clear();
        self.incoming.clear();
        self.mode = SetupMode::OnDevice;
        self.typing = None;
        self.manual = None;
        self.manual_left = None;
        self.failure = None;
        self.pending = None;
        self.stop_refresh();
    }

    /// While the list `scans` on its own, asks for a scan when scanning starts
    /// and [`RESCAN`] after the last one asked for, Refresh's too,
    /// unless one is still out. Gives up on an answer lost past [`SCAN_ANSWER`].
    pub(crate) fn tick_scans(&mut self, scans: bool, now: Instant) -> ScanTick {
        if let Some(out) = self.scan_out.as_mut()
            && out.asked.is_none()
        {
            out.asked = Some(now);
            if scans {
                self.next_scan = Some(now + RESCAN);
            }
        }
        let changed = self.answer_due().is_some_and(|due| now >= due) && self.answer_scan();
        if !scans {
            self.next_scan = None;
        } else if self.next_scan.is_none_or(|due| now >= due) {
            if self.scan_out.is_none() {
                self.requests.push(WifiSetupRequest::Scan);
                self.scan_out = Some(ScanOut {
                    asked: Some(now),
                    by: ScanAsker::List,
                });
            }
            self.next_scan = Some(now + RESCAN);
        }
        let answer_due = self.answer_due().filter(|_| scans || self.refreshing());
        ScanTick {
            wake: self.next_scan.into_iter().chain(answer_due).min(),
            changed,
        }
    }

    fn answer_due(&self) -> Option<Instant> {
        let asked = self.scan_out.as_ref()?.asked?;
        Some(asked + SCAN_ANSWER)
    }

    pub(crate) fn drain_requests(&mut self) -> Vec<WifiSetupRequest> {
        std::mem::take(&mut self.requests)
    }

    /// A secured network opens its password keyboard
    /// over the list, which keeps its page for the way back.
    pub(crate) fn act_on(&mut self, tap: WifiTap) {
        match tap {
            WifiTap::ShowPage(page) => self.page = page,
            WifiTap::ShowMode(mode) => self.mode = mode,
            // A scan already out is as fresh as another would be.
            WifiTap::Refresh => {
                if self.scan_out.is_none() {
                    self.requests.push(WifiSetupRequest::Scan);
                }
                let out = self.scan_out.get_or_insert(ScanOut {
                    asked: None,
                    by: ScanAsker::Refresh,
                });
                out.by = ScanAsker::Refresh;
            }
            WifiTap::DismissFailure => self.failure = None,
            WifiTap::Network { id } => match self.scan.iter().find(|entry| entry.id == id) {
                Some(entry) if entry.secured => {
                    let typing = Typing::Password {
                        network: id,
                        ssid: entry.ssid.clone(),
                    };
                    self.typing = Some(TextEntry::new(typing, ""));
                }
                Some(entry) => {
                    let ssid = entry.ssid.clone();
                    self.ask_to_join(ssid, |ticket| WifiSetupRequest::Connect {
                        ticket,
                        id,
                        password: None,
                    });
                }
                None => tracing::warn!(?id, "a tap named a network the last scan did not find"),
            },
            WifiTap::OtherNetwork => {
                self.manual = Some(self.manual_left.clone().unwrap_or_else(ManualForm::new));
            }
            WifiTap::Manual(tap) => self.act_on_manual(tap),
        }
    }

    /// The form's text rows open the keyboard over it, prefilled.
    fn act_on_manual(&mut self, tap: ManualTap) {
        let Some(form) = self.manual.as_mut() else {
            tracing::warn!(?tap, "a tap on the form with no form shown");
            return;
        };
        match tap {
            ManualTap::ToNetworks => self.leave_form(),
            ManualTap::EditName => {
                self.typing = Some(TextEntry::new(Typing::ManualName, &form.ssid));
            }
            ManualTap::EditPassword => {
                let typing = Typing::ManualPassword {
                    ssid: form.ssid.clone(),
                };
                self.typing = Some(TextEntry::new(typing, &form.password));
            }
            ManualTap::ChooseSecurity => form.screen = ManualScreen::Security,
            ManualTap::PickSecurity(security) => {
                form.security = security;
                form.screen = ManualScreen::Form;
            }
            ManualTap::KeepSecurity => form.screen = ManualScreen::Form,
            ManualTap::Connect => {
                if !form.view().ready() {
                    return;
                }
                let ssid = form.ssid.trim().to_owned();
                let typed = std::mem::take(&mut form.password);
                let password = (form.security != WifiSecurity::None).then_some(typed);
                let security = form.security;
                self.ask_to_join(ssid.clone(), |ticket| WifiSetupRequest::ConnectHidden {
                    ticket,
                    ssid,
                    security,
                    password,
                });
                self.leave_form();
            }
        }
    }

    fn leave_form(&mut self) {
        self.manual_left = self.manual.take().map(|mut form| {
            form.password.clear();
            form
        });
    }

    /// The form, while it shows in place of the list.
    pub(crate) fn manual(&self) -> Option<ManualWifi> {
        self.manual.as_ref().map(ManualForm::view)
    }

    pub(crate) fn failure(&self) -> Option<&FailedJoin> {
        self.failure.as_ref()
    }

    pub(crate) fn typing(&self) -> bool {
        self.typing.is_some()
    }

    pub(crate) fn text_entry(&mut self) -> Option<&mut TextEntry> {
        self.typing.as_mut()
    }

    /// Close the keyboard on what it confirmed: a scanned network's password
    /// asks to join it, the form's name or password goes back to the form.
    pub(crate) fn typed(&mut self, text: String) {
        let Some(entry) = self.typing.take() else {
            return;
        };
        match (entry.typing().clone(), self.manual.as_mut()) {
            (Typing::Password { network, ssid }, _) => {
                self.ask_to_join(ssid, |ticket| WifiSetupRequest::Connect {
                    ticket,
                    id: network,
                    password: Some(text),
                });
            }
            (Typing::ManualName, Some(form)) => form.ssid = text,
            (Typing::ManualPassword { .. }, Some(form)) => form.password = text,
            (Typing::ManualName | Typing::ManualPassword { .. }, None) => {
                tracing::warn!("the form's keyboard confirmed with no form to fill");
            }
        }
    }

    fn ask_to_join(
        &mut self,
        ssid: String,
        request: impl FnOnce(WifiJoinTicket) -> WifiSetupRequest,
    ) {
        let ticket = WifiJoinTicket(self.next_ticket);
        self.next_ticket += 1;
        self.requests.push(request(ticket));
        self.started = Some(ssid.clone());
        self.pending = Some(PendingJoin { ticket, ssid });
    }

    /// The network of the join just asked for, once.
    pub(crate) fn take_started(&mut self) -> Option<String> {
        self.started.take()
    }

    /// bmc's progress shows the join the device is making, whoever asked for it.
    /// The screen follows that join, so the list's pending join stops waiting,
    /// and a failure shown from an earlier join is outdated.
    pub(crate) fn follow_progress(&mut self) {
        self.pending = None;
        self.failure = None;
    }

    /// The network of the join `ticket` names, if it still waits for its answer.
    pub(crate) fn take_pending(&mut self, ticket: WifiJoinTicket) -> Option<String> {
        self.pending
            .take_if(|join| join.ticket == ticket)
            .map(|join| join.ssid)
    }

    pub(crate) fn fail_join(&mut self, failure: FailedJoin) {
        self.typing = None;
        self.manual = None;
        self.failure = Some(failure);
    }

    pub(crate) fn wait_for_ap(&mut self) {
        self.setup_ap = SetupAp::Returning;
    }

    pub(crate) fn ap_back(&mut self) {
        self.setup_ap = SetupAp::Up;
    }

    pub(crate) fn awaiting_ap(&self) -> bool {
        self.setup_ap == SetupAp::Returning
    }

    /// Back to what the keyboard opened over, unchanged.
    pub(crate) fn close_keyboard(&mut self) {
        self.typing = None;
    }

    /// Off the list's screen, nothing that was over it stays,
    /// nor a refresh its Refresh button would show.
    pub(crate) fn close_over_list(&mut self) {
        self.typing = None;
        self.manual = None;
        self.stop_refresh();
    }
}
