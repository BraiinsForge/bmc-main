// Copyright (C) 2025  Braiins Systems s.r.o.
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

use std::fmt::Debug;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::alarm::{AlarmBackend, AlarmBus, AlarmEvent};
use crate::backlight::DisplayBacklightDriver;
use crate::boser::{StreamConfig, Timing};
use crate::button_manager::ButtonManager;
use crate::compositor::{
    AccessPointInfo, AlarmCommand, Compositor, CompositorEvent, SetupProgress, UpgradeKind,
    UpgradeRunSnapshot, UpgradeRunStatus, run_night_mode_cycling_task, run_screen_blank_reset_task,
};
use crate::config::{ConfigDefaults, ConfigHandle};
use crate::credential;
use crate::initial_setup::{InitSetupState, InitialSetup, Uplink};
use crate::led::{LedController, run_led_state_task};
use crate::led_coordinator::LedCoordinatorHandle;
use crate::manager::{BmcManager, BmcState, UpgradeMarker};
use crate::secret_store::SecretStoreHandle;
use crate::sound::SoundController;
use crate::system_manager::{ScreenRequest, SystemManager};
use crate::system_upgrade::boser;
use crate::system_upgrade::{StateService, SystemUpgradeService};
use crate::web::{ServerConfig, WebService};
use crate::widget::{Coordinator, UpgradeWidgetLifecycle, WidgetManager, WidgetRegistry};
use anyhow::Result;
use bmc_button::Buttons;
use bmc_led::led_driver::LedDriver;
use bmc_net::{NetworkManager, SetupApClient, WifiControl};
use bmc_platform::{HardwareCapabilities, HardwareProfile};
use bmc_scheduler::JobScheduler;
use bmc_upgrade::firmware::FirmwareIndex;
use bmc_upgrade::packages::PackageBackend;
use tokio::net::TcpListener;
use tokio::sync::{Mutex, broadcast};
use tokio::sync::{RwLock, watch};
use tracing::{error, info, warn};

/// The ringing alarm's time and day period, in the language the display speaks;
/// the period is empty on a 24-hour clock, as `alarm_ringing` carries it.
fn alarm_ring_time(
    localization: &crate::config::LocalizationConfig,
    offered: Option<&[bmc_intl::Language]>,
    time: chrono::NaiveTime,
) -> (String, String) {
    let clock = bmc_intl::shared_formatter(localization.spoken_language(offered)).clock(
        time,
        localization.time_system,
        bmc_intl::TimePrecision::Minute,
    );
    let period = clock
        .day_period
        .map(|period| period.text)
        .unwrap_or_default();
    (clock.digits, period)
}

/// Bridge the alarm domain and the alarm overlay through the compositor.
///
/// Outbound: `AlarmBus` events become `deck_alarm_v1` ring/stop signals on the
/// overlay. Inbound: the overlay's dismiss/snooze requests (relayed by the
/// compositor over `alarm_receiver`) become `AlarmBus` commands the
/// `AlarmController` acts on. `AlarmController` itself never learns the
/// compositor exists — this listener is the only translator between them.
fn spawn_alarm_overlay_listener(
    compositor: Arc<dyn Compositor>,
    alarm_bus: AlarmBus,
    config_handle: Arc<RwLock<ConfigHandle>>,
) {
    let mut events = alarm_bus.subscribe_events();
    let mut commands = compositor.alarm_receiver();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Ok(AlarmEvent::Started { alarm }) => {
                        let localization =
                            config_handle.read().await.localization_config().clone();
                        let offered = crate::i18n::offered_by(&*compositor);
                        let (time, period) =
                            alarm_ring_time(&localization, offered.as_deref(), alarm.data.time);
                        // Offer snooze only while it is actually available; the
                        // controller enforces the same predicate before snoozing.
                        let snooze_allowed = alarm.snooze_allowed();
                        if let Err(err) = compositor.broadcast_alarm_ring(
                            time,
                            period,
                            alarm.data.name,
                            snooze_allowed,
                        ) {
                            tracing::warn!(error = %err, "failed to signal alarm ring to overlay");
                        }
                    }
                    Ok(AlarmEvent::Stopped { .. } | AlarmEvent::Snoozed) => {
                        if let Err(err) = compositor.broadcast_alarm_stop() {
                            tracing::warn!(error = %err, "failed to signal alarm stop to overlay");
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(skipped = n, "alarm event receiver lagged");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                command = commands.recv() => match command {
                    Some(AlarmCommand::Dismiss) => alarm_bus.stop_current(),
                    Some(AlarmCommand::Snooze) => alarm_bus.snooze(),
                    None => break,
                },
            }
        }
    });
}

/// Track the ringing alarm as a `watch<bool>` for the screen auto-off inhibit:
/// `Started` → true, `Stopped`/`Snoozed` → false. Subscribes synchronously so a
/// ring fired before the task is scheduled is not missed (cf.
/// `spawn_alarm_overlay_listener`).
fn spawn_alarm_ringing_watch(alarm_bus: &AlarmBus) -> watch::Receiver<bool> {
    let mut events = alarm_bus.subscribe_events();
    let (tx, rx) = watch::channel(false);
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(AlarmEvent::Started { .. }) => {
                    let _ = tx.send(true);
                }
                Ok(AlarmEvent::Stopped { .. } | AlarmEvent::Snoozed) => {
                    let _ = tx.send(false);
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!(skipped = n, "alarm ringing watch lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    rx
}

/// Polls a `SetupPending` boot spends waiting for an IP
/// before bmc gives up and factory-resets: 20 s at the delay below.
/// Carried over from the stable-26.02 `display_tasks`.
const SETUP_IP_POLL_ATTEMPTS: usize = 10;
const SETUP_IP_POLL_DELAY: Duration = Duration::from_secs(2);
/// How long a setup AP gets to come up before bmc reboots, which is also
/// how long the interface takes to finish switching out of AP mode.
const SETUP_AP_WINDOW: Duration = Duration::from_secs(30);
/// How often the published setup URL is rechecked against the live uplink
/// while a setup screen is on display.
const SETUP_URL_REFRESH_PERIOD: Duration = Duration::from_secs(2);
/// Refreshes without any destination before a board whose AP never came up
/// gives up: one setup-AP window, the first refresh firing at once.
const SETUP_AP_REFRESHES: usize = periods_in(SETUP_AP_WINDOW, SETUP_URL_REFRESH_PERIOD);
/// Refreshes without a reachable destination before the shown one leaves the screen:
/// long enough that a DHCP renew never blanks it,
/// short enough that a pulled cable does not leave a dead URL up while the AP restarts.
/// Shorter than the connect-info screen's own grace (`ADDRESS_LOSS_GRACE`, in
/// bmc-overlay-device-info), which covers the same pulled cable one screen later:
/// this one has an AP coming up behind it, that one only the next lease.
const SETUP_URL_CLEAR_AFTER: usize = 3;
/// Total polls the watchdog spends before standing down without a verdict:
/// the deadline's own, plus a setup-AP window's worth
/// for the interface to finish switching out of AP mode.
const SETUP_IP_POLL_CAP: usize =
    SETUP_IP_POLL_ATTEMPTS + periods_in(SETUP_AP_WINDOW, SETUP_IP_POLL_DELAY);
/// How long the unexpected-error screen stays visible before the recovery
/// reboot; mirrors `initial_setup`'s own reboot delay.
const SETUP_ERROR_REBOOT_DELAY: Duration = Duration::from_secs(10);

/// How many whole `period`s fit in `window`.
#[expect(
    clippy::integer_division,
    reason = "the window is a whole number of periods; the floor is intended"
)]
const fn periods_in(window: Duration, period: Duration) -> usize {
    (window.as_millis() / period.as_millis()) as usize
}

fn setup_progress(state: Option<InitSetupState>) -> SetupProgress {
    match state {
        None => SetupProgress::Idle,
        Some(InitSetupState::SwitchingUplink { uplink }) => match uplink {
            Uplink::Ethernet => SetupProgress::SwitchingUplink,
            Uplink::Wifi { ssid } => SetupProgress::ConnectingToWifi { wifi_ssid: ssid },
        },
        Some(InitSetupState::WifiConnectionSuccess) => SetupProgress::WifiConnectionSuccess,
        Some(InitSetupState::WifiConnectionFailed) => SetupProgress::WifiConnectionFailed,
        Some(InitSetupState::WifiReconfigSuccess) => SetupProgress::WifiReconfigSuccess,
        Some(InitSetupState::DeviceSetupSuccess) => SetupProgress::DeviceSetupSuccess,
        Some(InitSetupState::UnexpectedError { restarting }) => {
            SetupProgress::UnexpectedError { restarting }
        }
    }
}

/// What the setup screen advertises, tracked across refreshes so the overlay
/// hears about changes only.
#[derive(Debug, Default)]
struct Destination {
    shown: Option<AccessPointInfo>,
    ever_shown: bool,
    /// Consecutive refreshes that found nothing reachable.
    misses: usize,
}

/// Whether a client has joined the setup AP, as last read.
#[derive(Debug, Default)]
struct ClientJoined(Option<bool>);

impl ClientJoined {
    /// Folds one reading in, returning whether a client joined
    /// only when the overlay has not heard it yet.
    /// An unknown reading leaves the last one standing.
    fn observe(&mut self, reading: SetupApClient) -> Option<bool> {
        let joined = match reading {
            SetupApClient::Joined => true,
            SetupApClient::Absent => false,
            SetupApClient::Unknown => return None,
        };
        (self.0.replace(joined) != Some(joined)).then_some(joined)
    }
}

/// What one refresh asks of the overlay.
#[derive(Debug, PartialEq, Eq)]
enum Publication {
    Keep,
    Show(AccessPointInfo),
    Clear,
    /// Nothing became reachable within the setup-AP window.
    GiveUp,
}

impl Destination {
    /// Folds one reading in.
    /// A miss is a transition first (an AP restarting after a cable pull, a lease being renewed),
    /// so the shown destination survives a few of them before it is cleared.
    /// Giving up is for a board whose AP never came up at all;
    /// once anything was shown, misses only clear the screen.
    fn observe(&mut self, current: Option<AccessPointInfo>, may_give_up: bool) -> Publication {
        let Some(ap) = current else {
            self.misses += 1;
            if self.shown.is_some() {
                if self.misses < SETUP_URL_CLEAR_AFTER {
                    return Publication::Keep;
                }
                self.shown = None;
                return Publication::Clear;
            }
            if may_give_up && !self.ever_shown && self.misses >= SETUP_AP_REFRESHES {
                return Publication::GiveUp;
            }
            return Publication::Keep;
        };
        self.misses = 0;
        if self.shown.as_ref() == Some(&ap) {
            return Publication::Keep;
        }
        self.shown = Some(ap.clone());
        self.ever_shown = true;
        Publication::Show(ap)
    }
}

/// The access point the setup screen should advertise right now:
/// SSID + URL while the AP broadcasts and can be named, the cable's URL
/// where the cable parks the AP or while the AP cannot be advertised,
/// `None` while neither is reachable (the AP may still be coming up).
async fn current_access_point(
    network: &dyn NetworkManager,
    setup_ap: Option<&dyn WifiControl>,
) -> Option<AccessPointInfo> {
    let wired = network.ethernet_ipv4().await.map(|ip| AccessPointInfo {
        ssid: String::new(),
        setup_url: format!("http://{ip}/"),
    });
    let Some(wifi) = setup_ap else {
        return wired;
    };
    // Where the cable parks the AP, the screen shows the cable
    // at once rather than flash an SSID that is going away.
    if wired.is_some() && wifi.cable_parks_setup_ap() {
        return wired;
    }
    let Some(host) = wifi.captive_portal_redirect_host().await else {
        return wired;
    };
    // `ap_ssid` never falls back to the joined station network, so the screen
    // cannot advertise the station SSID while the AP is still coming up.
    let Some(ssid) = wifi.ap_ssid().await else {
        return wired;
    };
    Some(AccessPointInfo {
        ssid,
        setup_url: format!("http://{host}/"),
    })
}

/// The Wi-Fi radio while it broadcasts the setup AP.
/// The platform's hotplug parks the AP without telling bmc,
/// and its SSID is configuration that outlives it, so the radio is asked.
async fn running_setup_ap(network: &dyn NetworkManager) -> Option<&dyn WifiControl> {
    let wifi = network.wifi()?;
    wifi.setup_ap_up().await.then_some(wifi)
}

/// Tell the overlays the setup AP is gone, and any client with it.
fn clear_setup_ap(compositor: &dyn Compositor) {
    if let Err(err) = compositor.broadcast_access_point(None) {
        warn!(%err, "failed to signal access point to overlay");
    }
    // The compositor replays this on bind, so a client
    // that was on the AP must not outlive it there.
    if let Err(err) = compositor.broadcast_wifi_setup_client(false) {
        warn!(%err, "failed to signal the setup AP's client to overlay");
    }
}

/// Whether a client has joined the setup AP: never while the AP is down,
/// and unknown where the radio does not answer within one refresh.
async fn setup_ap_client(setup_ap: Option<&dyn WifiControl>) -> SetupApClient {
    // A down radio gives no answer,
    // which would keep a client that left with the AP.
    let Some(wifi) = setup_ap else {
        return SetupApClient::Absent;
    };
    // The refresh waits for this reading, and a stuck `ubus` call
    // would hold the access point back for its 20 s timeout.
    tokio::time::timeout(SETUP_URL_REFRESH_PERIOD, wifi.setup_ap_client())
        .await
        .unwrap_or(SetupApClient::Unknown)
}

/// The `SetupPending` recovery policy carried over from stable-26.02:
/// a boot with saved credentials that never obtains an IP is factory-reset,
/// so the next boot lands back in the setup AP instead of a dead end.
async fn run_setup_pending_watchdog<T: BmcManager>(
    compositor: Arc<dyn Compositor>,
    manager: Arc<T>,
) {
    let mut run = 0;
    for _ in 0..SETUP_IP_POLL_CAP {
        // NOTE: a wired uplink is the reachability this watchdog exists to
        // confirm, and a device set up over it has no station to read.
        if manager.network_manager().ethernet_ipv4().await.is_some() {
            return;
        }
        match bmc_net::station_ip_address(manager.network_manager()).await {
            Ok(Some(_)) => return,
            Ok(None) => run += 1,
            Err(err) => {
                warn!(%err, "cannot tell whether the device has an uplink");
                run = 0;
            }
        }
        if run >= SETUP_IP_POLL_ATTEMPTS {
            break;
        }
        tokio::time::sleep(SETUP_IP_POLL_DELAY).await;
    }
    // A read that failed is not evidence of a missing uplink, and the reset
    // destroys the configuration, so the deadline counts only an unbroken run
    // of conclusive polls: an interface still switching out of AP mode reads
    // either way and never accumulates one. Past the cap the boot goes without
    // its watchdog, and says so rather than leaving the connect screen up.
    if run < SETUP_IP_POLL_ATTEMPTS {
        error!("skipping the setup-pending factory reset: the uplink could not be read");
        if let Err(err) = compositor
            .broadcast_setup_progress(SetupProgress::UnexpectedError { restarting: false })
        {
            warn!(%err, "failed to signal setup error to overlay");
        }
        return;
    }
    warn!("no IP within the setup-pending deadline; factory-resetting");
    if let Err(err) =
        compositor.broadcast_setup_progress(SetupProgress::UnexpectedError { restarting: true })
    {
        warn!(%err, "failed to signal setup error to overlay");
    }
    if let Err(err) = manager.factory_reset(false).await {
        error!(%err, "factory reset failed");
    }
}

/// Report a setup failure the device cannot get past, and restart the device
/// only when a restart is what resolves it.
///
/// With nothing to fall back to the device is unusable until setup completes,
/// so it reboots after a dwell long enough to read the screen.
/// A device that merely opened setup mode keeps running instead:
/// restarting it unprompted would cost more than the failed access point does.
/// Its screen steps aside on its own once the failure has been read,
/// so the report does not cost the device its scenes.
async fn fail_setup<T: BmcManager>(compositor: &dyn Compositor, manager: &T, state: BmcState) {
    let restarting = match state {
        BmcState::FactoryDefault | BmcState::SetupPending => true,
        BmcState::WifiReconfiguration | BmcState::Operational | BmcState::Unsupported => false,
    };
    if let Err(err) =
        compositor.broadcast_setup_progress(SetupProgress::UnexpectedError { restarting })
    {
        warn!(%err, "failed to signal setup error to overlay");
    }
    if !restarting {
        return;
    }
    tokio::time::sleep(SETUP_ERROR_REBOOT_DELAY).await;
    if let Err(err) = manager.reboot().await {
        error!(%err, "recovery reboot failed");
    }
}

/// Keep the setup screen's destination in step with what is reachable:
/// the setup AP's SSID and wizard URL, the wizard URL alone over a wired uplink,
/// nothing while neither answers, or the failure report when the AP never came up.
/// An ethernet cable plugged or pulled can swap between these while the screen is up.
/// Each refresh also reports whether a client has joined the setup AP.
///
/// Runs in its own task, not the listener's: the wait inside it runs
/// to half a minute, while transitions must keep flowing throughout.
/// Otherwise the screens reporting them are lost.
async fn publish_access_point<T: BmcManager>(
    compositor: Arc<dyn Compositor>,
    manager: Arc<T>,
    state: BmcState,
) {
    // Giving up restarts the device to bring a failed AP back. A board without
    // WiFi has no AP to bring back, only a cable to wait for.
    let may_give_up = manager.network_manager().wifi().is_some();
    let mut destination = Destination::default();
    let mut client = ClientJoined::default();
    let mut refresh = tokio::time::interval(SETUP_URL_REFRESH_PERIOD);
    refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        refresh.tick().await;
        let network = manager.network_manager();
        let setup_ap = running_setup_ap(network).await;
        let (joined, current) = tokio::join!(
            setup_ap_client(setup_ap),
            current_access_point(network, setup_ap)
        );
        if let Some(joined) = client.observe(joined)
            && let Err(err) = compositor.broadcast_wifi_setup_client(joined)
        {
            warn!(%err, "failed to signal the setup AP's client to overlay");
        }
        let published = match destination.observe(current, may_give_up) {
            Publication::Keep => continue,
            Publication::Show(ap) => compositor.broadcast_access_point(Some(ap)),
            Publication::Clear => compositor.broadcast_access_point(None),
            Publication::GiveUp => {
                warn!("setup AP did not come up and no wired uplink is present");
                fail_setup(compositor.as_ref(), manager.as_ref(), state).await;
                return;
            }
        };
        if let Err(err) = published {
            warn!(%err, "failed to signal access point to overlay");
        }
    }
}

/// What a `SetupPending` boot is waiting on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupPendingWait {
    /// A WiFi join, which the watchdog judges: a station that never gets an
    /// address is a failed join, and the factory reset brings the setup AP back.
    WifiJoin,
    /// A cable, on a board with a port and no enabled station saved: there is
    /// no join to judge, and no reset would bring the cable.
    Cable,
}

/// Decide what a `SetupPending` boot waits on from what the board has.
/// A station list that cannot be read counts as no station: waiting on a
/// cable that may come beats resetting the board over a read failure.
async fn setup_pending_wait(
    network: &dyn NetworkManager,
    ethernet_supported: bool,
) -> SetupPendingWait {
    if !ethernet_supported {
        return SetupPendingWait::WifiJoin;
    }
    let Some(wifi) = network.wifi() else {
        return SetupPendingWait::Cable;
    };
    let station_saved = match wifi.saved_networks().await {
        Ok(networks) => networks.iter().any(|status| {
            status.enabled
                && status
                    .configuration
                    .as_ref()
                    .is_some_and(|conf| !conf.ssid.is_empty())
        }),
        Err(err) => {
            warn!(%err, "cannot read the saved WiFi networks; waiting on the cable");
            false
        }
    };
    if station_saved {
        SetupPendingWait::WifiJoin
    } else {
        SetupPendingWait::Cable
    }
}

/// Whether `state` runs the setup AP.
///
/// The watch only wakes the listener; the state read in the same pass decides.
/// Otherwise a setup state reaches the overlay alongside a downed access point,
/// which its setup screen shows as `Starting setup WiFi...` forever.
fn runs_setup_ap(state: BmcState) -> bool {
    match state {
        BmcState::FactoryDefault | BmcState::WifiReconfiguration => true,
        BmcState::SetupPending | BmcState::Operational | BmcState::Unsupported => false,
    }
}

/// Mirror bmc's device lifecycle to the device-info overlay
/// and run the boot-time recovery policies the stable-26.02 `display_tasks` owned.
///
/// Outbound only: the current `BmcState`, setup-flow transitions,
/// and the setup-AP SSID/URL become `deck_device_info_v1` events,
/// emitted the moment they happen — every screen-hold timer lives in the overlay.
/// The recovery timers (IP deadline, AP deadline) stay here
/// because their outcomes are device policy, not display.
fn spawn_device_info_listener<T: BmcManager + 'static>(
    compositor: Arc<dyn Compositor>,
    manager: Arc<T>,
    mut setup_rx: watch::Receiver<Option<InitSetupState>>,
    mut setup_ap_rx: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        if manager
            .network_manager()
            .provisioning()
            .device_state()
            .await
            == BmcState::SetupPending
        {
            let ethernet_supported = HardwareProfile::for_product(manager.platform().product())
                .capabilities()
                .ethernet_supported;
            match setup_pending_wait(manager.network_manager(), ethernet_supported).await {
                SetupPendingWait::WifiJoin => {
                    tokio::spawn(run_setup_pending_watchdog(
                        compositor.clone(),
                        manager.clone(),
                    ));
                }
                SetupPendingWait::Cable => {
                    info!(
                        "no WiFi station saved on a wired board; skipping the setup-pending watchdog"
                    );
                }
            }
        }

        // The seeded value is what the first pass covers: a FactoryDefault boot
        // already has its AP up, so waiting for a change first waits forever.
        setup_ap_rx.mark_unchanged();
        let mut setup_mode_changed = true;
        let mut resolving: Option<tokio::task::JoinHandle<()>> = None;
        loop {
            if std::mem::take(&mut setup_mode_changed) {
                let state = manager
                    .network_manager()
                    .provisioning()
                    .device_state()
                    .await;
                if let Err(err) = compositor.broadcast_device_state(state) {
                    warn!(%err, "failed to signal device state to overlay");
                }
                // A newer transition supersedes one still resolving: its answer
                // would describe an access point that has since changed.
                if let Some(handle) = resolving.take() {
                    handle.abort();
                }
                if runs_setup_ap(state) {
                    resolving = Some(tokio::spawn(publish_access_point(
                        compositor.clone(),
                        manager.clone(),
                        state,
                    )));
                } else {
                    clear_setup_ap(&*compositor);
                }
            }
            tokio::select! {
                changed = setup_ap_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    setup_mode_changed = true;
                }
                changed = setup_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let progress = setup_progress(setup_rx.borrow_and_update().clone());
                    // Setup completion moves the lifecycle to Operational
                    // without touching the AP watch; refresh the state
                    // so the overlay's replay cache does not stay on a setup state.
                    let completed = matches!(progress, SetupProgress::DeviceSetupSuccess);
                    if let Err(err) = compositor.broadcast_setup_progress(progress) {
                        warn!(%err, "failed to signal setup progress to overlay");
                    }
                    if completed {
                        let state = manager.network_manager().provisioning().device_state().await;
                        if let Err(err) = compositor.broadcast_device_state(state) {
                            warn!(%err, "failed to signal device state to overlay");
                        }
                    }
                }
            }
        }
    });
}

fn spawn_upgrade_run_listener(
    compositor: Arc<dyn Compositor>,
    receiver: watch::Receiver<Option<UpgradeRunSnapshot>>,
) {
    tokio::spawn(async move {
        forward_upgrade_run_status(receiver, |snapshot| match snapshot {
            Some(snapshot) => compositor.set_upgrade_state(snapshot),
            None => compositor.clear_upgrade_state(),
        })
        .await;
    });
}

/// Hand the compositor the packages version now, and again after each package upgrade,
/// which installs another while bmc keeps running.
fn spawn_packages_version_listener<T: BmcManager + 'static>(
    compositor: Arc<dyn Compositor>,
    manager: Arc<T>,
    mut runs: watch::Receiver<Option<UpgradeRunSnapshot>>,
) {
    tokio::spawn(async move {
        loop {
            let version = manager.packages_version().await;
            if let Err(error) = compositor.broadcast_packages_version(version) {
                warn!(%error, "failed to hand the packages version to the compositor");
            }
            if !packages_installed(&mut runs).await {
                break;
            }
        }
    });
}

/// Wait for a package upgrade to succeed; `false` once no run can come any more.
async fn packages_installed(runs: &mut watch::Receiver<Option<UpgradeRunSnapshot>>) -> bool {
    loop {
        if runs.changed().await.is_err() {
            return false;
        }
        let succeeded = runs.borrow_and_update().as_ref().is_some_and(|run| {
            run.state
                == UpgradeRunStatus::Succeeded {
                    kind: UpgradeKind::Packages,
                }
        });
        if succeeded {
            return true;
        }
    }
}

fn post_upgrade_kind(firmware: UpgradeMarker, service: UpgradeMarker) -> Option<UpgradeKind> {
    if firmware != UpgradeMarker::Absent {
        Some(UpgradeKind::Firmware)
    } else if service == UpgradeMarker::Consumed {
        Some(UpgradeKind::Packages)
    } else {
        None
    }
}

async fn forward_upgrade_run_status<F>(
    mut receiver: watch::Receiver<Option<UpgradeRunSnapshot>>,
    mut apply: F,
) where
    F: FnMut(Option<UpgradeRunSnapshot>) -> Result<(), crate::compositor::CompositorError>,
{
    receiver.mark_changed();
    loop {
        if receiver.changed().await.is_err() {
            break;
        }
        let snapshot = receiver.borrow_and_update().clone();
        if let Err(error) = apply(snapshot) {
            warn!(%error, "failed to relay upgrade run status to compositor");
        }
    }
}

/// Turn compositor events into the screen request and touch hold the auto-off loop reads.
async fn relay_compositor_events(
    mut events: broadcast::Receiver<CompositorEvent>,
    screen_request: watch::Sender<ScreenRequest>,
    touch_held: watch::Sender<Option<tokio::time::Instant>>,
) {
    loop {
        match events.recv().await {
            Ok(CompositorEvent::TouchSequenceStarted) => {
                screen_request.send_replace(ScreenRequest::Wake);
                touch_held.send_replace(Some(tokio::time::Instant::now()));
            }
            Ok(CompositorEvent::TouchSequenceEnded) => {
                touch_held.send_replace(None);
            }
            Err(broadcast::error::RecvError::Lagged(n)) => {
                warn!(skipped = n, "compositor event receiver lagged");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Whether the Boser observers run, and why not when they do not.
#[derive(Debug, PartialEq, Eq)]
enum BoserObservation {
    Observe(SocketAddr),
    SelfManaged,
    AddressMissing,
}

fn boser_observation(boser_managed: bool, address: Option<SocketAddr>) -> BoserObservation {
    if !boser_managed {
        BoserObservation::SelfManaged
    } else if let Some(address) = address {
        BoserObservation::Observe(address)
    } else {
        BoserObservation::AddressMissing
    }
}

#[derive(Debug)]
pub struct App<T, U, V>
where
    T: BmcManager,
    U: DisplayBacklightDriver,
    V: FirmwareIndex,
{
    listener: TcpListener,
    manager: Arc<T>,
    session_manager: Arc<T::SessionManager>,
    config: Configuration,
    system_upgrade_service: SystemUpgradeService<V, T>,
    config_handle: Arc<RwLock<ConfigHandle>>,
    secret_store: Arc<RwLock<SecretStoreHandle>>,
    initial_setup: InitialSetup<T, V>,
    button_manager: ButtonManager<T>,
    led_controller: LedController<T>,
    led_coordinator: LedCoordinatorHandle,
    widget_coordinator: Arc<Coordinator>,
    widget_registry: Arc<WidgetRegistry>,
    widget_reload_task: tokio::task::JoinHandle<()>,
    file_token_poller: tokio::task::JoinHandle<()>,
    upload_gc_task: tokio::task::JoinHandle<()>,
    boser_upgrade_observer: Option<tokio::task::JoinHandle<()>>,
    boser_timezone_observer: Option<tokio::task::JoinHandle<()>>,
    system_manager: SystemManager<U>,
    sound_controller: SoundController,
    alarm_backend: AlarmBackend,
    hardware_capabilities: HardwareCapabilities,
    upgrade_route: boser::UpgradeRoute,
    upload_store: Arc<crate::uploads::UploadStore>,
    upload_collector: Arc<crate::uploads::UploadCollector>,
}

struct AppServer<T, U, V>
where
    T: BmcManager,
    U: DisplayBacklightDriver,
    V: FirmwareIndex,
{
    listener: TcpListener,
    button_manager: ButtonManager<T>,
    widget_reload_task: tokio::task::JoinHandle<()>,
    file_token_poller: tokio::task::JoinHandle<()>,
    upload_gc_task: tokio::task::JoinHandle<()>,
    boser_upgrade_observer: Option<tokio::task::JoinHandle<()>>,
    boser_timezone_observer: Option<tokio::task::JoinHandle<()>>,
    widget_shutdown_config: Arc<RwLock<ConfigHandle>>,
    widget_coordinator: Arc<Coordinator>,
    web_service: WebService<T, T::SessionManager, V, U>,
    alarm_backend: AlarmBackend,
}

async fn abort_background_task(name: &str, task: tokio::task::JoinHandle<()>) {
    task.abort();
    if let Err(error) = task.await
        && !error.is_cancelled()
    {
        warn!(%error, name, "background task failed before shutdown");
    }
}

impl<T, U, V> AppServer<T, U, V>
where
    T: BmcManager,
    U: DisplayBacklightDriver,
    V: FirmwareIndex,
{
    async fn run(self) -> Result<()> {
        tokio::spawn(self.button_manager.run());

        let server_result = self.web_service.run(self.listener).await;

        // In case the app panics, this is not executed.
        // The children are SIGKILL'd thanks to kill_on_drop(true).
        abort_background_task("widget reload", self.widget_reload_task).await;
        if let Some(observer) = self.boser_upgrade_observer {
            abort_background_task("boser upgrade observer", observer).await;
        }
        if let Some(observer) = self.boser_timezone_observer {
            abort_background_task("boser timezone observer", observer).await;
        }
        abort_background_task("file token poller", self.file_token_poller).await;
        abort_background_task("upload GC", self.upload_gc_task).await;
        self.widget_coordinator
            .stop_all(&self.widget_shutdown_config)
            .await;
        drop(self.alarm_backend);
        server_result?;
        Ok(())
    }
}

impl<T, U, V> App<T, U, V>
where
    T: BmcManager,
    U: DisplayBacklightDriver,
    V: FirmwareIndex,
{
    #[expect(
        clippy::too_many_arguments,
        reason = "initialization collects independent subsystem handles; grouping them \
                  into a wrapper struct just to satisfy the lint would hurt clarity"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "init wires all subsystems sequentially; splitting into helpers \
                  would obscure the initialization order without reducing complexity"
    )]
    pub async fn init(
        config: Configuration,
        manager: Arc<T>,
        session_manager: T::SessionManager,
        backlight_driver: Arc<Mutex<U>>,
        led_driver: LedDriver,
        firmware_index: V,
        package_backend: Arc<dyn PackageBackend>,
        buttons: Arc<Box<dyn Buttons + Send + Sync>>,
        compositor: Arc<dyn Compositor>,
        wayland_display: Option<String>,
    ) -> Result<Self> {
        // Captured here, not where the collection job is registered: the
        // startup floor measures the boot window, and registration happens
        // hundreds of lines of service construction later.
        let started = tokio::time::Instant::now();

        let listener = TcpListener::bind(config.address).await?;

        let hardware_capabilities = compositor.hardware_capabilities();

        let state_service = StateService::new();

        let (mut config_handle, extracted_accounts) = ConfigHandle::init(
            config.config_path.clone(),
            ConfigDefaults {
                brightness_pct: config.default_brightness_pct,
                night_mode_brightness_pct: config.default_night_mode_brightness_pct,
                sound_volume_pct: config.default_volume_pct,
                night_mode_sound_volume_pct: config.default_night_mode_volume_pct,
                product: manager.platform().product(),
                languages: crate::i18n::I18nMarker::new(config.server_config.i18n_marker.clone())
                    .languages(),
            },
        )
        .await;

        // Store first: the config may only stop carrying secrets once they are safely stored.
        // A failed store write leaves them in the on-disk config for the next boot to retry
        // — a guarantee that lasts only until the first config save writes v2 without them.
        // They also stay in the running store, so any later account edit persists them.
        let mut secret_store = SecretStoreHandle::init(&config.config_path).await;
        credential::seed_local_bos_account(&mut secret_store, &hardware_capabilities).await;
        match secret_store.merge_extracted(extracted_accounts).await {
            Ok(false) => {}
            Ok(true) => {
                if let Err(err) = config_handle.save().await {
                    warn!(
                        ?err,
                        "failed to persist the config after account extraction"
                    );
                }
            }
            Err(err) => error!(
                ?err,
                "failed to persist extracted accounts; leaving them in the config"
            ),
        }

        let autoupgrade_config = config_handle.autoupgrade();
        let led_enabled = config_handle.led_enabled();

        let config_handle = Arc::new(RwLock::new(config_handle));
        let secret_store = Arc::new(RwLock::new(secret_store));
        let upload_store = Arc::new(crate::uploads::UploadStore::new(
            config.uploads_dir.clone(),
            crate::uploads::UPLOADS_BUDGET_BYTES,
        ));
        let upload_collector = Arc::new(crate::uploads::UploadCollector::new(
            Arc::clone(&upload_store),
            Arc::clone(&config_handle),
        ));
        let upload_gc_task = Arc::clone(&upload_collector).spawn_periodic();

        let scheduler = JobScheduler::init(
            manager.watch_timezone_updates(),
            config.crontab_path.clone(),
        )
        .await;

        let widget_manager =
            WidgetManager::init(config.widgets_paths.clone(), config.capture_widget_output).await;
        let widget_registry = widget_manager.registry();
        let widget_coordinator = Arc::new(Coordinator::new(
            widget_manager,
            compositor.clone(),
            wayland_display,
            widget_registry.clone(),
            hardware_capabilities,
            secret_store.clone(),
            Arc::clone(&upload_store),
        ));
        // Subscribe before the poller starts, so the first read's change
        // signal waits in the channel instead of firing into no receiver.
        let file_tokens_rx = widget_coordinator.file_tokens().subscribe();
        let file_token_poller = widget_coordinator
            .file_tokens()
            .clone()
            .spawn_poller(secret_store.clone());
        let widget_reload_task = crate::widget::spawn_reload_signal_task(
            widget_coordinator.clone(),
            config_handle.clone(),
        )?;

        let system_upgrade_service = SystemUpgradeService::new(
            firmware_index,
            &config.upgrade_image_path,
            manager.clone(),
            state_service.clone(),
            scheduler.clone(),
            started,
            hardware_capabilities,
            package_backend,
            Arc::new(UpgradeWidgetLifecycle::new(
                widget_coordinator.clone(),
                config_handle.clone(),
            )),
            config.pending_install_path.clone(),
        );

        spawn_upgrade_run_listener(
            compositor.clone(),
            system_upgrade_service.subscribe_run_status(),
        );
        spawn_packages_version_listener(
            compositor.clone(),
            manager.clone(),
            system_upgrade_service.subscribe_run_status(),
        );
        // Consume both even though only one decides the outcome: a firmware
        // upgrade activates its generation after the reboot, so it can leave a
        // service marker that would otherwise replay later.
        let firmware_marker = manager.consume_upgrade_marker().await;
        let service_marker = manager.consume_service_upgrade_marker().await;
        if let Some(kind) = post_upgrade_kind(firmware_marker, service_marker)
            && manager
                .network_manager()
                .provisioning()
                .device_state()
                .await
                == BmcState::Operational
        {
            system_upgrade_service.publish_post_reboot_success(kind);
        }
        system_upgrade_service
            .autoupgrade_init(autoupgrade_config.enabled)
            .await;
        system_upgrade_service
            .gc_init(config.nix_gc_config_path.clone())
            .await;

        let sound_controller =
            SoundController::new(config_handle.clone(), config.sounds_dir.clone());

        let initial_setup = InitialSetup::new(
            manager.clone(),
            Arc::new(AtomicBool::new(false)),
            config_handle.clone(),
            system_upgrade_service.clone(),
        );

        spawn_device_info_listener(
            compositor.clone(),
            manager.clone(),
            initial_setup.subscribe(),
            manager
                .network_manager()
                .provisioning()
                .watch_setup_ap_active(),
        );
        crate::wifi_setup::spawn_wifi_setup_handler(
            compositor.clone(),
            manager.clone(),
            initial_setup.clone(),
        );
        crate::initial_setup::spawn_device_info_handler(compositor.clone(), initial_setup.clone());

        let alarm_bus = AlarmBus::new();

        // Subscribe the overlay listener before the controller inits: it calls
        // `subscribe_events()` synchronously, so the receiver exists before the
        // controller can emit a `Started` event a fresh subscriber would miss.
        spawn_alarm_overlay_listener(compositor.clone(), alarm_bus.clone(), config_handle.clone());
        // Same discipline for the screen auto-off inhibit: subscribe now so a
        // ring during startup can't be missed.
        let alarm_ringing = spawn_alarm_ringing_watch(&alarm_bus);

        let alarm_backend = AlarmBackend::init(
            hardware_capabilities.alarm_supported,
            config_handle.clone(),
            scheduler.clone(),
            sound_controller.clone(),
            alarm_bus.clone(),
            manager.watch_timezone_updates(),
            crate::clock_steps::watch_clock_steps(),
        )
        .await;

        let (_, last_price_change_24h_receiver) = watch::channel(0.0);
        let (mut led_controller, led_state_sender, led_state_receiver) = LedController::new(
            &state_service,
            manager.clone(),
            last_price_change_24h_receiver,
            led_enabled,
            alarm_bus.clone(),
        );

        let led_coordinator =
            crate::led_coordinator::spawn_led_coordinator(led_driver.command_sender.clone());

        tokio::spawn(run_led_state_task(
            led_state_receiver,
            led_coordinator.clone(),
        ));

        led_controller.init(led_driver.command_sender.clone(), led_coordinator.clone());
        led_controller.push_event(bmc_led::data::LedEvent::DeviceReady);

        let (screen_request, _) = tokio::sync::watch::channel(ScreenRequest::Wake);
        let screen_request_for_touch = screen_request.clone();
        let (touch_held_tx, touch_held) = tokio::sync::watch::channel(None);
        let button_manager = ButtonManager::new(
            buttons,
            manager.clone(),
            screen_request.clone(),
            compositor.clone(),
            hardware_capabilities,
        );

        let system_manager = SystemManager::init(
            config_handle.clone(),
            manager.watch_timezone_updates(),
            backlight_driver,
            sound_controller.clone(),
            led_state_sender,
            manager.clone(),
            screen_request,
            touch_held,
            alarm_ringing,
        )
        .await;

        // Subscribing right after init keeps the receiver ahead of the first
        // possible auto-off, which cannot fire before the inactivity timeout.
        tokio::spawn(run_screen_blank_reset_task(
            system_manager.subscribe_screen_blanked(),
            compositor.clone(),
        ));

        tokio::spawn(run_night_mode_cycling_task(
            system_manager.subscribe_night_mode(),
            compositor.clone(),
        ));

        tokio::spawn(relay_compositor_events(
            compositor.subscribe_events(),
            screen_request_for_touch,
            touch_held_tx,
        ));

        {
            let config_guard = config_handle.read().await;
            let localization_rx = config_guard.subscribe_localization_change();
            drop(config_guard);
            Coordinator::start_settings_listener(
                widget_coordinator.compositor(),
                localization_rx,
                system_manager.subscribe_night_mode(),
                manager.watch_timezone_updates(),
                alarm_backend.subscribe_next_alarm(),
            );
        }

        let (initial_widget_scene_map, scenes_rx) = {
            let config_guard = config_handle.read().await;
            (
                config_guard.widget_scene_map(),
                config_guard.subscribe_scenes_change(),
            )
        };

        let reply_tx = compositor.request_status_sender();
        let widget_store: Box<dyn crate::widget::store::WidgetStore> =
            if hardware_capabilities.boser_managed {
                Box::new(crate::widget::store::NoWidgetStore::new(reply_tx.clone()))
            } else {
                Box::new(crate::widget::store::UpgradeWidgetStore::new(
                    system_upgrade_service.clone(),
                    crate::web::SceneManagementService::new(
                        widget_registry.clone(),
                        config_handle.clone(),
                        secret_store.clone(),
                        widget_coordinator.clone(),
                        hardware_capabilities,
                        led_coordinator.clone(),
                        Arc::clone(&upload_store),
                    ),
                    crate::widget::install_confirm::InstallConfirm::new(
                        compositor.clone(),
                        compositor.install_confirm_receiver(),
                    ),
                    reply_tx.clone(),
                ))
            };
        crate::widget::action_handler::spawn_action_handler(
            crate::widget::action_handler::CompositorIo {
                action_rx: compositor.action_receiver(),
                settings_rx: compositor.settings_receiver(),
                active_scene_rx: compositor.active_scene_watch(),
                connected_widgets_rx: compositor.connected_widgets_watch(),
                status_tx: reply_tx,
                night_mode_active_rx: system_manager.subscribe_night_mode(),
                upgrade_state_rx: state_service.subscribe(),
            },
            sound_controller.clone(),
            led_coordinator.clone(),
            initial_widget_scene_map,
            scenes_rx,
            system_manager.clone(),
            manager.clone(),
            compositor.clone(),
            widget_store,
        );

        if let Some(alarms) = alarm_backend.controller() {
            crate::alarm_management::spawn_alarm_management(compositor.clone(), alarms);
        }

        {
            let scenes_rx = config_handle.read().await.subscribe_scenes_change();
            let accounts_rx = secret_store.read().await.subscribe_accounts_change();
            crate::widget::coordinator::start_credential_listener(
                widget_coordinator.clone(),
                config_handle.clone(),
                scenes_rx,
                accounts_rx,
                file_tokens_rx,
            );
        }

        {
            let config_guard = config_handle.read().await;
            let localization = config_guard.localization_config().clone();
            let timezone = manager.timezone();
            let night_mode_active = *system_manager.subscribe_night_mode().borrow();
            let next_alarm = alarm_backend.subscribe_next_alarm().borrow().clone();
            let scene_cycling = config_guard.scene_cycling();
            if let Err(err) = widget_coordinator
                .compositor()
                .set_scene_cycling_config(scene_cycling)
            {
                tracing::warn!(error = %err, "failed to configure scene cycling");
            }
            drop(config_guard);
            widget_coordinator
                .spawn_initial_widgets(
                    &config_handle,
                    &localization,
                    &timezone,
                    night_mode_active,
                    next_alarm,
                )
                .await;
        }

        crate::widget::coordinator::start_brightness_listener(
            compositor.clone(),
            config_handle.clone(),
            config_handle
                .read()
                .await
                .subscribe_brightness_settings_change(),
            system_manager.subscribe_night_mode(),
        );
        crate::widget::coordinator::start_volume_listener(
            compositor.clone(),
            config_handle.clone(),
            config_handle.read().await.subscribe_sound_settings_change(),
            system_manager.subscribe_night_mode(),
        );
        let (schedule_change_rx, localization_rx) = {
            let config = config_handle.read().await;
            (
                config.subscribe_night_mode_schedule_change(),
                config.subscribe_localization_change(),
            )
        };
        crate::widget::coordinator::start_night_mode_listener(
            compositor.clone(),
            system_manager.clone(),
            config_handle.clone(),
            schedule_change_rx,
            localization_rx,
        );
        crate::widget::coordinator::start_wifi_reconfig_listener(
            compositor.clone(),
            manager.clone(),
            manager
                .network_manager()
                .provisioning()
                .watch_setup_ap_active(),
        );

        let (boser_upgrade_observer, boser_timezone_observer, upgrade_route) =
            match boser_observation(
                hardware_capabilities.boser_managed,
                config.server_config.boser,
            ) {
                BoserObservation::Observe(address) => {
                    let stream_config = StreamConfig {
                        address,
                        token_path: config.boser_token_path.clone(),
                        timing: Timing::default(),
                    };
                    (
                        Some(boser::spawn_observer(
                            stream_config.clone(),
                            system_upgrade_service.run_status_service(),
                            state_service.clone(),
                        )),
                        Some(crate::timezone_boser::spawn_observer(
                            stream_config,
                            manager.clone(),
                        )),
                        boser::UpgradeRoute::Boser(boser::client::BoserUpgrade::new(
                            address,
                            system_upgrade_service.run_status_service(),
                        )),
                    )
                }
                BoserObservation::SelfManaged => (None, None, boser::UpgradeRoute::Local),
                BoserObservation::AddressMissing => {
                    warn!(
                        "no Boser address configured, Boser state stays unobserved \
                         and the upgrade RPCs answer unavailable"
                    );
                    (None, None, boser::UpgradeRoute::BoserUnavailable)
                }
            };

        Ok(Self {
            listener,
            manager,
            session_manager: session_manager.into(),
            config,
            system_upgrade_service,
            config_handle,
            secret_store,
            initial_setup,
            button_manager,
            led_controller,
            led_coordinator,
            widget_coordinator,
            widget_registry,
            widget_reload_task,
            file_token_poller,
            boser_upgrade_observer,
            boser_timezone_observer,
            system_manager,
            sound_controller,
            alarm_backend,
            hardware_capabilities,
            upgrade_route,
            upload_store,
            upload_collector,
            upload_gc_task,
        })
    }

    pub async fn run(self) -> Result<()> {
        let address = self.listener.local_addr()?;
        info!("Starting server on http://{}", address);

        self.into_server().run().await
    }

    fn into_server(self) -> AppServer<T, U, V> {
        let widget_shutdown_config = Arc::clone(&self.config_handle);
        let widget_coordinator = self.widget_coordinator.clone();
        let web_service = WebService::new(
            self.manager,
            self.session_manager,
            self.config.server_config,
            self.system_upgrade_service,
            self.config_handle,
            self.secret_store,
            self.initial_setup,
            self.led_controller,
            self.widget_registry,
            self.widget_coordinator,
            self.led_coordinator,
            self.system_manager,
            self.sound_controller,
            self.alarm_backend.controller(),
            self.hardware_capabilities,
            self.upgrade_route,
            Arc::clone(&self.upload_store),
            self.upload_collector,
        );

        AppServer {
            listener: self.listener,
            button_manager: self.button_manager,
            widget_reload_task: self.widget_reload_task,
            file_token_poller: self.file_token_poller,
            upload_gc_task: self.upload_gc_task,
            boser_upgrade_observer: self.boser_upgrade_observer,
            boser_timezone_observer: self.boser_timezone_observer,
            widget_shutdown_config,
            widget_coordinator,
            web_service,
            alarm_backend: self.alarm_backend,
        }
    }

    #[cfg(test)]
    fn into_quiet_server(self) -> AppServer<T, U, V> {
        let server = self.into_server();
        server.widget_reload_task.abort();
        server.file_token_poller.abort();
        server.upload_gc_task.abort();
        if let Some(observer) = &server.boser_upgrade_observer {
            observer.abort();
        }
        if let Some(observer) = &server.boser_timezone_observer {
            observer.abort();
        }
        server
    }

    /// Replaces the route startup chose, so a test can publish the display by hand.
    #[cfg(test)]
    pub(crate) fn with_upgrade_route(mut self, route: boser::UpgradeRoute) -> Self {
        self.upgrade_route = route;
        self
    }

    #[cfg(test)]
    pub(crate) fn build_grpc_router(self) -> axum::Router {
        self.into_quiet_server().web_service.build_grpc_router()
    }

    /// Everything startup keeps alive, without serving connections.
    #[cfg(test)]
    pub(crate) fn into_idle_server(self) -> impl Sized {
        self.into_quiet_server()
    }

    #[cfg(test)]
    pub(crate) fn subscribe_next_alarm(
        &self,
    ) -> watch::Receiver<Option<bmc_widget_protocol::NextAlarm>> {
        self.alarm_backend.subscribe_next_alarm()
    }

    pub fn port(&self) -> Result<u16> {
        Ok(self.listener.local_addr()?.port())
    }
}

#[derive(Debug)]
pub struct Configuration {
    pub address: SocketAddr,
    pub server_config: ServerConfig,
    pub boser_token_path: PathBuf,
    pub upgrade_image_path: PathBuf,
    pub config_path: PathBuf,
    pub default_brightness_pct: u8,
    pub default_night_mode_brightness_pct: u8,
    pub default_volume_pct: u8,
    pub default_night_mode_volume_pct: u8,
    pub sounds_dir: PathBuf,
    pub crontab_path: Option<PathBuf>,
    pub widgets_paths: Vec<PathBuf>,
    pub capture_widget_output: bool,
    pub nix_servers_config_path: PathBuf,
    pub nix_gc_config_path: PathBuf,
    pub nix_profile_dir: PathBuf,
    pub nix_upload_staging_dir: PathBuf,
    pub pending_install_path: PathBuf,
    pub uploads_dir: PathBuf,
    pub nix_hooks_dir: String,
    pub nix_hooks_override_path: Option<PathBuf>,
}

impl Configuration {
    const BOSER_TOKEN_PATH: &str = "/var/run/boser-api.token";
    const UPGRADE_IMAGE_PATH: &str = "/tmp/firmware.tar";
    const CONFIG_PATH: &str = "/etc/bmc/config.json";
    const DEFAULT_BRIGHTNESS_PCT: u8 = 60;
    const DEFAULT_NIGHT_MODE_BRIGHTNESS_PCT: u8 = 25;
    const DEFAULT_VOLUME_PCT: u8 = 60;
    const DEFAULT_NIGHT_MODE_VOLUME_PCT: u8 = 40;
    const SOUNDS_DIR: &str = match option_env!("BMC_SOUNDS_DIR") {
        Some(p) => p,
        None => "/usr/share/bmc/sounds/",
    };
    const CRONTAB_PATH: &str = "/etc/crontabs/root";
    const NIX_SERVERS_CONFIG_PATH: &str = "/etc/nix-upgrade/servers.json";
    const NIX_GC_CONFIG_PATH: &str = "/etc/nix-upgrade/gc.json";
    const NIX_PROFILE_DIR: &str = "/nix/var/nix/gcroots/profiles/bmc";
    const NIX_UPLOAD_STAGING_DIR: &str = "/nix/var/bmc/upload";
    // Handoff for a firmware-carried widget install: bmc writes it here, the
    // sysupgrade sequence consumes it via `bmc-nix-cli upgrade --install-from`
    // before the flash in the same boot, so it never crosses the reboot and its
    // tmpfs location is fine. See docs/devel/firmware-package-interlinking.md.
    const PENDING_INSTALL_PATH: &str = "/dev/shm/bmc-nix-pending-install.json";
    const NIX_HOOKS_DIR: &str = "hooks";
    const UPLOADS_DIR: &str = "/mnt/data/bmc/uploads";
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            address: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 80),
            server_config: ServerConfig::default(),
            boser_token_path: PathBuf::from(Self::BOSER_TOKEN_PATH),
            upgrade_image_path: PathBuf::from(Self::UPGRADE_IMAGE_PATH),
            config_path: Self::CONFIG_PATH.into(),
            default_brightness_pct: Self::DEFAULT_BRIGHTNESS_PCT,
            default_night_mode_brightness_pct: Self::DEFAULT_NIGHT_MODE_BRIGHTNESS_PCT,
            default_volume_pct: Self::DEFAULT_VOLUME_PCT,
            default_night_mode_volume_pct: Self::DEFAULT_NIGHT_MODE_VOLUME_PCT,
            sounds_dir: PathBuf::from(Self::SOUNDS_DIR),
            crontab_path: Some(Self::CRONTAB_PATH.into()),
            widgets_paths: vec![],
            capture_widget_output: false,
            nix_servers_config_path: PathBuf::from(Self::NIX_SERVERS_CONFIG_PATH),
            nix_gc_config_path: PathBuf::from(Self::NIX_GC_CONFIG_PATH),
            nix_profile_dir: PathBuf::from(Self::NIX_PROFILE_DIR),
            nix_upload_staging_dir: PathBuf::from(Self::NIX_UPLOAD_STAGING_DIR),
            pending_install_path: PathBuf::from(Self::PENDING_INSTALL_PATH),
            uploads_dir: PathBuf::from(Self::UPLOADS_DIR),
            nix_hooks_dir: Self::NIX_HOOKS_DIR.to_owned(),
            nix_hooks_override_path: None,
        }
    }
}

#[cfg(test)]
mod tests;
