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

pub(crate) mod boser;
mod periodic_gc;
pub(crate) mod stagger;
mod widget_pause;

use self::stagger::{MAINTENANCE_MIN_DELAY, MaintenanceStagger};
use crate::BmcManager;
use crate::compositor::{
    DownloadProgress, UpgradeGeneration, UpgradeKind, UpgradePhase, UpgradeRunSnapshot,
    UpgradeRunStatus,
};
use bmc_platform::HardwareCapabilities;
use bmc_scheduler::jobs::to_boxed;
use bmc_scheduler::scheduler::{JobConfig, Schedule, Task};
use bmc_scheduler::{Cron, JobScheduler};
pub(crate) use bmc_upgrade::arbitration::Disruption;
use bmc_upgrade::autoupgrade::{AutoUpgrade, AutoUpgradeConfig};
use bmc_upgrade::firmware::{FirmwareDownloadError, FirmwareIndex, UpgradeDetail};
use bmc_upgrade::offers::{UpgradeOffer, UpgradeOfferCache, UpgradePreparation, prepare};
use bmc_upgrade::packages::{
    EstimateMode, InstalledWidget, PackageBackend, PackageGcRequest, PackageProbe,
    PackageProbeError, WidgetInstallError,
};
pub(crate) use bmc_upgrade::packages::{PackagesPreview, SystemPackageChange};
use bmc_upgrade::upgrader::{
    DownloadState as UpgraderDownloadState, FirmwareUpgradeError, FirmwareUpgrader,
};
use bmc_upgrade_types::ExecutionId;
use futures::StreamExt;
use reqwest::Client;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch::{self, Receiver};
use tokio::sync::{Mutex, Notify};
use tokio::task;
use tracing::{debug, error, info, warn};

const AUTOUPGRADE_RETRY_INITIAL_DELAY: Duration = Duration::from_secs(30);
const AUTOUPGRADE_RETRY_MAX_ATTEMPTS: u32 = 5;
const AUTOUPGRADE_RETRY_DELAY_COEFF: u32 = 2;

/// Minimum spacing between forwarded intermediate download `Progress`
/// events; without it every written chunk becomes an event on the run
/// channel and the gRPC-web stream.
const UPDATE_PROGRESS_INTERVAL: Duration = Duration::from_millis(300);
/// Well above the 10 s each widget gets to exit; a stop that hangs on
/// a deactivation receipt or behind a restart then fails the run visibly
/// instead of holding the run gate until the BMC application restarts.
const WIDGET_PAUSE_TIMEOUT: Duration = Duration::from_mins(1);

/// No overall request timeout: it serves the long firmware image download,
/// which is instead guarded by a per-chunk idle timeout in the downloader.
/// The connect is still bounded so a dead host cannot wedge the run gate
/// before a single byte flows.
pub static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .build()
        .expect("BUG: static client builder failed")
});

fn derive_autoupgrade_cron(stagger: MaintenanceStagger) -> anyhow::Result<Cron> {
    let pattern = stagger.pattern(stagger::HourParity::Odd);
    Ok(<Cron as std::str::FromStr>::from_str(&pattern)?)
}

fn derive_autoupgrade_config(
    stagger: MaintenanceStagger,
    enabled: bool,
) -> anyhow::Result<AutoUpgradeConfig> {
    let cron = if enabled {
        Some(derive_autoupgrade_cron(stagger)?)
    } else {
        None
    };
    Ok(AutoUpgradeConfig { enabled, cron })
}

/// Widget lifecycle control around a system upgrade. Around a disruptive
/// firmware upgrade it stops all running widget processes before the image
/// download, freeing RAM (the image lands on tmpfs) and GPU resources, and
/// respawns them when the upgrade fails (the compositor keeps running
/// throughout so the display stays alive on a retried failure). After a
/// widget-package install it re-scans the widget registry so the
/// newly-installed widget is available without a restart.
#[async_trait::async_trait]
pub(crate) trait WidgetLifecycle: Send + Sync + std::fmt::Debug {
    async fn stop_all_widgets(&self);
    async fn restart_widgets(&self);
    /// Re-scan for widgets so a just-installed widget becomes available
    /// without a restart.
    async fn refresh_widgets(&self);
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UpgradeRunState {
    Phase(UpgradePhase),
    Progress {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    Finished,
    Failed(SystemUpgradeError),
}

type AvailableSystemUpgrade = UpgradeOffer<UpgradeDetail>;
type SystemOfferCache = UpgradeOfferCache<UpgradeDetail>;

fn store_unpacked_size_bytes(upgrade: &AvailableSystemUpgrade) -> Option<u64> {
    upgrade
        .package_preview()
        .and_then(|preview| preview.unpacked_size_bytes)
}

#[derive(Debug)]
pub(crate) struct CheckOutcome {
    pub firmware: Option<UpgradeDetail>,
    pub packages: Option<PackagesPreview>,
    pub upgrade_id: Option<String>,
    pub disruption: Disruption,
}

pub(crate) struct UpgradeRunStream {
    rx: UnboundedReceiver<UpgradeRunState>,
}

impl futures::Stream for UpgradeRunStream {
    type Item = UpgradeRunState;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

fn one_shot(state: UpgradeRunState) -> UpgradeRunStream {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = tx.send(state);
    UpgradeRunStream { rx }
}

async fn await_widget_pause(
    widget_pause: &mut widget_pause::Acknowledgement,
    generation: UpgradeGeneration,
) -> Result<(), SystemUpgradeError> {
    let paused = match tokio::time::timeout(
        WIDGET_PAUSE_TIMEOUT,
        widget_pause.wait_for(|paused| paused.is_some_and(|paused| paused >= generation)),
    )
    .await
    {
        Ok(Ok(paused)) => *paused,
        Ok(Err(_)) => {
            error!(
                ?generation,
                "BUG: the widget pause listener is gone; refusing to download firmware next to running widgets"
            );
            return Err(SystemUpgradeError::UpgradeFailed);
        }
        Err(_) => {
            error!(
                ?generation,
                timeout = ?WIDGET_PAUSE_TIMEOUT,
                "widgets did not stop in time; refusing to download firmware next to them"
            );
            return Err(SystemUpgradeError::UpgradeFailed);
        }
    };
    if paused != Some(generation) {
        error!(
            ?generation,
            ?paused,
            "BUG: another firmware run took over the widget pause; refusing to download beside it"
        );
        return Err(SystemUpgradeError::UpgradeFailed);
    }
    Ok(())
}

fn record_pending_install(
    install: &[String],
    path: &std::path::Path,
) -> Result<(), SystemUpgradeError> {
    let pending = bmc_nix::pending_install::PendingInstall {
        install: install.to_vec(),
    };
    bmc_nix::pending_install::write_pending_install(path, &pending).map_err(|err| {
        error!(error = %err, path = %path.display(), "Failed to record the pending widget install");
        SystemUpgradeError::PendingInstallWriteFailed(err.to_string())
    })
}

/// Best-effort removal of a pending-install handoff after a firmware run that
/// wrote one then failed to apply, so a later unrelated successful firmware
/// upgrade cannot consume it and install widgets nobody requested. A missing
/// file is the normal case when no install was pending, hence `debug`.
fn clear_pending_install(install: &[String], path: &std::path::Path) {
    if install.is_empty() {
        return;
    }
    if let Err(err) = std::fs::remove_file(path) {
        if err.kind() == std::io::ErrorKind::NotFound {
            debug!(path = %path.display(),
                "No pending-install handoff to clear after failed firmware upgrade");
        } else {
            warn!(error = %err, path = %path.display(),
                "Failed to clear pending-install handoff after failed firmware upgrade");
        }
    }
}

async fn apply_firmware_upgrade<U: BmcManager>(
    bmc_manager: &U,
    upgrade_image_path: &std::path::Path,
    tx: &tokio::sync::mpsc::UnboundedSender<UpgradeRunState>,
    state_service: &StateService,
    install: &[String],
    pending_install_path: &std::path::Path,
) -> bool {
    let (line_tx, line_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let adapter = ChannelUpgradeProgress::new(tx.clone(), state_service.clone());
    let reader = task::spawn(read_firmware_progress(line_rx, adapter));

    let result = bmc_manager
        .upgrade(true, upgrade_image_path, Some(line_tx))
        .await;
    let (applied, progress_counts) =
        finish_firmware_upgrade(result, reader, tx, install, pending_install_path).await;
    if let Some((output_lines, 0)) = progress_counts
        && output_lines > 0
    {
        warn!(
            output_lines,
            "Sysupgrade produced output but no structured progress events; upgrade progress is unavailable"
        );
    }
    applied
}

async fn read_firmware_progress(
    mut lines: UnboundedReceiver<String>,
    adapter: ChannelUpgradeProgress,
) -> (usize, usize) {
    let mut output_lines = 0_usize;
    let mut parsed_events = 0_usize;
    while let Some(line) = lines.recv().await {
        output_lines += 1;
        parsed_events += usize::from(bmc_nix::progress::feed_line(&line, &adapter));
    }
    (output_lines, parsed_events)
}

async fn finish_firmware_upgrade(
    result: Result<(), crate::UpgradeError>,
    reader: task::JoinHandle<(usize, usize)>,
    tx: &tokio::sync::mpsc::UnboundedSender<UpgradeRunState>,
    install: &[String],
    pending_install_path: &std::path::Path,
) -> (bool, Option<(usize, usize)>) {
    // `upgrade` consumed the only sender, so the reader drains the backlog
    // and exits; awaiting it keeps every `Package*` event
    // ahead of the terminal Phase/Failed event.
    let progress_counts = reader.await.ok();
    let applied = match result {
        Ok(()) => true,
        Err(err) => {
            error!(error = %err, "Firmware upgrade failed");
            // The only failure point after the handoff was written.
            clear_pending_install(install, pending_install_path);
            let failure = match err {
                crate::UpgradeError::InvalidImage => SystemUpgradeError::InvalidImage,
                crate::UpgradeError::Failed(_) => SystemUpgradeError::UpgradeFailed,
            };
            _ = tx.send(UpgradeRunState::Failed(failure));
            false
        }
    };
    (applied, progress_counts)
}

#[expect(clippy::cast_precision_loss)]
fn bytes_to_mb(bytes: u64) -> f32 {
    bytes as f32 / 1_000_000.0
}

fn led_event(state: &UpgradeRunState) -> Option<SystemUpgradeState> {
    match state {
        UpgradeRunState::Phase(
            UpgradePhase::FirmwareApplying | UpgradePhase::PackageActivating,
        ) => Some(SystemUpgradeState::UpgradeStarted),
        UpgradeRunState::Progress {
            downloaded_bytes,
            total_bytes,
        } => Some(SystemUpgradeState::DownloadProgress {
            downloaded_mb: bytes_to_mb(*downloaded_bytes),
            total_mb: total_bytes.map(bytes_to_mb),
        }),
        UpgradeRunState::Failed(_) => Some(SystemUpgradeState::Failed),
        UpgradeRunState::Finished => Some(SystemUpgradeState::Finished),
        UpgradeRunState::Phase(
            UpgradePhase::FirmwareDownloading
            | UpgradePhase::FirmwareVerifying
            | UpgradePhase::PackageRealizing
            | UpgradePhase::PackageVerifying
            | UpgradePhase::PackageBuilding,
        ) => None,
    }
}

#[derive(Debug)]
struct UpgradeRunProjector {
    generation: UpgradeGeneration,
    id: Option<ExecutionId>,
    kind: UpgradeKind,
    phase: Option<UpgradePhase>,
    progress: Option<DownloadProgress>,
}

impl UpgradeRunProjector {
    fn new(generation: UpgradeGeneration, id: Option<ExecutionId>, kind: UpgradeKind) -> Self {
        Self {
            generation,
            id,
            kind,
            phase: None,
            progress: None,
        }
    }

    fn initial_snapshot(&self) -> UpgradeRunSnapshot {
        self.running_snapshot()
    }

    fn project(&mut self, state: &UpgradeRunState) -> UpgradeRunSnapshot {
        match state {
            UpgradeRunState::Phase(phase) => {
                self.phase = Some(*phase);
                self.progress = None;
                self.running_snapshot()
            }
            UpgradeRunState::Progress {
                downloaded_bytes,
                total_bytes,
            } => {
                self.progress = Some(DownloadProgress {
                    downloaded_bytes: *downloaded_bytes,
                    total_bytes: *total_bytes,
                });
                self.running_snapshot()
            }
            UpgradeRunState::Finished => UpgradeRunSnapshot {
                generation: self.generation,
                id: self.id,
                state: UpgradeRunStatus::Succeeded { kind: self.kind },
            },
            UpgradeRunState::Failed(err) => UpgradeRunSnapshot {
                generation: self.generation,
                id: self.id,
                state: UpgradeRunStatus::Failed {
                    kind: self.kind,
                    reason: err.to_string(),
                },
            },
        }
    }

    fn running_snapshot(&self) -> UpgradeRunSnapshot {
        UpgradeRunSnapshot {
            generation: self.generation,
            id: self.id,
            state: UpgradeRunStatus::Running {
                kind: self.kind,
                phase: self.phase,
                progress: self.progress,
            },
        }
    }
}

fn forward_upgrade_events(
    state_service: StateService,
    run_status_service: RunStatusService,
    gate: tokio::sync::OwnedMutexGuard<()>,
    generation: UpgradeGeneration,
    id: Option<ExecutionId>,
    kind: UpgradeKind,
    mut run: UpgradeRunStream,
) -> UpgradeRunStream {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut projector = UpgradeRunProjector::new(generation, id, kind);
    let mut last = projector.initial_snapshot();
    run_status_service.publish(last.clone());
    task::spawn(async move {
        while let Some(state) = run.rx.recv().await {
            if let Some(event) = led_event(&state) {
                state_service.notify(event);
            }
            last = projector.project(&state);
            run_status_service.publish(last.clone());
            _ = tx.send(state);
        }
        // Ends the caller's stream with a clean OK trailer even while parked.
        drop(tx);
        match last.state {
            UpgradeRunStatus::Running {
                phase: Some(UpgradePhase::FirmwareApplying),
                ..
            }
            | UpgradeRunStatus::Rebooting { .. } => {
                // The reboot ends the run; nothing may start before it.
                std::future::pending::<()>().await;
            }
            UpgradeRunStatus::Running { .. } => {
                warn!(
                    ?generation,
                    "Upgrade run ended without an outcome; clearing its display"
                );
                run_status_service.clear();
                state_service.clear();
            }
            UpgradeRunStatus::Succeeded { .. } | UpgradeRunStatus::Failed { .. } => {}
        }
        // Released only after the run's last publish,
        // so it cannot overwrite the next run's snapshot.
        drop(gate);
    });
    UpgradeRunStream { rx }
}

/// Admits the first download progress event immediately and later ones only
/// after [`UPDATE_PROGRESS_INTERVAL`] since the last admitted one.
#[derive(Debug, Default)]
struct ProgressThrottle {
    last_admitted: Option<Instant>,
}

impl ProgressThrottle {
    fn admit(&mut self, now: Instant) -> bool {
        let admitted = self
            .last_admitted
            .is_none_or(|last| now.duration_since(last) >= UPDATE_PROGRESS_INTERVAL);
        if admitted {
            self.last_admitted = Some(now);
        }
        admitted
    }
}

struct ChannelUpgradeProgress {
    sender: tokio::sync::mpsc::UnboundedSender<UpgradeRunState>,
    state_service: StateService,
    throttle: std::sync::Mutex<ProgressThrottle>,
}

impl ChannelUpgradeProgress {
    fn new(
        sender: tokio::sync::mpsc::UnboundedSender<UpgradeRunState>,
        state_service: StateService,
    ) -> Self {
        Self {
            sender,
            state_service,
            throttle: std::sync::Mutex::new(ProgressThrottle::default()),
        }
    }
}

impl bmc_nix::upgrade::UpgradeProgress for ChannelUpgradeProgress {
    fn on_phase(&self, phase: bmc_nix::upgrade::UpgradePhase) {
        let phase = match phase {
            bmc_nix::upgrade::UpgradePhase::Realizing => UpgradePhase::PackageRealizing,
            bmc_nix::upgrade::UpgradePhase::Verifying => UpgradePhase::PackageVerifying,
            bmc_nix::upgrade::UpgradePhase::Building => UpgradePhase::PackageBuilding,
            bmc_nix::upgrade::UpgradePhase::Activating => UpgradePhase::PackageActivating,
            bmc_nix::upgrade::UpgradePhase::Cleaning
            | bmc_nix::upgrade::UpgradePhase::CollectingGarbage(_) => return,
        };
        _ = self.sender.send(UpgradeRunState::Phase(phase));
    }

    fn on_realization_started(&self, _total_paths: usize) {}

    fn on_realization_finished(&self) {
        self.state_service
            .notify(SystemUpgradeState::DownloadFinished {
                hash: None,
                total_mb: None,
            });
    }

    fn on_download_status(&self, snapshot: &bmc_nix::store::progress::DownloadSnapshot) {
        if !self
            .throttle
            .lock()
            .expect("BUG: progress throttle mutex poisoned")
            .admit(Instant::now())
        {
            return;
        }
        _ = self.sender.send(UpgradeRunState::Progress {
            downloaded_bytes: snapshot.downloaded_bytes,
            total_bytes: snapshot.total_bytes,
        });
    }

    fn on_gc_deleted(&self, _deleted_paths: usize) {}

    fn on_gc_finished(&self, _deleted_paths: usize, _freed_bytes: Option<u64>) {}
}

struct ClaimedUpgrade {
    gate: tokio::sync::OwnedMutexGuard<()>,
    id: ExecutionId,
    upgrade: AvailableSystemUpgrade,
}

async fn claim_upgrade(
    run_gate: &Arc<Mutex<()>>,
    system_upgrades: &Mutex<SystemOfferCache>,
    upgrade_id: &str,
) -> Result<ClaimedUpgrade, UpgradeRunStream> {
    let Ok(gate) = Arc::clone(run_gate).try_lock_owned() else {
        warn!("Upgrade already in progress");
        return Err(one_shot(UpgradeRunState::Failed(
            SystemUpgradeError::UpgradeInProgress,
        )));
    };

    let claimed = match upgrade_id.parse::<ExecutionId>() {
        Ok(id) => system_upgrades
            .lock()
            .await
            .claim(id)
            .map(|upgrade| (id, upgrade)),
        Err(_) => None,
    };
    let Some((id, upgrade)) = claimed else {
        warn!(upgrade_id, "Upgrade id is unknown or already consumed");
        return Err(one_shot(UpgradeRunState::Failed(
            SystemUpgradeError::UpgradeExpired,
        )));
    };

    Ok(ClaimedUpgrade { gate, id, upgrade })
}

async fn automatic_gc_preflight(
    gate: tokio::sync::OwnedMutexGuard<()>,
    package_backend: &Arc<dyn PackageBackend>,
    unpacked_size_bytes: Option<u64>,
) -> Result<tokio::sync::OwnedMutexGuard<()>, UpgradeRunStream> {
    // Unconditional: an upgrade needs the space whether or not a periodic
    // collection ran recently, so the periodic job's schedule and its
    // configured opt-out play no part here. Best-effort: a failed collection
    // is not what decides the upgrade — the free-space check is.
    let request = PackageGcRequest {
        on_busy: bmc_nix::gc::OnBusy::Wait,
        sweep: bmc_nix::gc::Sweep::Always,
    };
    match package_backend.gc(request).await {
        Ok(outcome) => debug!(
            ?outcome,
            "Garbage collection before automatic upgrade finished"
        ),
        Err(err) => {
            warn!(error = %err, "Garbage collection before automatic upgrade failed; continuing");
        }
    }

    store_space_preflight(gate, package_backend, unpacked_size_bytes)
}

/// Fail only on a certain "will not fit". Either side missing — the probe
/// estimate timed out, or free space cannot be measured — leaves nothing
/// to compare, and the realization itself fails loudly when space runs out.
fn store_space_preflight(
    gate: tokio::sync::OwnedMutexGuard<()>,
    package_backend: &Arc<dyn PackageBackend>,
    unpacked_size_bytes: Option<u64>,
) -> Result<tokio::sync::OwnedMutexGuard<()>, UpgradeRunStream> {
    let Some(unpacked_bytes) = unpacked_size_bytes else {
        return Ok(gate);
    };
    let free_bytes = match package_backend.store_free_bytes() {
        Ok(free_bytes) => free_bytes,
        Err(err) => {
            warn!(error = %err, "Cannot measure free store space; continuing");
            return Ok(gate);
        }
    };

    let required_bytes = bmc_nix::store::required_with_headroom(unpacked_bytes);
    if free_bytes < required_bytes {
        error!(
            free_bytes,
            required_bytes, unpacked_bytes, "Not enough store space for the upgrade"
        );
        return Err(one_shot(UpgradeRunState::Failed(
            SystemUpgradeError::NotEnoughSpace,
        )));
    }
    Ok(gate)
}

fn spawn_packages_run(
    package_backend: Arc<dyn PackageBackend>,
    widget_lifecycle: Arc<dyn WidgetLifecycle>,
    merged: bmc_nix::types::MergedIndex,
    install: Vec<String>,
    download_size_bytes: Option<u64>,
    state_service: StateService,
) -> UpgradeRunStream {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    task::spawn(async move {
        state_service.notify(SystemUpgradeState::DownloadStarted {
            total_mb: download_size_bytes.map(bytes_to_mb),
        });
        let adapter: Arc<dyn bmc_nix::upgrade::UpgradeProgress> =
            Arc::new(ChannelUpgradeProgress::new(tx.clone(), state_service));
        match package_backend.apply(merged, install, adapter).await {
            Ok(()) => {
                info!("Package upgrade finished");
                // Re-scan so a just-installed widget is available without a
                // restart; the install already wrote it into the widgets path.
                // Whether each requested widget actually became placeable is the
                // FE's concern via GetAvailableWidgets — the install itself stuck.
                widget_lifecycle.refresh_widgets().await;
                _ = tx.send(UpgradeRunState::Finished);
            }
            Err(err) => {
                error!(
                    error = &err as &dyn std::error::Error,
                    "Package upgrade failed"
                );
                let failure = match err {
                    bmc_upgrade::packages::ApplyError::Install(install_error) => {
                        match install_error {
                            bmc_nix::upgrade::InstallError::NotEnoughSpace { .. } => {
                                SystemUpgradeError::NotEnoughSpace
                            }
                            other @ (bmc_nix::upgrade::InstallError::Lock(_)
                            | bmc_nix::upgrade::InstallError::ReadManifest(_)
                            | bmc_nix::upgrade::InstallError::StorePaths(_)
                            | bmc_nix::upgrade::InstallError::BuildProfile(_)
                            | bmc_nix::upgrade::InstallError::Activation(_)
                            | bmc_nix::upgrade::InstallError::Plan(_)
                            | bmc_nix::upgrade::InstallError::ResolveCurrent(_)
                            | bmc_nix::upgrade::InstallError::MalformedCurrent {
                                ..
                            }
                            | bmc_nix::upgrade::InstallError::StageNext(_)) => {
                                SystemUpgradeError::PackageUpgradeFailed(other.to_string())
                            }
                        }
                    }
                    bmc_upgrade::packages::ApplyError::Resolve(resolve_error) => {
                        SystemUpgradeError::PackageUpgradeFailed(resolve_error.to_string())
                    }
                    bmc_upgrade::packages::ApplyError::Failed(message) => {
                        SystemUpgradeError::PackageUpgradeFailed(message)
                    }
                    busy @ bmc_upgrade::packages::ApplyError::ProfileBusy => {
                        SystemUpgradeError::PackageUpgradeFailed(busy.to_string())
                    }
                };
                _ = tx.send(UpgradeRunState::Failed(failure));
            }
        }
    });
    UpgradeRunStream { rx }
}

#[derive(Clone, Debug)]
pub(crate) struct StateService {
    sender: Arc<watch::Sender<Option<SystemUpgradeState>>>,
}
impl StateService {
    pub(crate) fn new() -> Self {
        let (sender, _) = watch::channel(None);

        Self {
            sender: Arc::new(sender),
        }
    }

    pub(crate) fn notify(&self, value: SystemUpgradeState) {
        let value = Some(value);

        self.sender.send_if_modified(|current| {
            if *current != value {
                *current = value;
                return true;
            }
            false
        });
    }

    pub(crate) fn clear(&self) {
        self.sender
            .send_if_modified(|current| current.take().is_some());
    }

    pub(crate) fn subscribe(&self) -> Receiver<Option<SystemUpgradeState>> {
        self.sender.subscribe()
    }
}

pub(crate) type RunStatusEvents = UnboundedReceiver<Option<UpgradeRunSnapshot>>;

/// How a Boser execution ended that was never on display while it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnseenOutcome {
    pub(crate) id: ExecutionId,
    pub(crate) result: Result<(), String>,
}

/// Everything published about upgrade runs from the moment of subscribing on.
#[derive(Debug)]
pub(crate) struct RunUpdates {
    pub(crate) display: Receiver<Option<UpgradeRunSnapshot>>,
    pub(crate) unseen_outcomes: Receiver<Option<UnseenOutcome>>,
}

#[derive(Clone, Debug)]
pub(crate) struct RunStatusService {
    sender: Arc<watch::Sender<Option<UpgradeRunSnapshot>>>,
    /// Every change of the watch, in order:
    /// the widget pause must not miss a `FirmwareApplying` or `Failed`
    /// that the next value overwrites.
    events: tokio::sync::mpsc::UnboundedSender<Option<UpgradeRunSnapshot>>,
    unclaimed_events: Arc<std::sync::Mutex<Option<RunStatusEvents>>>,
    /// Kept off the display channel: nothing showed these runs,
    /// so their outcome must not raise an overlay either.
    unseen_outcomes: Arc<watch::Sender<Option<UnseenOutcome>>>,
    generation: Arc<AtomicUsize>,
}

impl RunStatusService {
    pub(crate) fn new() -> Self {
        let (sender, _) = watch::channel(None);
        let (events, unclaimed_events) = tokio::sync::mpsc::unbounded_channel();
        let (unseen_outcomes, _) = watch::channel(None);

        Self {
            sender: Arc::new(sender),
            events,
            unclaimed_events: Arc::new(std::sync::Mutex::new(Some(unclaimed_events))),
            unseen_outcomes: Arc::new(unseen_outcomes),
            generation: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn take_events(&self) -> Option<RunStatusEvents> {
        self.unclaimed_events
            .lock()
            .expect("BUG: the run status event slot is only ever taken, never poisoned")
            .take()
    }

    pub(crate) fn next_generation(&self) -> UpgradeGeneration {
        let value = self.generation.fetch_add(1, Ordering::Relaxed);
        UpgradeGeneration::new(value)
    }

    // Sent inside `send_if_modified`, under the watch's write lock,
    // so concurrent producers enqueue in the order they changed it.
    pub(crate) fn publish(&self, snapshot: UpgradeRunSnapshot) {
        let snapshot = Some(snapshot);
        self.sender.send_if_modified(|current| {
            if *current == snapshot {
                return false;
            }
            _ = self.events.send(snapshot.clone());
            *current = snapshot;
            true
        });
    }

    pub(crate) fn clear(&self) {
        self.sender.send_if_modified(|current| {
            if current.take().is_none() {
                return false;
            }
            _ = self.events.send(None);
            true
        });
    }

    fn subscribe(&self) -> Receiver<Option<UpgradeRunSnapshot>> {
        self.sender.subscribe()
    }

    pub(crate) fn publish_unseen_outcome(&self, outcome: UnseenOutcome) {
        self.unseen_outcomes.send_if_modified(|current| {
            if current.as_ref() == Some(&outcome) {
                return false;
            }
            *current = Some(outcome);
            true
        });
    }

    pub(crate) fn subscribe_run_updates(&self) -> RunUpdates {
        RunUpdates {
            display: self.sender.subscribe(),
            unseen_outcomes: self.unseen_outcomes.subscribe(),
        }
    }

    fn publish_post_reboot_success(&self, kind: UpgradeKind) {
        let generation = self.next_generation();
        // The only durable record of this transient startup decision.
        info!(?kind, ?generation, "publishing upgrade success overlay");
        self.publish(UpgradeRunSnapshot {
            generation,
            id: None,
            state: UpgradeRunStatus::Succeeded { kind },
        });
    }
}

#[derive(Debug)]
pub(crate) struct SystemUpgradeService<T: FirmwareIndex, U: BmcManager> {
    state_service: StateService,
    run_status_service: RunStatusService,
    firmware_upgrader: Arc<FirmwareUpgrader<T>>,
    bmc_manager: Arc<U>,
    scheduler: JobScheduler,
    stagger: MaintenanceStagger,
    started: tokio::time::Instant,
    hardware_capabilities: HardwareCapabilities,
    autoupgrade: Arc<AutoUpgrade>,
    autoupgrade_enabled: Arc<AtomicBool>,
    run_gate: Arc<Mutex<()>>,
    system_upgrades: Arc<Mutex<SystemOfferCache>>,
    package_backend: Arc<dyn PackageBackend>,
    widget_lifecycle: Arc<dyn WidgetLifecycle>,
    widget_pause: widget_pause::Acknowledgement,
    pending_install_path: PathBuf,
}

impl<T, U> Clone for SystemUpgradeService<T, U>
where
    T: FirmwareIndex,
    U: BmcManager,
{
    fn clone(&self) -> Self {
        Self {
            state_service: self.state_service.clone(),
            run_status_service: self.run_status_service.clone(),
            firmware_upgrader: self.firmware_upgrader.clone(),
            bmc_manager: self.bmc_manager.clone(),
            scheduler: self.scheduler.clone(),
            stagger: self.stagger,
            started: self.started,
            hardware_capabilities: self.hardware_capabilities,
            autoupgrade: self.autoupgrade.clone(),
            autoupgrade_enabled: Arc::clone(&self.autoupgrade_enabled),
            run_gate: self.run_gate.clone(),
            system_upgrades: self.system_upgrades.clone(),
            package_backend: self.package_backend.clone(),
            widget_lifecycle: self.widget_lifecycle.clone(),
            widget_pause: self.widget_pause.clone(),
            pending_install_path: self.pending_install_path.clone(),
        }
    }
}

impl<T: FirmwareIndex, U: BmcManager> SystemUpgradeService<T, U> {
    #[expect(clippy::too_many_arguments)]
    pub(crate) fn new(
        firmware_index: T,
        upgrade_image_path: &PathBuf,
        bmc_manager: Arc<U>,
        state_service: StateService,
        scheduler: JobScheduler,
        started: tokio::time::Instant,
        hardware_capabilities: HardwareCapabilities,
        package_backend: Arc<dyn PackageBackend>,
        widget_lifecycle: Arc<dyn WidgetLifecycle>,
        pending_install_path: PathBuf,
    ) -> Self {
        let autoupgrade = AutoUpgrade::new(Notify::new(), started, MAINTENANCE_MIN_DELAY);
        let firmware_upgrader = FirmwareUpgrader::new(
            firmware_index,
            upgrade_image_path.to_owned(),
            CLIENT.clone(),
        );
        // The timezone is read here and again when the scheduler evaluates the cron;
        // a change between those reads can cost at most one occurrence.
        let now = chrono::Utc::now().with_timezone(&scheduler.timezone());
        let stagger = stagger::MaintenanceStagger::draw(&now, &mut rand::rng());
        let run_status_service = RunStatusService::new();
        let widget_pause = widget_pause::spawn(
            run_status_service
                .take_events()
                .expect("BUG: a new run status service still holds its events"),
            Arc::clone(&widget_lifecycle),
        );
        Self {
            state_service,
            run_status_service,
            firmware_upgrader: Arc::new(firmware_upgrader),
            bmc_manager,
            scheduler,
            stagger,
            started,
            hardware_capabilities,
            autoupgrade: Arc::new(autoupgrade),
            autoupgrade_enabled: Arc::new(AtomicBool::new(false)),
            run_gate: Arc::new(Mutex::new(())),
            system_upgrades: Arc::new(Mutex::new(SystemOfferCache::default())),
            package_backend,
            widget_lifecycle,
            widget_pause,
            pending_install_path,
        }
    }

    pub(crate) async fn check_for_upgrade(
        &self,
        install: Vec<String>,
    ) -> Result<CheckOutcome, SystemUpgradeError> {
        let _gate = self.run_gate.try_lock().map_err(|_| {
            warn!("Upgrade already in progress");
            SystemUpgradeError::UpgradeInProgress
        })?;

        let mut offers = self.system_upgrades.lock().await;
        let prepared = self.prepare_upgrade(install).await?;
        let outcome = offers.cache(prepared);
        Ok(CheckOutcome {
            firmware: outcome.firmware,
            packages: outcome.packages,
            upgrade_id: outcome.upgrade_id.map(|id| id.to_string()),
            disruption: outcome.disruption,
        })
    }

    async fn prepare_upgrade(
        &self,
        install: Vec<String>,
    ) -> Result<UpgradePreparation<UpgradeDetail>, SystemUpgradeError> {
        let firmware = self.probe_firmware().await?;
        let target_firmware = firmware
            .as_ref()
            .map(|detail| detail.latest_release.version.clone());
        prepare(install.clone(), firmware, async move {
            match self
                .package_backend
                .probe(target_firmware.as_deref(), EstimateMode::Estimate, &install)
                .await
            {
                PackageProbe::Available(offer) => Ok(Some(offer)),
                PackageProbe::UpToDate => Ok(None),
                PackageProbe::Failed(error) => Err(SystemUpgradeError::PackageCheckFailed(error)),
            }
        })
        .await
    }

    pub(crate) async fn list_installable_widgets(
        &self,
    ) -> Result<Vec<crate::installable_widgets::InstallableWidget>, SystemUpgradeError> {
        let firmware = self.probe_firmware().await?;
        self.package_backend
            .list_installable_packages(
                firmware
                    .as_ref()
                    .map(|detail| detail.latest_release.version.as_str()),
            )
            .await
            .map(crate::installable_widgets::from_packages)
            .map_err(SystemUpgradeError::PackageCheckFailed)
    }

    /// Every widget the catalogue offers, each with whether it is installed.
    pub(crate) async fn list_catalogue_widgets(
        &self,
    ) -> Result<Vec<(crate::installable_widgets::InstallableWidget, bool)>, SystemUpgradeError>
    {
        let firmware = self.probe_firmware().await?;
        self.catalogue_widgets(
            firmware
                .as_ref()
                .map(|detail| detail.latest_release.version.as_str()),
        )
        .await
    }

    /// Every widget the running firmware's index offers: the one an install resolves against.
    pub(crate) async fn list_running_catalogue_widgets(
        &self,
    ) -> Result<Vec<(crate::installable_widgets::InstallableWidget, bool)>, SystemUpgradeError>
    {
        self.catalogue_widgets(None).await
    }

    async fn catalogue_widgets(
        &self,
        firmware: Option<&str>,
    ) -> Result<Vec<(crate::installable_widgets::InstallableWidget, bool)>, SystemUpgradeError>
    {
        let packages = self
            .package_backend
            .list_catalogue_packages(firmware)
            .await
            .map_err(SystemUpgradeError::PackageCheckFailed)?;
        Ok(packages
            .into_iter()
            .filter_map(|catalogue| {
                crate::installable_widgets::from_packages(vec![catalogue.package])
                    .pop()
                    .map(|widget| (widget, catalogue.installed))
            })
            .collect())
    }

    /// Adds a catalogue package built for the running firmware,
    /// leaving every installed package as it is.
    pub(crate) async fn install_catalogue_widget(
        &self,
        package: String,
    ) -> Result<(), CatalogueChangeError> {
        let backend = Arc::clone(&self.package_backend);
        self.change_catalogue_widget(async move {
            match backend
                .install_packages(None, std::slice::from_ref(&package))
                .await
            {
                Ok(()) => {
                    info!(package, "Catalogue widget installed");
                    Ok(())
                }
                Err(bmc_upgrade::packages::ApplyError::Resolve(error)) => {
                    warn!(%error, package, "The running firmware's index lacks the package");
                    Err(CatalogueChangeError::NotForThisFirmware)
                }
                Err(bmc_upgrade::packages::ApplyError::ProfileBusy) => {
                    warn!(package, "Another writer kept the profile locked");
                    Err(CatalogueChangeError::Busy)
                }
                Err(error) => {
                    error!(
                        error = &error as &dyn std::error::Error,
                        package, "Catalogue widget install failed"
                    );
                    Err(CatalogueChangeError::Failed)
                }
            }
        })
        .await
    }

    /// Names of the installed widget packages a user may remove.
    pub(crate) async fn removable_widget_packages(
        &self,
    ) -> Result<Vec<String>, CatalogueChangeError> {
        self.package_backend
            .removable_widget_packages()
            .await
            .map_err(|error| {
                error!(%error, "Cannot list the removable widget packages");
                CatalogueChangeError::Failed
            })
    }

    /// Removes an installed widget package from the profile once `before` succeeds,
    /// both under the run gate, so a refused or failed `before` leaves the package installed
    /// and a busy gate runs neither. Settings and credentials stay.
    pub(crate) async fn uninstall_widget_package(
        &self,
        package: String,
        before: impl Future<Output = Result<(), CatalogueChangeError>> + Send + 'static,
    ) -> Result<(), CatalogueChangeError> {
        let service = self.clone();
        self.change_catalogue_widget(async move {
            if !service
                .removable_widget_packages()
                .await?
                .contains(&package)
            {
                return Err(CatalogueChangeError::NotInstalled);
            }
            before.await?;
            match service
                .package_backend
                .remove_packages(std::slice::from_ref(&package))
                .await
            {
                Ok(()) => {
                    info!(package, "Widget package removed");
                    Ok(())
                }
                Err(error) => {
                    error!(
                        error = &error as &dyn std::error::Error,
                        package, "Widget package removal failed"
                    );
                    Err(CatalogueChangeError::Failed)
                }
            }
        })
        .await
    }

    /// Runs `change` under the run gate, like any other upgrade,
    /// and makes the widget registry match the profile once it succeeds.
    async fn change_catalogue_widget(
        &self,
        change: impl Future<Output = Result<(), CatalogueChangeError>> + Send + 'static,
    ) -> Result<(), CatalogueChangeError> {
        let Ok(gate) = Arc::clone(&self.run_gate).try_lock_owned() else {
            return Err(CatalogueChangeError::Busy);
        };
        let lifecycle = Arc::clone(&self.widget_lifecycle);
        // A task of its own, so a panic in the change still releases the gate and answers.
        task::spawn(async move {
            let _gate = gate;
            change.await?;
            lifecycle.refresh_widgets().await;
            Ok(())
        })
        .await
        .unwrap_or_else(|join| {
            error!(error = %join, "Catalogue widget change task died");
            Err(CatalogueChangeError::Failed)
        })
    }

    /// Installs an uploaded widget package while holding the run gate,
    /// so it never interleaves with a system upgrade.
    /// An upload that asks the user takes the gate only once allowed,
    /// so a prompt nobody answers holds off no upgrade.
    /// It reports no progress; the response carries the outcome.
    pub(crate) async fn install_widget_package(
        &self,
        mut upload: bmc_upgrade::widget_package::WidgetUpload,
    ) -> Result<InstalledWidget, WidgetInstallError> {
        let held = Arc::new(StdMutex::new(None));
        match upload.confirm.take() {
            None => {
                let gate = Arc::clone(&self.run_gate)
                    .try_lock_owned()
                    .map_err(|_| WidgetInstallError::ProfileBusy)?;
                *held.lock().expect("BUG: run gate slot poisoned") = Some(gate);
            }
            Some(confirm) => {
                // Nobody is asked about an install that would only find the gate held.
                if self.run_gate.try_lock().is_err() {
                    return Err(WidgetInstallError::ProfileBusy);
                }
                let run_gate = Arc::clone(&self.run_gate);
                let slot = Arc::clone(&held);
                upload.confirm = Some(Box::new(move |preview| {
                    Box::pin(async move {
                        confirm(preview).await?;
                        let gate = run_gate
                            .try_lock_owned()
                            .map_err(|_| WidgetInstallError::ProfileBusy)?;
                        *slot.lock().expect("BUG: run gate slot poisoned") = Some(gate);
                        Ok(())
                    })
                }));
            }
        }
        // The request future dies with the client's connection; a half-done
        // activation must not die with it, so the install runs detached.
        let service = self.clone();
        task::spawn(async move {
            let _gate = held;
            service.run_widget_install(upload).await
        })
        .await
        .unwrap_or_else(|join| {
            error!(error = %join, "Widget package install task died");
            Err(WidgetInstallError::Failed(join.to_string()))
        })
    }

    async fn run_widget_install(
        &self,
        upload: bmc_upgrade::widget_package::WidgetUpload,
    ) -> Result<InstalledWidget, WidgetInstallError> {
        let installed = self
            .package_backend
            .install_widget_package(upload)
            .await
            .inspect_err(|err| match err {
                // The uploader's doing, answered to them; not a device fault.
                WidgetInstallError::Rejected(_)
                | WidgetInstallError::Downgrade { .. }
                | WidgetInstallError::FolderTaken { .. }
                | WidgetInstallError::UidTaken { .. }
                | WidgetInstallError::AlreadyInstalled { .. } => {
                    warn!(error = %err, "Widget package refused");
                }
                WidgetInstallError::NotConfirmed => {
                    info!("Widget package install not allowed on the device");
                }
                WidgetInstallError::UploadStalled => {
                    warn!(error = %err, "Widget package upload stalled");
                }
                WidgetInstallError::UploadAborted => {
                    warn!(error = %err, "Widget package upload aborted by the client");
                }
                WidgetInstallError::ProfileBusy => {
                    warn!(error = %err, "Widget package install found the profile busy");
                }
                WidgetInstallError::ReadProfile(_)
                | WidgetInstallError::Staging(_)
                | WidgetInstallError::Store(_)
                | WidgetInstallError::Install(_)
                | WidgetInstallError::Failed(_) => {
                    error!(error = %err, "Widget package install failed");
                }
            })?;
        self.widget_lifecycle.refresh_widgets().await;
        Ok(installed)
    }

    pub(crate) async fn start_upgrade(&self, upgrade_id: String) -> UpgradeRunStream {
        let ClaimedUpgrade { gate, id, upgrade } =
            match claim_upgrade(&self.run_gate, &self.system_upgrades, &upgrade_id).await {
                Ok(claimed) => claimed,
                Err(stream) => return stream,
            };
        let gate = match store_space_preflight(
            gate,
            &self.package_backend,
            store_unpacked_size_bytes(&upgrade),
        ) {
            Ok(gate) => gate,
            Err(stream) => return stream,
        };
        self.dispatch_claimed_upgrade(gate, Some(id), upgrade)
    }

    fn dispatch_claimed_upgrade(
        &self,
        gate: tokio::sync::OwnedMutexGuard<()>,
        id: Option<ExecutionId>,
        upgrade: AvailableSystemUpgrade,
    ) -> UpgradeRunStream {
        assert!(
            !self.hardware_capabilities.boser_managed,
            "BUG: a local upgrade run next to Boser's would flap the widget pause between their generations"
        );
        let generation = self.run_status_service.next_generation();
        let (kind, run) = match upgrade {
            AvailableSystemUpgrade::Firmware {
                firmware: detail,
                install,
                ..
            } => (
                UpgradeKind::Firmware,
                self.spawn_firmware_run(generation, detail, install),
            ),
            AvailableSystemUpgrade::Packages { packages, install } => {
                let download_size_bytes = packages.preview.download_size_bytes;
                (
                    UpgradeKind::Packages,
                    spawn_packages_run(
                        Arc::clone(&self.package_backend),
                        Arc::clone(&self.widget_lifecycle),
                        packages.index,
                        install,
                        download_size_bytes,
                        self.state_service.clone(),
                    ),
                )
            }
        };
        forward_upgrade_events(
            self.state_service.clone(),
            self.run_status_service.clone(),
            gate,
            generation,
            id,
            kind,
            run,
        )
    }

    pub(crate) fn subscribe_run_status(&self) -> Receiver<Option<UpgradeRunSnapshot>> {
        self.run_status_service.subscribe()
    }

    pub(crate) fn run_status_service(&self) -> RunStatusService {
        self.run_status_service.clone()
    }

    pub(crate) fn publish_post_reboot_success(&self, kind: UpgradeKind) {
        self.run_status_service.publish_post_reboot_success(kind);
    }

    async fn start_automatic_upgrade(
        &self,
    ) -> Result<Option<UpgradeRunStream>, SystemUpgradeError> {
        let gate = Arc::clone(&self.run_gate)
            .try_lock_owned()
            .map_err(|_| SystemUpgradeError::UpgradeInProgress)?;
        let Some(upgrade) = self.prepare_upgrade(Vec::new()).await?.upgrade else {
            return Ok(None);
        };
        self.system_upgrades.lock().await.invalidate();
        let gate = match automatic_gc_preflight(
            gate,
            &self.package_backend,
            store_unpacked_size_bytes(&upgrade),
        )
        .await
        {
            Ok(gate) => gate,
            Err(stream) => return Ok(Some(stream)),
        };
        Ok(Some(self.dispatch_claimed_upgrade(gate, None, upgrade)))
    }

    fn spawn_firmware_run(
        &self,
        generation: UpgradeGeneration,
        detail: UpgradeDetail,
        install: Vec<String>,
    ) -> UpgradeRunStream {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let firmware_upgrader = Arc::clone(&self.firmware_upgrader);
        let bmc_manager = Arc::clone(&self.bmc_manager);
        let mut widget_pause = self.widget_pause.clone();
        let state_service = self.state_service.clone();
        let pending_install_path = self.pending_install_path.clone();
        task::spawn(async move {
            let release = &detail.latest_release;
            let total_bytes = release.file_size as u64;

            // The image lands on tmpfs, so widgets must be gone before it grows.
            if let Err(err) = await_widget_pause(&mut widget_pause, generation).await {
                _ = tx.send(UpgradeRunState::Failed(err));
                return;
            }
            _ = tx.send(UpgradeRunState::Phase(UpgradePhase::FirmwareDownloading));
            state_service.notify(SystemUpgradeState::DownloadStarted {
                total_mb: Some(bytes_to_mb(total_bytes)),
            });
            let handoff_accepted = async {
                let mut download_rx = firmware_upgrader.download_firmware(
                    release.url.clone(),
                    release.hash.clone(),
                    total_bytes,
                );
                let mut download_finished = false;
                let mut throttle = ProgressThrottle::default();
                while let Some(event) = download_rx.recv().await {
                    match event {
                        UpgraderDownloadState::Progress { downloaded_mb, .. } => {
                            if !throttle.admit(Instant::now()) {
                                continue;
                            }
                            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                            let downloaded_bytes = (f64::from(downloaded_mb) * 1_000_000.0) as u64;
                            _ = tx.send(UpgradeRunState::Progress {
                                downloaded_bytes,
                                total_bytes: Some(total_bytes),
                            });
                        }
                        UpgraderDownloadState::Finished { hash } => {
                            state_service.notify(SystemUpgradeState::DownloadFinished {
                                hash: Some(hash),
                                total_mb: Some(bytes_to_mb(total_bytes)),
                            });
                            download_finished = true;
                        }
                        UpgraderDownloadState::Failed(err) => {
                            error!(error = %err, "Firmware download failed");
                            _ = tx.send(UpgradeRunState::Failed(err.into()));
                            return false;
                        }
                    }
                }
                if !download_finished {
                    error!("Firmware download ended without completing");
                    _ = tx.send(UpgradeRunState::Failed(
                        SystemUpgradeError::FailedToDownload(
                            "download ended unexpectedly".to_owned(),
                        ),
                    ));
                    return false;
                }

                _ = tx.send(UpgradeRunState::Phase(UpgradePhase::FirmwareVerifying));
                if let Err(err) = firmware_upgrader.verify_firmware(&release.hash).await {
                    warn!(error = %err, "Failed to verify downloaded firmware");
                    _ = tx.send(UpgradeRunState::Failed(err.into()));
                    return false;
                }

                // Verification must precede the handoff,
                // so a failed download cannot leave stale state.
                // The upgrade attempt consumes a successful write;
                // a write failure aborts before sysupgrade starts.
                if !install.is_empty()
                    && let Err(err) = record_pending_install(&install, &pending_install_path)
                {
                    _ = tx.send(UpgradeRunState::Failed(err));
                    return false;
                }

                apply_firmware_upgrade(
                    bmc_manager.as_ref(),
                    firmware_upgrader.upgrade_image_path(),
                    &tx,
                    &state_service,
                    &install,
                    &pending_install_path,
                )
                .await
            }
            .await;
            if handoff_accepted {
                info!("Firmware upgrade handoff accepted");
                _ = tx.send(UpgradeRunState::Phase(UpgradePhase::FirmwareApplying));
            }
        });
        UpgradeRunStream { rx }
    }

    async fn probe_firmware(&self) -> Result<Option<UpgradeDetail>, SystemUpgradeError> {
        let platform = self.bmc_manager.platform();
        let Some(version) = self.bmc_manager.version().await else {
            error!("Failed to detect current firmware version");
            return Err(SystemUpgradeError::FailedToDetectCurrentVersion);
        };

        info!(platform = %platform, version = %version.full, "Checking for firmware upgrade");

        let Some(release_info) = self.firmware_upgrader
            .check_for_upgrade(platform, version.full)
            .await
            .inspect_err(|err| error!(error = %err, platform = %platform, "Failed to check for firmware upgrade"))
            .map_err(SystemUpgradeError::UnableToCheckForUpgrade)?
        else {
            info!("No firmware upgrade available");
            return Ok(None);
        };

        info!(
            hash = %release_info.latest_release.hash,
            version = %release_info.latest_release.version,
            file_size = release_info.latest_release.file_size,
            "Firmware upgrade available"
        );

        Ok(Some(release_info))
    }

    pub async fn autoupgrade_init(&self, enabled: bool) {
        if let Err(err) = self.apply_autoupgrade(enabled).await {
            error!(?err, "Failed to reschedule autoupgrade");
        }
        if self.hardware_capabilities.boser_managed {
            info!("Skipping local automatic-upgrade scheduling because Boser manages maintenance");
            return;
        }

        let self_clone = self.clone();
        let notifier = self.autoupgrade.notifier.clone();

        tokio::task::spawn(async move {
            loop {
                notifier.notified().await;
                match self_clone.autoupgrade_trigger().await {
                    Ok(()) => {}
                    Err(err) if err.is_retriable() => {
                        warn!(error = %err, "Auto-upgrade failed with retriable error, starting backoff retries");
                        Self::retry_autoupgrade_with_backoff(&self_clone).await;
                    }
                    Err(err) => {
                        error!(error = %err, "Auto-upgrade failed with non-retriable error");
                    }
                }
            }
        });
    }

    pub(crate) async fn gc_init(&self, gc_config_path: PathBuf) {
        if self.hardware_capabilities.boser_managed {
            info!("Skipping local Nix garbage collection because Boser manages maintenance");
            return;
        }
        let gc = Arc::new(periodic_gc::PeriodicGc::new(
            self.started,
            Arc::clone(&self.run_gate),
            Arc::clone(&self.package_backend),
            gc_config_path,
        ));
        if let Err(err) = gc.schedule(&self.scheduler, self.stagger).await {
            error!(error = %err, "Failed to schedule periodic garbage collection");
        }
    }

    async fn retry_autoupgrade_with_backoff(service: &Self) {
        let mut delay = AUTOUPGRADE_RETRY_INITIAL_DELAY;

        for attempt in 1..=AUTOUPGRADE_RETRY_MAX_ATTEMPTS {
            info!(
                attempt,
                delay_secs = delay.as_secs(),
                "Scheduling auto-upgrade retry"
            );

            tokio::time::sleep(delay).await;

            match service.autoupgrade_trigger().await {
                Ok(()) => {
                    info!(attempt, "Auto-upgrade retry succeeded");
                    return;
                }
                Err(err) if err.is_retriable() => {
                    warn!(attempt, error = %err, "Auto-upgrade retry failed, will retry");
                }
                Err(err) => {
                    error!(attempt, error = %err, "Auto-upgrade retry failed with non-retriable error, stopping retries");
                    return;
                }
            }

            delay *= AUTOUPGRADE_RETRY_DELAY_COEFF;
        }

        warn!("Auto-upgrade retries exhausted, will wait for next scheduled trigger");
    }

    async fn autoupgrade_trigger(&self) -> Result<(), SystemUpgradeError> {
        if !self.autoupgrade_enabled.load(Ordering::SeqCst) {
            debug!("Ignoring automatic upgrade trigger while disabled");
            return Ok(());
        }

        debug!("Auto-upgrade triggered");
        let Some(mut run) = self.start_automatic_upgrade().await? else {
            debug!("No upgrade available");
            return Ok(());
        };

        info!("Auto-upgrade started");
        while let Some(state) = run.next().await {
            match state {
                UpgradeRunState::Phase(phase) => debug!(?phase, "Auto-upgrade phase"),
                UpgradeRunState::Progress {
                    downloaded_bytes,
                    total_bytes,
                } => debug!(downloaded_bytes, total_bytes, "Auto-upgrade progress"),
                UpgradeRunState::Finished => info!("Auto-upgrade finished"),
                UpgradeRunState::Failed(err) => {
                    error!(error = %err, "Auto-upgrade run failed");
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    pub fn create_autoupgrade_config(&self, enabled: bool) -> anyhow::Result<AutoUpgradeConfig> {
        derive_autoupgrade_config(self.stagger, enabled)
    }

    pub async fn apply_autoupgrade(&self, enabled: bool) -> anyhow::Result<()> {
        let enabled = enabled && !self.hardware_capabilities.boser_managed;
        // Flip the run-side gate before touching the scheduler: a tick firing
        // between this store and the cancellation below already sees the new
        // state instead of racing it.
        self.autoupgrade_enabled.store(enabled, Ordering::SeqCst);
        self.scheduler
            .cancel_jobs(AutoUpgrade::AUTOUPGRADE_SOURCE_NAME.to_owned())
            .await;

        if !enabled {
            return Ok(());
        }

        let cron = match derive_autoupgrade_cron(self.stagger) {
            Ok(cron) => cron,
            Err(err) => {
                self.autoupgrade_enabled.store(false, Ordering::SeqCst);
                return Err(err);
            }
        };
        let pattern = self.stagger.pattern(stagger::HourParity::Odd);
        info!(pattern, "Scheduling automatic upgrade checks");
        let schedule = Schedule::Cron(cron);
        let task = Task::Async(to_boxed(self.autoupgrade.task.clone()));
        let job_config = JobConfig::new(AutoUpgrade::AUTOUPGRADE_SOURCE_NAME);

        if let Err(err) = self.scheduler.schedule(schedule, task, job_config).await {
            self.autoupgrade_enabled.store(false, Ordering::SeqCst);
            return Err(err);
        }

        Ok(())
    }

    /// Queue an enabled automatic check through the runtime trigger loop,
    /// bypassing the scheduled task's boot floor.
    pub(crate) fn autoupgrade_check_now(&self) {
        if !self.hardware_capabilities.boser_managed {
            self.autoupgrade.notifier.notify_one();
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SystemUpgradeState {
    DownloadStarted {
        total_mb: Option<f32>,
    },
    DownloadProgress {
        downloaded_mb: f32,
        total_mb: Option<f32>,
    },
    DownloadFinished {
        hash: Option<String>,
        total_mb: Option<f32>,
    },
    UpgradeStarted,
    Finished,
    Failed,
}

impl SystemUpgradeState {
    /// Whether a device restart must be declined in this state. Only the
    /// transient states block: an active download would be wasted and an
    /// active upgrade (flashing) is genuinely dangerous. `DownloadFinished`,
    /// `Finished`, and `Failed` are resting states that persist indefinitely,
    /// and rebooting outside an active operation is safe.
    pub(crate) fn blocks_restart(&self) -> bool {
        match self {
            SystemUpgradeState::DownloadStarted { .. }
            | SystemUpgradeState::DownloadProgress { .. }
            | SystemUpgradeState::UpgradeStarted => true,
            SystemUpgradeState::DownloadFinished { .. }
            | SystemUpgradeState::Finished
            | SystemUpgradeState::Failed => false,
        }
    }
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CatalogueChangeError {
    #[error("another upgrade or install holds the profile")]
    Busy,
    #[error("only the index for a newer firmware carries the package")]
    NotForThisFirmware,
    #[error("the change failed")]
    Failed,
    #[error("the package is not an installed widget a user may remove")]
    NotInstalled,
}

#[derive(Debug, Error, Clone, PartialEq)]
pub(crate) enum SystemUpgradeError {
    #[error("Failed to detect current version")]
    FailedToDetectCurrentVersion,
    #[error("Firmware image checksum mismatch. Expected {expected}, downloaded {actual}")]
    DownloadedImageHashMismatch { expected: String, actual: String },
    #[error("Failed to verify downloaded firmware")]
    VerifyFailed,
    #[error("Not enough space on disk to perform upgrade")]
    NotEnoughSpace,
    #[error("System upgrade is in progress")]
    UpgradeInProgress,
    #[error("Failed to download firmware, {0}")]
    FailedToDownload(String),
    #[error("Checking upgrade failed, {0}")]
    UnableToCheckForUpgrade(#[from] FirmwareDownloadError),
    #[error("Upgrade failed")]
    UpgradeFailed,
    #[error("Invalid firmware image")]
    InvalidImage,
    #[error("Upgrade id is unknown or already consumed")]
    UpgradeExpired,
    #[error("Package upgrade failed: {0}")]
    PackageUpgradeFailed(String),
    #[error("Failed to record the pending widget install: {0}")]
    PendingInstallWriteFailed(String),
    #[error("Cannot check for upgrade: {0}.")]
    PackageCheckFailed(PackageProbeError),
}

impl From<FirmwareUpgradeError> for SystemUpgradeError {
    fn from(err: FirmwareUpgradeError) -> Self {
        match err {
            FirmwareUpgradeError::DownloadedImageHashMismatch { expected, actual } => {
                Self::DownloadedImageHashMismatch { expected, actual }
            }
            FirmwareUpgradeError::VerifyFailed => Self::VerifyFailed,
            FirmwareUpgradeError::NotEnoughSpace(_) => Self::NotEnoughSpace,
            FirmwareUpgradeError::FailedToDownload(msg) => Self::FailedToDownload(msg),
            FirmwareUpgradeError::CheckFailed(err) => Self::UnableToCheckForUpgrade(err),
        }
    }
}

impl SystemUpgradeError {
    fn is_retriable(&self) -> bool {
        if let Self::PackageCheckFailed(err) = self {
            return err.is_transient();
        }
        matches!(
            self,
            Self::UnableToCheckForUpgrade(
                FirmwareDownloadError::IndexDownloadFailed
                    | FirmwareDownloadError::FetchUpgradeDetails
            ) | Self::UpgradeInProgress
                | Self::UpgradeExpired
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod forwarding;
    mod run_status;
    use bmc_upgrade::packages::EstimateMode;
    use bmc_upgrade::packages::{PackageGcError, PackageGcOutcome};
    use chrono::TimeZone as _;
    use futures::StreamExt;
    use rand::SeedableRng as _;

    fn seeded_stagger() -> MaintenanceStagger {
        let now = chrono::Utc
            .with_ymd_and_hms(2026, 8, 10, 11, 20, 30)
            .single()
            .expect("BUG: constructed an invalid timestamp");
        let mut rng = rand::rngs::StdRng::seed_from_u64(634);
        MaintenanceStagger::draw(&now, &mut rng)
    }

    #[test]
    fn disabled_autoupgrade_config_has_no_rollback_cron() {
        let config = derive_autoupgrade_config(seeded_stagger(), false)
            .expect("BUG: disabled config derivation failed");

        assert_eq!(
            config,
            AutoUpgradeConfig {
                enabled: false,
                cron: None,
            }
        );
    }

    #[test]
    fn enabled_autoupgrade_config_uses_the_staggers_odd_hour_pattern() {
        let stagger = seeded_stagger();
        let expected =
            <Cron as std::str::FromStr>::from_str(&stagger.pattern(stagger::HourParity::Odd))
                .expect("BUG: the stagger produced an invalid cron");

        let config = derive_autoupgrade_config(stagger, true)
            .expect("BUG: enabled config derivation failed");

        assert_eq!(
            config,
            AutoUpgradeConfig {
                enabled: true,
                cron: Some(expected),
            }
        );
    }

    fn test_upgrade_detail() -> UpgradeDetail {
        UpgradeDetail {
            latest_release: bmc_upgrade::firmware::UpgradeMetadata::new(
                "hash".to_owned(),
                "1.0.0".to_owned(),
                chrono::NaiveDate::default(),
                "description".to_owned(),
                "http://x".to_owned(),
                1,
            ),
            previous_releases: Vec::new(),
        }
    }

    async fn firmware_offer(offers: &Mutex<SystemOfferCache>) -> ExecutionId {
        firmware_offer_of(offers, test_upgrade_detail()).await
    }

    async fn firmware_offer_of(
        offers: &Mutex<SystemOfferCache>,
        detail: UpgradeDetail,
    ) -> ExecutionId {
        let prepared = prepare(Vec::new(), Some(detail), async {
            Ok::<_, ()>(None::<bmc_upgrade::offers::PackageOffer>)
        })
        .await
        .expect("BUG: fixture check succeeds");
        offers
            .lock()
            .await
            .cache(prepared)
            .upgrade_id
            .expect("BUG: firmware creates an offer")
    }

    #[tokio::test]
    async fn start_upgrade_unknown_id_expires_and_frees_gate() {
        let run_gate = Arc::new(Mutex::new(()));
        let offers = Mutex::new(SystemOfferCache::default());
        for id in ["not-an-id", &ExecutionId::new().to_string()] {
            let Err(mut stream) = claim_upgrade(&run_gate, &offers, id).await else {
                panic!("BUG: unknown offer must not start");
            };
            assert!(matches!(
                stream.next().await,
                Some(UpgradeRunState::Failed(SystemUpgradeError::UpgradeExpired))
            ));
            assert!(run_gate.try_lock().is_ok());
        }
    }

    #[tokio::test]
    async fn busy_does_not_consume_the_offer() {
        let run_gate = Arc::new(Mutex::new(()));
        let offers = Mutex::new(SystemOfferCache::default());
        let id = firmware_offer(&offers).await;
        let guard = run_gate.try_lock().expect("BUG: fresh gate");
        let Err(mut stream) = claim_upgrade(&run_gate, &offers, &id.to_string()).await else {
            panic!("BUG: busy gate must reject start");
        };
        assert!(matches!(
            stream.next().await,
            Some(UpgradeRunState::Failed(
                SystemUpgradeError::UpgradeInProgress
            ))
        ));
        drop(guard);
        assert!(
            claim_upgrade(&run_gate, &offers, &id.to_string())
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn consumed_offer_expires_and_is_retriable() {
        let run_gate = Arc::new(Mutex::new(()));
        let offers = Mutex::new(SystemOfferCache::default());
        let id = firmware_offer(&offers).await;
        let Ok(ClaimedUpgrade { gate: guard, .. }) =
            claim_upgrade(&run_gate, &offers, &id.to_string()).await
        else {
            panic!("BUG: fresh offer must start");
        };
        drop(guard);
        let Err(mut stream) = claim_upgrade(&run_gate, &offers, &id.to_string()).await else {
            panic!("BUG: consumed offer must not start");
        };
        let Some(UpgradeRunState::Failed(error)) = stream.next().await else {
            panic!("BUG: expired offer must report failure");
        };
        assert!(matches!(error, SystemUpgradeError::UpgradeExpired));
        assert!(error.is_retriable());
    }

    fn empty_merged_index() -> bmc_nix::types::MergedIndex {
        bmc_nix::types::MergedIndex {
            packages: Vec::new(),
            by_name: std::collections::BTreeMap::new(),
        }
    }

    #[derive(Debug)]
    struct StubBackend;

    #[async_trait::async_trait]
    impl PackageBackend for StubBackend {
        async fn install_widget_package(
            &self,
            _upload: bmc_upgrade::widget_package::WidgetUpload,
        ) -> Result<bmc_upgrade::packages::InstalledWidget, bmc_upgrade::packages::WidgetInstallError>
        {
            unreachable!("BUG: StubBackend does not install widget packages")
        }

        async fn gc(&self, _request: PackageGcRequest) -> Result<PackageGcOutcome, PackageGcError> {
            Ok(PackageGcOutcome::Collected)
        }

        async fn probe(
            &self,
            _firmware: Option<&str>,
            _estimate: EstimateMode,
            _install: &[String],
        ) -> PackageProbe {
            PackageProbe::UpToDate
        }

        async fn apply(
            &self,
            _merged: bmc_nix::types::MergedIndex,
            _install: Vec<String>,
            _progress: Arc<dyn bmc_nix::upgrade::UpgradeProgress>,
        ) -> Result<(), bmc_upgrade::packages::ApplyError> {
            Ok(())
        }

        async fn list_installable_packages(
            &self,
            _firmware: Option<&str>,
        ) -> Result<
            Vec<bmc_upgrade::packages::InstallablePackage>,
            bmc_upgrade::packages::PackageProbeError,
        > {
            Ok(Vec::new())
        }

        fn store_free_bytes(&self) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
    }

    /// Which apply failure the backend reports.
    #[derive(Clone, Copy, Debug)]
    enum ApplyFailure {
        Generic,
        StoreFull,
    }

    #[derive(Debug)]
    struct FailingBackend(ApplyFailure);

    #[async_trait::async_trait]
    impl PackageBackend for FailingBackend {
        async fn install_widget_package(
            &self,
            _upload: bmc_upgrade::widget_package::WidgetUpload,
        ) -> Result<bmc_upgrade::packages::InstalledWidget, bmc_upgrade::packages::WidgetInstallError>
        {
            unreachable!("BUG: FailingBackend does not install widget packages")
        }

        async fn gc(&self, _request: PackageGcRequest) -> Result<PackageGcOutcome, PackageGcError> {
            Ok(PackageGcOutcome::Collected)
        }

        async fn probe(
            &self,
            _firmware: Option<&str>,
            _estimate: EstimateMode,
            _install: &[String],
        ) -> PackageProbe {
            PackageProbe::UpToDate
        }

        async fn apply(
            &self,
            _merged: bmc_nix::types::MergedIndex,
            _install: Vec<String>,
            _progress: Arc<dyn bmc_nix::upgrade::UpgradeProgress>,
        ) -> Result<(), bmc_upgrade::packages::ApplyError> {
            Err(match self.0 {
                ApplyFailure::Generic => {
                    bmc_upgrade::packages::ApplyError::Failed("boom".to_owned())
                }
                ApplyFailure::StoreFull => bmc_upgrade::packages::ApplyError::Install(
                    bmc_nix::upgrade::InstallError::NotEnoughSpace {
                        free_bytes: 11,
                        required_bytes: 22,
                        unpacked_bytes: 17,
                    },
                ),
            })
        }

        async fn list_installable_packages(
            &self,
            _firmware: Option<&str>,
        ) -> Result<
            Vec<bmc_upgrade::packages::InstallablePackage>,
            bmc_upgrade::packages::PackageProbeError,
        > {
            Ok(Vec::new())
        }

        fn store_free_bytes(&self) -> std::io::Result<u64> {
            Ok(u64::MAX)
        }
    }

    #[derive(Debug, Default)]
    struct RecordingLifecycle {
        refreshed: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl WidgetLifecycle for RecordingLifecycle {
        async fn stop_all_widgets(&self) {}
        async fn restart_widgets(&self) {}
        async fn refresh_widgets(&self) {
            self.refreshed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn firmware_progress_counts_output_and_events() {
        let realizing = r#"@bmc {"type":"phase","phase":"realizing"}"#;
        let verifying = r#"@bmc {"type":"phase","phase":"verifying"}"#;
        for (lines, expected_counts, expected_events) in [
            (vec![], (0, 0), 0),
            (vec!["realizing packages", "verifying packages"], (2, 0), 0),
            (vec!["@bmc {broken json}"], (1, 0), 0),
            (vec![realizing, verifying], (2, 2), 2),
            (
                vec![
                    "starting",
                    realizing,
                    "@bmc {broken json}",
                    verifying,
                    "done",
                ],
                (5, 2),
                2,
            ),
        ] {
            let (line_tx, line_rx) = tokio::sync::mpsc::unbounded_channel();
            for line in &lines {
                line_tx
                    .send((*line).to_owned())
                    .expect("BUG: reader is open");
            }
            drop(line_tx);
            let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
            let adapter = ChannelUpgradeProgress::new(event_tx, StateService::new());

            let counts = read_firmware_progress(line_rx, adapter).await;
            assert_eq!(
                counts, expected_counts,
                "output and parsed-event counts must drive the missing-progress diagnostic: {lines:?}"
            );
            let mut events = 0;
            while event_rx.try_recv().is_ok() {
                events += 1;
            }
            assert_eq!(
                events, expected_events,
                "all valid progress events must still be forwarded: {lines:?}"
            );
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum BackendEvent {
        ForcedGc,
        Apply,
    }

    #[derive(Debug)]
    struct RecordingGcBackend {
        gc_results:
            std::sync::Mutex<std::collections::VecDeque<Result<PackageGcOutcome, PackageGcError>>>,
        requests: std::sync::Mutex<Vec<PackageGcRequest>>,
        events: std::sync::Mutex<Vec<BackendEvent>>,
        /// `None` fails `store_free_bytes`, simulating an unmeasurable filesystem.
        free_bytes: Option<u64>,
    }

    impl RecordingGcBackend {
        fn new(
            results: impl IntoIterator<Item = Result<PackageGcOutcome, PackageGcError>>,
        ) -> Self {
            Self::with_free_bytes(results, Some(u64::MAX))
        }

        fn with_free_bytes(
            results: impl IntoIterator<Item = Result<PackageGcOutcome, PackageGcError>>,
            free_bytes: Option<u64>,
        ) -> Self {
            Self {
                gc_results: std::sync::Mutex::new(results.into_iter().collect()),
                requests: std::sync::Mutex::new(Vec::new()),
                events: std::sync::Mutex::new(Vec::new()),
                free_bytes,
            }
        }
    }

    #[async_trait::async_trait]
    impl PackageBackend for RecordingGcBackend {
        async fn install_widget_package(
            &self,
            _upload: bmc_upgrade::widget_package::WidgetUpload,
        ) -> Result<bmc_upgrade::packages::InstalledWidget, bmc_upgrade::packages::WidgetInstallError>
        {
            unreachable!("BUG: RecordingGcBackend does not install widget packages")
        }

        async fn gc(&self, request: PackageGcRequest) -> Result<PackageGcOutcome, PackageGcError> {
            self.requests
                .lock()
                .expect("BUG: recording backend requests mutex poisoned")
                .push(request);
            // What "forced" now means: sweep regardless.
            if request.sweep == bmc_nix::gc::Sweep::Always {
                self.events
                    .lock()
                    .expect("BUG: recording backend events mutex poisoned")
                    .push(BackendEvent::ForcedGc);
            }
            self.gc_results
                .lock()
                .expect("BUG: recording backend results mutex poisoned")
                .pop_front()
                .unwrap_or(Ok(PackageGcOutcome::Collected))
        }

        async fn probe(
            &self,
            _firmware: Option<&str>,
            _estimate: EstimateMode,
            _install: &[String],
        ) -> PackageProbe {
            PackageProbe::UpToDate
        }

        async fn apply(
            &self,
            _merged: bmc_nix::types::MergedIndex,
            _install: Vec<String>,
            _progress: Arc<dyn bmc_nix::upgrade::UpgradeProgress>,
        ) -> Result<(), bmc_upgrade::packages::ApplyError> {
            self.events
                .lock()
                .expect("BUG: recording backend events mutex poisoned")
                .push(BackendEvent::Apply);
            Ok(())
        }

        async fn list_installable_packages(
            &self,
            _firmware: Option<&str>,
        ) -> Result<
            Vec<bmc_upgrade::packages::InstallablePackage>,
            bmc_upgrade::packages::PackageProbeError,
        > {
            Ok(Vec::new())
        }

        fn store_free_bytes(&self) -> std::io::Result<u64> {
            self.free_bytes
                .ok_or_else(|| std::io::Error::other("scripted statvfs failure"))
        }
    }

    #[tokio::test]
    async fn automatic_upgrade_forces_gc_before_package_dispatch() {
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::new([]));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;
        let Ok(_gate) = automatic_gc_preflight(gate, &backend_dyn, Some(1_000)).await else {
            panic!("BUG: successful forced GC must preserve the gate");
        };

        let run = spawn_packages_run(
            backend_dyn,
            Arc::new(RecordingLifecycle::default()),
            empty_merged_index(),
            Vec::new(),
            None,
            StateService::new(),
        );
        assert!(matches!(drain(run).await, Some(UpgradeRunState::Finished)));
        assert_eq!(
            *backend
                .events
                .lock()
                .expect("BUG: recording backend events mutex poisoned"),
            [BackendEvent::ForcedGc, BackendEvent::Apply]
        );
    }

    #[tokio::test]
    async fn automatic_gc_failure_still_dispatches_when_space_suffices() {
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::new([Err(PackageGcError::Operational(
            "store failure".to_owned(),
        ))]));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        assert!(
            automatic_gc_preflight(gate, &backend_dyn, Some(1_000))
                .await
                .is_ok(),
            "the free-space check decides the upgrade, not the collection result"
        );
    }

    #[tokio::test]
    async fn insufficient_space_fails_the_upgrade_and_releases_the_gate() {
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::with_free_bytes([], Some(1_000)));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        let Err(mut run) = automatic_gc_preflight(gate, &backend_dyn, Some(10_000)).await else {
            panic!("BUG: an estimate exceeding free space must stop dispatch");
        };
        assert!(matches!(
            run.next().await,
            Some(UpgradeRunState::Failed(SystemUpgradeError::NotEnoughSpace))
        ));
        assert!(
            run_gate.try_lock().is_ok(),
            "a failed space check must release the run gate"
        );
        assert!(
            backend
                .events
                .lock()
                .expect("BUG: recording backend events mutex poisoned")
                .iter()
                .all(|event| *event != BackendEvent::Apply)
        );
    }

    #[tokio::test]
    async fn space_check_requires_headroom_beyond_the_estimate() {
        let run_gate = Arc::new(Mutex::new(()));
        let backend = Arc::new(RecordingGcBackend::with_free_bytes([], Some(1_000_000)));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        assert!(
            automatic_gc_preflight(gate, &backend_dyn, Some(950_000))
                .await
                .is_err(),
            "an estimate that fits only without headroom must fail"
        );

        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: the failed check released the gate");
        assert!(
            automatic_gc_preflight(gate, &backend_dyn, Some(900_000))
                .await
                .is_ok(),
            "an estimate that fits with headroom must pass"
        );
    }

    #[tokio::test]
    async fn missing_estimate_skips_the_space_check() {
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::with_free_bytes([], Some(0)));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        assert!(
            automatic_gc_preflight(gate, &backend_dyn, None)
                .await
                .is_ok(),
            "no estimate leaves nothing to compare; the realization fails loudly instead"
        );
    }

    #[tokio::test]
    async fn unmeasurable_free_space_does_not_block_the_upgrade() {
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::with_free_bytes([], None));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        assert!(
            automatic_gc_preflight(gate, &backend_dyn, Some(10_000))
                .await
                .is_ok(),
            "a statvfs failure is not a certain \"will not fit\""
        );
    }

    #[tokio::test]
    async fn manual_space_preflight_aborts_without_collecting() {
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::with_free_bytes([], Some(1_000)));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        let Err(mut run) = store_space_preflight(gate, &backend_dyn, Some(10_000)) else {
            panic!("BUG: an estimate exceeding free space must stop dispatch");
        };
        assert!(matches!(
            run.next().await,
            Some(UpgradeRunState::Failed(SystemUpgradeError::NotEnoughSpace))
        ));
        assert!(
            run_gate.try_lock().is_ok(),
            "a failed space check must release the run gate"
        );
        assert!(
            backend
                .requests
                .lock()
                .expect("BUG: recording backend requests mutex poisoned")
                .is_empty(),
            "the manual preflight never collects"
        );
    }

    #[tokio::test]
    async fn firmware_package_preview_drives_store_preflight() {
        let upgrade = AvailableSystemUpgrade::Firmware {
            firmware: test_upgrade_detail(),
            package_preview: Some(PackagesPreview {
                changes: Vec::new(),
                download_size_bytes: None,
                unpacked_size_bytes: Some(10_000),
                bmc_version: None,
                bmc_changelog: None,
            }),
            install: Vec::new(),
        };
        let run_gate = Arc::new(Mutex::new(()));
        let gate = Arc::clone(&run_gate)
            .try_lock_owned()
            .expect("BUG: fresh gate is lockable");
        let backend = Arc::new(RecordingGcBackend::with_free_bytes([], Some(1_000)));
        let backend_dyn = Arc::clone(&backend) as Arc<dyn PackageBackend>;

        let Err(mut run) =
            store_space_preflight(gate, &backend_dyn, store_unpacked_size_bytes(&upgrade))
        else {
            panic!("BUG: firmware package estimates must be checked before dispatch");
        };
        assert!(matches!(
            run.next().await,
            Some(UpgradeRunState::Failed(SystemUpgradeError::NotEnoughSpace))
        ));

        let firmware_only = AvailableSystemUpgrade::Firmware {
            firmware: test_upgrade_detail(),
            package_preview: None,
            install: Vec::new(),
        };
        assert_eq!(store_unpacked_size_bytes(&firmware_only), None);
    }

    #[tokio::test]
    async fn manual_upgrade_does_not_run_forced_gc() {
        let backend = Arc::new(RecordingGcBackend::new([]));

        let run = spawn_packages_run(
            Arc::clone(&backend) as Arc<dyn PackageBackend>,
            Arc::new(RecordingLifecycle::default()),
            empty_merged_index(),
            Vec::new(),
            None,
            StateService::new(),
        );
        assert!(matches!(drain(run).await, Some(UpgradeRunState::Finished)));
        assert_eq!(
            *backend
                .events
                .lock()
                .expect("BUG: recording backend events mutex poisoned"),
            [BackendEvent::Apply]
        );
    }

    async fn drain(mut run: UpgradeRunStream) -> Option<UpgradeRunState> {
        let mut last = None;
        while let Some(state) = run.next().await {
            last = Some(state);
        }
        last
    }

    #[tokio::test]
    async fn successful_packages_run_refreshes_widgets_once() {
        let lifecycle = Arc::new(RecordingLifecycle::default());

        let run = spawn_packages_run(
            Arc::new(StubBackend),
            Arc::clone(&lifecycle) as Arc<dyn WidgetLifecycle>,
            empty_merged_index(),
            vec!["widget-flip-clock".to_owned()],
            None,
            StateService::new(),
        );

        assert!(matches!(drain(run).await, Some(UpgradeRunState::Finished)));
        // A completed install must re-scan exactly once so the newly-installed
        // widget becomes available without a restart.
        assert_eq!(
            lifecycle
                .refreshed
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }

    #[derive(Debug)]
    struct GatedLifecycle {
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl WidgetLifecycle for GatedLifecycle {
        async fn stop_all_widgets(&self) {}
        async fn restart_widgets(&self) {}
        async fn refresh_widgets(&self) {
            self.entered.notify_one();
            self.release.notified().await;
        }
    }

    #[tokio::test]
    async fn packages_run_refreshes_widgets_before_finishing() {
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let lifecycle = Arc::new(GatedLifecycle {
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        });

        let mut run = spawn_packages_run(
            Arc::new(StubBackend),
            Arc::clone(&lifecycle) as Arc<dyn WidgetLifecycle>,
            empty_merged_index(),
            vec!["widget-flip-clock".to_owned()],
            None,
            StateService::new(),
        );

        // apply() has returned Ok and refresh_widgets() is now in flight,
        // parked on the release gate.
        entered.notified().await;

        // Finished must not reach the stream while the refresh is still
        // running: a newly-installed widget would otherwise be reported
        // available to the FE before the registry actually knows about it.
        assert!(
            tokio::time::timeout(Duration::from_millis(100), run.next())
                .await
                .is_err(),
            "Finished must not be observable until the widget refresh completes"
        );

        // Let the refresh finish; only then does the run signal Finished.
        release.notify_one();
        assert!(matches!(drain(run).await, Some(UpgradeRunState::Finished)));
    }

    #[tokio::test]
    async fn failed_packages_run_does_not_refresh_widgets() {
        let lifecycle = Arc::new(RecordingLifecycle::default());

        let run = spawn_packages_run(
            Arc::new(FailingBackend(ApplyFailure::Generic)),
            Arc::clone(&lifecycle) as Arc<dyn WidgetLifecycle>,
            empty_merged_index(),
            vec!["widget-flip-clock".to_owned()],
            None,
            StateService::new(),
        );

        assert!(matches!(
            drain(run).await,
            Some(UpgradeRunState::Failed(
                SystemUpgradeError::PackageUpgradeFailed(_)
            ))
        ));
        // A failed apply installed nothing: refreshing would only churn the
        // registry, so it must not fire.
        assert_eq!(
            lifecycle
                .refreshed
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }

    #[tokio::test]
    async fn a_full_store_found_during_apply_keeps_its_own_failure() {
        let run = spawn_packages_run(
            Arc::new(FailingBackend(ApplyFailure::StoreFull)),
            Arc::new(RecordingLifecycle::default()) as Arc<dyn WidgetLifecycle>,
            empty_merged_index(),
            Vec::new(),
            None,
            StateService::new(),
        );

        // A store the preflight could not size only turns out full here,
        // and reporting that as PackageUpgradeFailed would blame the daemon
        // for the user's own disk.
        assert!(matches!(
            drain(run).await,
            Some(UpgradeRunState::Failed(SystemUpgradeError::NotEnoughSpace))
        ));
    }

    #[test]
    fn retriable_only_for_transient_causes() {
        assert!(
            SystemUpgradeError::UnableToCheckForUpgrade(FirmwareDownloadError::IndexDownloadFailed)
                .is_retriable()
        );
        assert!(
            SystemUpgradeError::PackageCheckFailed(
                bmc_upgrade::packages::PackageProbeError::IndexFetchFailed("timeout".to_owned())
            )
            .is_retriable()
        );
        assert!(
            !SystemUpgradeError::PackageCheckFailed(
                bmc_upgrade::packages::PackageProbeError::NoEnabledServers
            )
            .is_retriable()
        );
        assert!(
            !SystemUpgradeError::PackageCheckFailed(
                bmc_upgrade::packages::PackageProbeError::PlanFailed(
                    bmc_upgrade::packages::PackagePlanFailure::MissingSystemPackages {
                        names: vec!["nix".to_owned()],
                    }
                )
            )
            .is_retriable()
        );
        // Both collide with a concurrent run and resolve themselves once the
        // other run finishes; autoupgrade must retry them.
        assert!(SystemUpgradeError::UpgradeInProgress.is_retriable());
        assert!(SystemUpgradeError::UpgradeExpired.is_retriable());
        assert!(
            !SystemUpgradeError::PackageUpgradeFailed("realize failed".to_owned()).is_retriable()
        );
        assert!(!SystemUpgradeError::UpgradeFailed.is_retriable());
        // A rejected image is permanent: retrying the same one is futile.
        assert!(!SystemUpgradeError::InvalidImage.is_retriable());
    }

    #[test]
    fn progress_throttle_admits_first_then_only_after_interval() {
        let mut throttle = ProgressThrottle::default();
        let start = Instant::now();
        assert!(throttle.admit(start));
        assert!(!throttle.admit(start + Duration::from_millis(100)));
        assert!(throttle.admit(start + UPDATE_PROGRESS_INTERVAL));
        assert!(!throttle.admit(start + UPDATE_PROGRESS_INTERVAL + Duration::from_millis(100)));
    }

    #[test]
    fn led_maps_apply_and_activate_to_upgrade_started() {
        assert!(matches!(
            led_event(&UpgradeRunState::Phase(UpgradePhase::FirmwareApplying)),
            Some(SystemUpgradeState::UpgradeStarted)
        ));
        assert!(matches!(
            led_event(&UpgradeRunState::Phase(UpgradePhase::PackageActivating)),
            Some(SystemUpgradeState::UpgradeStarted)
        ));
        assert!(matches!(
            led_event(&UpgradeRunState::Finished),
            Some(SystemUpgradeState::Finished)
        ));
    }

    #[test]
    fn run_projector_preserves_every_phase_with_the_run_kind_and_generation() {
        let generation = UpgradeGeneration::new(42);
        let mut projector = UpgradeRunProjector::new(generation, None, UpgradeKind::Firmware);

        for phase in [
            UpgradePhase::FirmwareDownloading,
            UpgradePhase::FirmwareVerifying,
            UpgradePhase::FirmwareApplying,
            UpgradePhase::PackageRealizing,
            UpgradePhase::PackageVerifying,
            UpgradePhase::PackageBuilding,
            UpgradePhase::PackageActivating,
        ] {
            assert_eq!(
                projector.project(&UpgradeRunState::Phase(phase)),
                UpgradeRunSnapshot {
                    generation,
                    id: None,
                    state: UpgradeRunStatus::Running {
                        kind: UpgradeKind::Firmware,
                        phase: Some(phase),
                        progress: None,
                    },
                }
            );
        }
    }

    #[test]
    fn run_projector_preserves_optional_totals_and_clears_progress_for_a_new_phase() {
        let generation = UpgradeGeneration::new(7);
        let mut projector = UpgradeRunProjector::new(generation, None, UpgradeKind::Packages);
        let _ = projector.project(&UpgradeRunState::Phase(UpgradePhase::PackageRealizing));

        assert_eq!(
            projector.project(&UpgradeRunState::Progress {
                downloaded_bytes: 10,
                total_bytes: Some(20),
            }),
            UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Running {
                    kind: UpgradeKind::Packages,
                    phase: Some(UpgradePhase::PackageRealizing),
                    progress: Some(DownloadProgress {
                        downloaded_bytes: 10,
                        total_bytes: Some(20),
                    }),
                },
            }
        );
        assert_eq!(
            projector.project(&UpgradeRunState::Progress {
                downloaded_bytes: 11,
                total_bytes: None,
            }),
            UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Running {
                    kind: UpgradeKind::Packages,
                    phase: Some(UpgradePhase::PackageRealizing),
                    progress: Some(DownloadProgress {
                        downloaded_bytes: 11,
                        total_bytes: None,
                    }),
                },
            }
        );
        assert_eq!(
            projector.project(&UpgradeRunState::Phase(UpgradePhase::PackageBuilding)),
            UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Running {
                    kind: UpgradeKind::Packages,
                    phase: Some(UpgradePhase::PackageBuilding),
                    progress: None,
                },
            }
        );
        let _ = projector.project(&UpgradeRunState::Progress {
            downloaded_bytes: 12,
            total_bytes: Some(30),
        });
        assert_eq!(
            projector.project(&UpgradeRunState::Phase(UpgradePhase::PackageBuilding)),
            UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Running {
                    kind: UpgradeKind::Packages,
                    phase: Some(UpgradePhase::PackageBuilding),
                    progress: None,
                },
            }
        );
    }

    #[test]
    fn run_projector_projects_terminal_states_with_the_run_kind() {
        let generation = UpgradeGeneration::new(3);
        let mut packages = UpgradeRunProjector::new(generation, None, UpgradeKind::Packages);
        assert_eq!(
            packages.project(&UpgradeRunState::Finished),
            UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Succeeded {
                    kind: UpgradeKind::Packages,
                },
            }
        );

        let mut firmware = UpgradeRunProjector::new(generation, None, UpgradeKind::Firmware);
        assert_eq!(
            firmware.project(&UpgradeRunState::Failed(SystemUpgradeError::UpgradeFailed)),
            UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Failed {
                    kind: UpgradeKind::Firmware,
                    reason: SystemUpgradeError::UpgradeFailed.to_string(),
                },
            }
        );
    }

    #[test]
    fn run_status_retains_snapshots_for_late_subscribers() {
        let state_service = RunStatusService::new();
        let initial_receiver = state_service.subscribe();
        assert_eq!(*initial_receiver.borrow(), None);
        drop(initial_receiver);
        let first = state_service.next_generation();
        let second = state_service.next_generation();

        assert_eq!(first.get(), 0);
        assert_eq!(second.get(), 1);

        let snapshot = UpgradeRunSnapshot {
            generation: second,
            id: None,
            state: UpgradeRunStatus::Succeeded {
                kind: UpgradeKind::Firmware,
            },
        };
        state_service.publish(snapshot.clone());
        let mut receiver = state_service.subscribe();
        assert_eq!(*receiver.borrow_and_update(), Some(snapshot));
    }

    #[test]
    fn post_reboot_success_publishes_a_fresh_firmware_snapshot() {
        let run_status_service = RunStatusService::new();
        let prior_generation = run_status_service.next_generation();
        run_status_service.publish(UpgradeRunSnapshot {
            generation: prior_generation,
            id: None,
            state: UpgradeRunStatus::Failed {
                kind: UpgradeKind::Firmware,
                reason: String::new(),
            },
        });

        run_status_service.publish_post_reboot_success(UpgradeKind::Firmware);

        let receiver = run_status_service.subscribe();
        assert_eq!(
            *receiver.borrow(),
            Some(UpgradeRunSnapshot {
                generation: UpgradeGeneration::new(1),
                id: None,
                state: UpgradeRunStatus::Succeeded {
                    kind: UpgradeKind::Firmware,
                },
            })
        );
    }

    #[tokio::test]
    async fn forwarding_adapter_publishes_initial_running_and_preserves_run_stream() {
        let state_service = StateService::new();
        let run_status_service = RunStatusService::new();
        let mut display_receiver = run_status_service.subscribe();
        let generation = run_status_service.next_generation();
        let run_gate = Arc::new(Mutex::new(()));
        let (input_tx, input_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut run = forward_upgrade_events(
            state_service,
            run_status_service,
            Arc::clone(&run_gate)
                .try_lock_owned()
                .expect("BUG: fresh gate is lockable"),
            generation,
            None,
            UpgradeKind::Packages,
            UpgradeRunStream { rx: input_rx },
        );

        assert_eq!(
            *display_receiver.borrow_and_update(),
            Some(UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Running {
                    kind: UpgradeKind::Packages,
                    phase: None,
                    progress: None,
                },
            })
        );

        let states = [
            UpgradeRunState::Phase(UpgradePhase::PackageRealizing),
            UpgradeRunState::Progress {
                downloaded_bytes: 3,
                total_bytes: Some(5),
            },
            UpgradeRunState::Failed(SystemUpgradeError::PackageUpgradeFailed("boom".to_owned())),
        ];
        for state in states {
            input_tx
                .send(state.clone())
                .expect("BUG: forwarding input stays open");
            assert_eq!(run.next().await, Some(state));
        }
        drop(input_tx);
        assert!(run.next().await.is_none());

        assert_eq!(
            *display_receiver.borrow_and_update(),
            Some(UpgradeRunSnapshot {
                generation,
                id: None,
                state: UpgradeRunStatus::Failed {
                    kind: UpgradeKind::Packages,
                    reason: "Package upgrade failed: boom".to_owned(),
                },
            })
        );
    }

    #[test]
    fn records_pending_install_names_to_the_handoff() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let path = dir.path().join("pending.json");
        record_pending_install(&["widget-flip-clock".to_owned()], &path).expect("BUG: write");
        let read = bmc_nix::pending_install::read_pending_install(&path).expect("BUG: read");
        assert_eq!(read.install, vec!["widget-flip-clock".to_owned()]);
    }

    // DownloadFinished, Finished, and Failed are resting states the watch can sit in
    // forever (download and upgrade are two separate gRPC calls, and the watch
    // never resets to None), so they must not block restart; only the
    // transient states do.
    #[test]
    fn blocks_restart_only_during_transient_upgrade_states() {
        assert!(
            SystemUpgradeState::DownloadStarted {
                total_mb: Some(1.0)
            }
            .blocks_restart()
        );
        assert!(
            SystemUpgradeState::DownloadProgress {
                downloaded_mb: 0.5,
                total_mb: Some(1.0)
            }
            .blocks_restart()
        );
        assert!(SystemUpgradeState::UpgradeStarted.blocks_restart());
        assert!(
            !SystemUpgradeState::DownloadFinished {
                hash: Some("h".to_owned()),
                total_mb: Some(1.0)
            }
            .blocks_restart()
        );
        assert!(!SystemUpgradeState::Finished.blocks_restart());
        assert!(!SystemUpgradeState::Failed.blocks_restart());
    }

    mod service {
        use super::*;
        use crate::test_support::{StubFirmwareIndex, StubManager, StubWidgetLifecycle};
        use bmc_platform::{BosPlatform, HardwareProfile, Product};
        use bmc_shared_time::time::Timezone;
        use bmc_upgrade::firmware::{FirmwareDownloadError, UpgradeMetadata};
        use bmc_upgrade::packages::{
            ApplyError, EstimateMode, InstallablePackage, PackageGcRequest, PackageProbe,
            PackageProbeError,
        };
        use tokio::sync::watch;

        mod boser_managed;
        mod catalogue_widget;
        mod display_id;
        mod firmware_pause;
        mod widget_install;
        mod widget_uninstall;

        const UNREACHABLE: &str = "BUG: a gated auto-upgrade must not reach the service's stubs";

        fn capabilities(product: Product) -> HardwareCapabilities {
            HardwareProfile::for_product(product).capabilities()
        }

        #[derive(Debug)]
        struct StubBackend(Option<Arc<std::sync::Mutex<Vec<DiscoveryCall>>>>);

        #[derive(Debug, PartialEq, Eq)]
        enum DiscoveryCall {
            Probe(Option<String>, RecordedEstimateMode),
            Widgets(Option<String>),
        }

        #[derive(Debug, PartialEq, Eq)]
        enum RecordedEstimateMode {
            Estimate,
            Skip,
        }

        impl From<EstimateMode> for RecordedEstimateMode {
            fn from(value: EstimateMode) -> Self {
                match value {
                    EstimateMode::Estimate => Self::Estimate,
                    EstimateMode::Skip => Self::Skip,
                }
            }
        }

        #[async_trait::async_trait]
        impl PackageBackend for StubBackend {
            async fn install_widget_package(
                &self,
                _upload: bmc_upgrade::widget_package::WidgetUpload,
            ) -> Result<
                bmc_upgrade::packages::InstalledWidget,
                bmc_upgrade::packages::WidgetInstallError,
            > {
                unreachable!("BUG: StubBackend does not install widget packages")
            }

            async fn gc(
                &self,
                _request: PackageGcRequest,
            ) -> Result<PackageGcOutcome, PackageGcError> {
                unimplemented!("{UNREACHABLE}")
            }
            async fn probe(
                &self,
                firmware: Option<&str>,
                estimate: EstimateMode,
                _install: &[String],
            ) -> PackageProbe {
                self.0
                    .as_ref()
                    .expect(UNREACHABLE)
                    .lock()
                    .expect("BUG: call log poisoned")
                    .push(DiscoveryCall::Probe(
                        firmware.map(str::to_owned),
                        estimate.into(),
                    ));
                PackageProbe::UpToDate
            }
            async fn apply(
                &self,
                _merged: bmc_nix::types::MergedIndex,
                _install: Vec<String>,
                _progress: Arc<dyn bmc_nix::upgrade::UpgradeProgress>,
            ) -> Result<(), ApplyError> {
                unimplemented!("{UNREACHABLE}")
            }
            async fn list_installable_packages(
                &self,
                firmware: Option<&str>,
            ) -> Result<Vec<InstallablePackage>, PackageProbeError> {
                self.0
                    .as_ref()
                    .expect(UNREACHABLE)
                    .lock()
                    .expect("BUG: call log poisoned")
                    .push(DiscoveryCall::Widgets(firmware.map(str::to_owned)));
                Ok(Vec::new())
            }
            fn store_free_bytes(&self) -> std::io::Result<u64> {
                unimplemented!("{UNREACHABLE}")
            }
        }

        async fn stub_service() -> (
            SystemUpgradeService<StubFirmwareIndex, StubManager>,
            watch::Sender<Timezone>,
        ) {
            stub_service_with_capabilities(capabilities(Product::Bmc100)).await
        }

        async fn stub_service_with_capabilities(
            hardware_capabilities: HardwareCapabilities,
        ) -> (
            SystemUpgradeService<StubFirmwareIndex, StubManager>,
            watch::Sender<Timezone>,
        ) {
            discovery_service_with_capabilities(
                StubFirmwareIndex,
                Arc::new(StubBackend(None)),
                hardware_capabilities,
            )
            .await
        }

        async fn discovery_service<T: FirmwareIndex>(
            index: T,
            backend: Arc<dyn PackageBackend>,
        ) -> (
            SystemUpgradeService<T, StubManager>,
            watch::Sender<Timezone>,
        ) {
            discovery_service_with_capabilities(index, backend, capabilities(Product::Bmc100)).await
        }

        async fn discovery_service_with_capabilities<T: FirmwareIndex>(
            index: T,
            backend: Arc<dyn PackageBackend>,
            hardware_capabilities: HardwareCapabilities,
        ) -> (
            SystemUpgradeService<T, StubManager>,
            watch::Sender<Timezone>,
        ) {
            let (timezone_sender, timezone_receiver) = watch::channel(Timezone::default());
            let scheduler = JobScheduler::init(timezone_receiver, None).await;
            let service = SystemUpgradeService::new(
                index,
                &PathBuf::from("/nonexistent/upgrade.img"),
                Arc::new(StubManager::default()),
                StateService::new(),
                scheduler,
                tokio::time::Instant::now(),
                hardware_capabilities,
                backend,
                Arc::new(StubWidgetLifecycle),
                PathBuf::from("/nonexistent/pending-install"),
            );
            (service, timezone_sender)
        }

        #[derive(Debug)]
        struct DiscoveryIndex(Result<Option<Vec<UpgradeMetadata>>, FirmwareDownloadError>);

        #[async_trait::async_trait]
        impl FirmwareIndex for DiscoveryIndex {
            async fn get_available_releases(
                &self,
                _client: &Client,
                _platform: BosPlatform,
                _version: String,
            ) -> Result<Option<Vec<UpgradeMetadata>>, FirmwareDownloadError> {
                tokio::task::yield_now().await;
                self.0.clone()
            }
        }

        #[tokio::test]
        async fn automatic_noop_and_failed_preparation_preserve_interactive_offers() {
            for firmware in [Ok(None), Err(FirmwareDownloadError::IndexDownloadFailed)] {
                let fails = firmware.is_err();
                let backend = Arc::new(StubBackend(Some(Arc::new(std::sync::Mutex::new(
                    Vec::new(),
                )))));
                let (service, _timezone) =
                    discovery_service(DiscoveryIndex(firmware), backend).await;
                let id = firmware_offer(&service.system_upgrades).await;
                let mut automatic = Box::pin(service.start_automatic_upgrade());
                assert!(futures::poll!(&mut automatic).is_pending());
                assert!(
                    service.run_gate.try_lock().is_err(),
                    "preparation must exclude competing operations"
                );
                let result = automatic.await;
                if fails {
                    assert!(matches!(
                        result,
                        Err(SystemUpgradeError::UnableToCheckForUpgrade(_))
                    ));
                } else {
                    assert!(matches!(result, Ok(None)));
                }
                assert!(service.run_gate.try_lock().is_ok());
                assert!(
                    service.system_upgrades.lock().await.claim(id).is_some(),
                    "a non-executing automatic check must preserve the user's offer"
                );
            }
        }

        #[tokio::test]
        async fn a_repeated_check_keeps_the_offer_id() {
            let release = test_upgrade_detail().latest_release;
            let (service, _timezone) = discovery_service(
                DiscoveryIndex(Ok(Some(vec![release]))),
                Arc::new(StubBackend(Some(Arc::default()))),
            )
            .await;
            let id = firmware_offer(&service.system_upgrades).await;
            let checked = service
                .check_for_upgrade(Vec::new())
                .await
                .expect("BUG: check must succeed");
            assert_eq!(checked.upgrade_id, Some(id.to_string()));
        }

        #[tokio::test]
        async fn a_failed_check_leaves_the_offer_claimable() {
            let (service, _timezone) = discovery_service(
                DiscoveryIndex(Err(FirmwareDownloadError::IndexDownloadFailed)),
                Arc::new(StubBackend(None)),
            )
            .await;
            let id = firmware_offer(&service.system_upgrades).await;
            assert!(service.check_for_upgrade(Vec::new()).await.is_err());
            assert!(service.system_upgrades.lock().await.claim(id).is_some());
        }

        #[tokio::test]
        async fn cancelled_check_releases_admission_and_keeps_the_offer() {
            let (service, _timezone) =
                discovery_service(DiscoveryIndex(Ok(None)), Arc::new(StubBackend(None))).await;
            let id = firmware_offer(&service.system_upgrades).await;
            {
                let mut check = Box::pin(service.check_for_upgrade(Vec::new()));
                assert!(futures::poll!(&mut check).is_pending());
                assert!(service.run_gate.try_lock().is_err());
            }
            assert!(service.run_gate.try_lock().is_ok());
            assert!(service.system_upgrades.lock().await.claim(id).is_some());
        }

        #[tokio::test]
        async fn cancelled_automatic_preparation_releases_admission_without_replacing_offer() {
            let (service, _timezone) =
                discovery_service(DiscoveryIndex(Ok(None)), Arc::new(StubBackend(None))).await;
            let id = firmware_offer(&service.system_upgrades).await;
            {
                let mut automatic = Box::pin(service.start_automatic_upgrade());
                assert!(futures::poll!(&mut automatic).is_pending());
                assert!(service.run_gate.try_lock().is_err());
            }
            assert!(service.run_gate.try_lock().is_ok());
            assert!(service.system_upgrades.lock().await.claim(id).is_some());
        }

        #[tokio::test]
        async fn interactive_discovery_estimates_with_or_without_firmware() {
            for release in [None, Some(test_upgrade_detail().latest_release)] {
                let expected = release.as_ref().map(|release| release.version.clone());
                let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
                let backend = Arc::new(StubBackend(Some(Arc::clone(&calls))));
                let (service, _timezone) = discovery_service(
                    DiscoveryIndex(Ok(release.map(|release| vec![release]))),
                    backend,
                )
                .await;
                service
                    .check_for_upgrade(Vec::new())
                    .await
                    .expect("BUG: check must succeed");
                service
                    .list_installable_widgets()
                    .await
                    .expect("BUG: listing must succeed");
                assert_eq!(
                    *calls.lock().expect("BUG: call log poisoned"),
                    vec![
                        DiscoveryCall::Probe(expected.clone(), RecordedEstimateMode::Estimate),
                        DiscoveryCall::Widgets(expected),
                    ]
                );
            }
        }

        #[tokio::test]
        async fn automatic_discovery_estimates_package_storage() {
            let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
            let backend = Arc::new(StubBackend(Some(Arc::clone(&calls))));
            let (service, _timezone) = discovery_service(DiscoveryIndex(Ok(None)), backend).await;
            assert!(matches!(service.start_automatic_upgrade().await, Ok(None)));
            assert_eq!(
                *calls.lock().expect("BUG: call log poisoned"),
                vec![DiscoveryCall::Probe(None, RecordedEstimateMode::Estimate)]
            );
        }

        #[tokio::test]
        async fn widget_discovery_does_not_collide_with_an_upgrade_check() {
            let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
            let backend = Arc::new(StubBackend(Some(Arc::clone(&calls))));
            let (service, _timezone) = discovery_service(
                DiscoveryIndex(Ok(Some(vec![test_upgrade_detail().latest_release]))),
                backend,
            )
            .await;
            let (check, first, second) = tokio::join!(
                service.check_for_upgrade(Vec::new()),
                service.list_installable_widgets(),
                service.list_installable_widgets(),
            );
            assert!(
                check.is_ok() && first.is_ok() && second.is_ok(),
                "read-only discovery must coexist: {check:?}, {first:?}, {second:?}"
            );
        }

        #[tokio::test]
        async fn firmware_discovery_failure_cannot_list_from_an_unverified_feed() {
            let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
            let backend = Arc::new(StubBackend(Some(Arc::clone(&calls))));
            let (service, _timezone) = discovery_service(
                DiscoveryIndex(Err(FirmwareDownloadError::IndexDownloadFailed)),
                backend,
            )
            .await;
            assert!(matches!(
                service.list_installable_widgets().await,
                Err(SystemUpgradeError::UnableToCheckForUpgrade(
                    FirmwareDownloadError::IndexDownloadFailed
                ))
            ));
            assert!(calls.lock().expect("BUG: call log poisoned").is_empty());
        }

        #[tokio::test]
        async fn enabling_schedules_the_check_and_opens_the_gate() {
            let (service, _timezone_sender) = stub_service().await;

            service
                .apply_autoupgrade(true)
                .await
                .expect("BUG: enabling with a working scheduler must succeed");

            assert!(service.autoupgrade_enabled.load(Ordering::SeqCst));
            let jobs = service
                .scheduler
                .jobs_by_source(AutoUpgrade::AUTOUPGRADE_SOURCE_NAME)
                .await
                .expect("BUG: the scheduler must list jobs");
            assert_eq!(jobs.len(), 1, "enabling must register exactly one job");
        }

        #[tokio::test]
        async fn disabling_cancels_the_job_and_gates_delivered_ticks() {
            let (service, _timezone_sender) = stub_service().await;
            service
                .apply_autoupgrade(true)
                .await
                .expect("BUG: enabling with a working scheduler must succeed");

            service
                .apply_autoupgrade(false)
                .await
                .expect("BUG: disabling must succeed");

            assert!(!service.autoupgrade_enabled.load(Ordering::SeqCst));
            let jobs = service
                .scheduler
                .jobs_by_source(AutoUpgrade::AUTOUPGRADE_SOURCE_NAME)
                .await
                .expect("BUG: the scheduler must list jobs");
            assert!(jobs.is_empty(), "disabling must cancel the scheduled job");
            // A delivered tick must stop at the gate: every stub past it
            // panics, so returning Ok proves the early return.
            service
                .autoupgrade_trigger()
                .await
                .expect("BUG: a gated trigger must be a no-op");
        }
    }
}
