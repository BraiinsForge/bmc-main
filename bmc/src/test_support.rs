// Copyright (C) 2026  Braiins Systems s.r.o.
//
// This file is part of Braiins Open-Source Initiative (BOSI).
//
// BOSI is free software: you can redistribute it and/or modify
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
// Please, keep in mind that we may also license BOSI or any part thereof
// under a proprietary license. For more information on the terms and conditions
// of such proprietary license or if you have any other questions, please
// contact us at opensource@braiins.com.

//! Test doubles and helpers shared by the unit tests.
//! A double panics on every method the test hands it no value for,
//! so code under test cannot consult it by accident.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use axum_extra::extract::cookie::Cookie;
use bmc_platform::{BosPlatform, BosVersion};
use bmc_shared_time::time::Timezone;
use bmc_upgrade::firmware::{FirmwareDownloadError, FirmwareIndex, UpgradeMetadata};
use bmc_upgrade::packages::{
    ApplyError, EstimateMode, InstallablePackage, InstalledWidget, PackageBackend, PackageGcError,
    PackageGcOutcome, PackageGcRequest, PackageProbe, PackageProbeError, WidgetInstallError,
};
use bmc_upgrade::widget_package::WidgetUpload;
use indoc::{formatdoc, indoc};
use tokio::sync::watch;

use crate::bootloader_config::BootloaderConfig;
use crate::manager::{BmcManager, UpgradeError, UpgradeMarker};
use crate::session;
use crate::system_upgrade::WidgetLifecycle;

pub(crate) mod manifest;

const UNREACHABLE: &str = "BUG: the test stub must not be consulted by the code under test";

#[derive(Debug)]
pub(crate) struct StubFirmwareIndex;

#[async_trait::async_trait]
impl FirmwareIndex for StubFirmwareIndex {
    async fn get_available_releases(
        &self,
        _client: &reqwest::Client,
        _platform: BosPlatform,
        _version: String,
    ) -> Result<Option<Vec<UpgradeMetadata>>, FirmwareDownloadError> {
        unimplemented!("{UNREACHABLE}")
    }
}

#[derive(Debug)]
pub(crate) struct StubPackageBackend;

#[async_trait::async_trait]
impl PackageBackend for StubPackageBackend {
    async fn gc(&self, _request: PackageGcRequest) -> Result<PackageGcOutcome, PackageGcError> {
        unimplemented!("{UNREACHABLE}")
    }

    async fn probe(
        &self,
        _firmware: Option<&str>,
        _estimate: EstimateMode,
        _install: &[String],
    ) -> PackageProbe {
        unimplemented!("{UNREACHABLE}")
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
        _firmware: Option<&str>,
    ) -> Result<Vec<InstallablePackage>, PackageProbeError> {
        unimplemented!("{UNREACHABLE}")
    }

    async fn install_widget_package(
        &self,
        _upload: WidgetUpload,
    ) -> Result<InstalledWidget, WidgetInstallError> {
        unimplemented!("{UNREACHABLE}")
    }

    fn store_free_bytes(&self) -> std::io::Result<u64> {
        unimplemented!("{UNREACHABLE}")
    }
}

#[derive(Debug)]
pub(crate) struct StubWidgetLifecycle;

#[async_trait::async_trait]
impl WidgetLifecycle for StubWidgetLifecycle {
    async fn stop_all_widgets(&self) {
        unimplemented!("{UNREACHABLE}")
    }

    async fn restart_widgets(&self) {
        unimplemented!("{UNREACHABLE}")
    }

    async fn refresh_widgets(&self) {
        unimplemented!("{UNREACHABLE}")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct StubSession;

impl session::Handle for StubSession {
    fn is_valid(&self) -> bool {
        unimplemented!("{UNREACHABLE}")
    }
    fn id(&self) -> String {
        unimplemented!("{UNREACHABLE}")
    }
}

#[derive(Debug, Default)]
pub(crate) struct StubSessionManager;

#[async_trait::async_trait]
impl session::Manager for StubSessionManager {
    type Error = std::io::Error;
    type Session = StubSession;
    const SESSION_TIMEOUT: u32 = 0;

    async fn login(
        &self,
        _password: &str,
    ) -> Result<Cookie<'static>, session::LoginError<Self::Error>> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn logout(&self, _session: Self::Session) -> Result<Cookie<'static>, Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn logout_all_related(&self, _session: Self::Session) -> Result<(), Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn extend(&self, _session: Self::Session) -> Result<Cookie<'static>, Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn find(&self, _cookies: &[Cookie<'_>]) -> Result<Self::Session, Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
}

#[derive(Debug)]
pub(crate) struct StubManager {
    network: Option<bmc_net::mock::MockNetworkManager>,
    platform: BosPlatform,
    services: Option<ServiceRecorder>,
    loopback: Option<Loopback>,
}

impl Default for StubManager {
    fn default() -> Self {
        Self {
            network: None,
            platform: BosPlatform::Bmc1,
            services: None,
            loopback: None,
        }
    }
}

impl StubManager {
    pub(crate) fn with_network(network: bmc_net::mock::MockNetworkManager) -> Self {
        Self {
            network: Some(network),
            ..Self::default()
        }
    }

    pub(crate) fn on(self, platform: BosPlatform) -> Self {
        Self { platform, ..self }
    }

    /// Creates a stub that records service control and reboots in `services` instead of running them,
    /// and answers [`BmcManager::loopback_ready`] from `loopback`.
    pub(crate) fn with_services(
        network: bmc_net::mock::MockNetworkManager,
        services: ServiceRecorder,
        loopback: Loopback,
    ) -> Self {
        Self {
            network: Some(network),
            services: Some(services),
            loopback: Some(loopback),
            ..Self::default()
        }
    }
}

/// What a [`StubManager::with_services`] stub was asked to do, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServiceCall {
    /// A service action, with the state of bosminer's config at the time.
    Control {
        service: String,
        bosminer_config: BosminerConfig,
    },
    Reboot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BosminerConfig {
    Missing,
    Written,
}

/// What [`BmcManager::loopback_ready`] answers on a [`StubManager`].
#[derive(Debug, Clone, Copy)]
pub(crate) enum Loopback {
    Up,
    Down,
    BackAt(tokio::time::Instant),
}

#[derive(Debug, Clone)]
pub(crate) struct ServiceRecorder {
    bosminer_config: PathBuf,
    failing: Option<&'static str>,
    calls: Arc<Mutex<Vec<ServiceCall>>>,
}

impl ServiceRecorder {
    /// Creates a recorder that notes on each service action whether `bosminer_config` exists;
    /// the stub also answers it as the manager's bosminer config path,
    /// and keeps the custom installation config beside it.
    pub(crate) fn new(bosminer_config: PathBuf) -> Self {
        Self {
            bosminer_config,
            failing: None,
            calls: Arc::default(),
        }
    }

    /// Every action on `service` fails after it is recorded.
    pub(crate) fn failing(self, service: &'static str) -> Self {
        Self {
            failing: Some(service),
            ..self
        }
    }

    pub(crate) fn calls(&self) -> Vec<ServiceCall> {
        self.calls
            .lock()
            .expect("BUG: service calls poisoned")
            .clone()
    }

    fn record(&self, call: ServiceCall) {
        self.calls
            .lock()
            .expect("BUG: service calls poisoned")
            .push(call);
    }
}

#[async_trait::async_trait]
impl BmcManager for StubManager {
    type SessionManager = StubSessionManager;
    type Error = std::io::Error;

    async fn version(&self) -> Option<BosVersion> {
        Some(BosVersion::new(&"current", &"current"))
    }
    async fn packages_version(&self) -> Option<String> {
        None
    }
    fn platform(&self) -> BosPlatform {
        self.platform
    }
    async fn upgrade(
        &self,
        _keep_settings: bool,
        _upgrade_image_path: &Path,
        _progress: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    ) -> Result<(), UpgradeError> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn consume_upgrade_marker(&self) -> UpgradeMarker {
        unimplemented!("{UNREACHABLE}")
    }
    async fn consume_service_upgrade_marker(&self) -> UpgradeMarker {
        unimplemented!("{UNREACHABLE}")
    }
    fn session_manager(&self) -> Self::SessionManager {
        unimplemented!("{UNREACHABLE}")
    }
    async fn check_password(&self, _password: Option<&str>) -> Result<bool, Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn set_password(&self, _password: Option<String>) -> Result<(), Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    fn timezone(&self) -> Timezone {
        unimplemented!("{UNREACHABLE}")
    }
    fn publish_timezone(&self, _timezone: Timezone) -> bool {
        unimplemented!("{UNREACHABLE}")
    }
    async fn set_timezone(&self, _timezone: Timezone) -> anyhow::Result<()> {
        Ok(())
    }
    fn watch_timezone_updates(&self) -> watch::Receiver<Timezone> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn factory_reset(&self, _hard: bool) -> Result<(), Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn reboot(&self) -> anyhow::Result<()> {
        let services = self.services.as_ref().expect(UNREACHABLE);
        services.record(ServiceCall::Reboot);
        Ok(())
    }
    async fn handle_graceful_shutdown(&self) {
        unimplemented!("{UNREACHABLE}")
    }
    fn support_archive(&self) -> impl tokio::io::AsyncRead + Send + Unpin + 'static {
        unimplemented!("{UNREACHABLE}");
        #[expect(
            unreachable_code,
            reason = "stub panics on use; the value only pins the RPIT type"
        )]
        return tokio::io::empty();
    }
    async fn sync_boot_environment(&self, _config: &BootloaderConfig) -> Result<(), Self::Error> {
        unimplemented!("{UNREACHABLE}")
    }
    async fn control_service(&self, service: &str, _actions: &[&str]) -> anyhow::Result<()> {
        let services = self.services.as_ref().expect(UNREACHABLE);
        services.record(ServiceCall::Control {
            service: service.to_owned(),
            bosminer_config: if services.bosminer_config.exists() {
                BosminerConfig::Written
            } else {
                BosminerConfig::Missing
            },
        });
        // Refused, so that a test catches a service started before the setup advances.
        if self
            .network_manager()
            .provisioning()
            .is_setup_pending()
            .await
        {
            anyhow::bail!("{service} refuses to start while the setup is pending");
        }
        match services.failing {
            Some(failing) if failing == service => anyhow::bail!("{service} failed to start"),
            Some(_) | None => Ok(()),
        }
    }
    fn network_manager(&self) -> &dyn bmc_net::NetworkManager {
        self.network.as_ref().expect(UNREACHABLE)
    }
    fn bosminer_config_path(&self) -> PathBuf {
        self.services
            .as_ref()
            .expect(UNREACHABLE)
            .bosminer_config
            .clone()
    }
    fn custom_installation_config_path(&self) -> PathBuf {
        self.services
            .as_ref()
            .expect(UNREACHABLE)
            .bosminer_config
            .with_file_name("custom_config.json")
    }
    fn loopback_ready(&self) -> bool {
        match self.loopback.expect(UNREACHABLE) {
            Loopback::Up => true,
            Loopback::Down => false,
            Loopback::BackAt(at) => tokio::time::Instant::now() >= at,
        }
    }
}

/// A widget binary that stays up for longer than any test runs.
pub(crate) const SLEEPING_WIDGET: &str = indoc! {"
    #!/bin/sh
    exec sleep 30
"};

/// Write an executable script through a child process, so this process never
/// holds a write descriptor to it: a test thread forking meanwhile inherits
/// one until its exec, and running the script then fails with ETXTBSY.
pub(crate) fn write_executable(path: &Path, body: &str) {
    use std::io::Write as _;
    let mut child = std::process::Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("BUG: spawn sh");
    child
        .stdin
        .take()
        .expect("BUG: stdin was piped")
        .write_all(body.as_bytes())
        .expect("BUG: feed the script to sh");
    let status = child.wait().expect("BUG: wait for sh");
    assert!(
        status.success(),
        "writing {} failed: {status}",
        path.display()
    );
}

/// A params migrator script that runs the shell `steps` in the widget dir, then prints `overlay`.
pub(crate) fn migrator_script(steps: &str, overlay: &serde_json::Value) -> String {
    formatdoc! {"
        #!/bin/sh
        {steps}
        cat <<'EOF'
        {overlay}
        EOF
    "}
}

pub(crate) fn answering_migrator(overlay: &serde_json::Value) -> String {
    migrator_script("", overlay)
}

thread_local! {
    static CAPTURING: RefCell<Option<LogCapture>> = const { RefCell::new(None) };
}

/// A log buffer the test reads back, for asserting on log lines.
#[derive(Clone, Default)]
pub(crate) struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl LogCapture {
    /// Captures what this thread logs until the guard drops.
    ///
    /// The subscriber is global and installed once.
    /// tracing caches a callsite's interest process-wide on its first hit,
    /// so a test running beside this one with no subscriber
    /// would otherwise cache `never` for a line this one waits for.
    pub(crate) fn capture() -> (Self, CaptureGuard) {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;

        static INSTALLED: OnceLock<()> = OnceLock::new();
        INSTALLED.get_or_init(|| {
            // A plain `filter_fn` caches its first answer, a dynamic one asks on every event.
            let capturing = tracing_subscriber::filter::dynamic_filter_fn(|_, _| {
                CAPTURING.with(|capture| capture.borrow().is_some())
            });
            let subscriber = tracing_subscriber::registry().with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(|| ThreadCapture)
                    .with_filter(capturing),
            );
            tracing::subscriber::set_global_default(subscriber)
                .expect("BUG: LogCapture installs the only global subscriber");
        });

        let logs = Self::default();
        CAPTURING.with(|capture| {
            let previous = capture.borrow_mut().replace(logs.clone());
            assert!(
                previous.is_none(),
                "BUG: this thread is already capturing its logs"
            );
        });
        (logs, CaptureGuard)
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("BUG: log buffer poisoned")).into_owned()
    }
}

/// Ends the thread's [`LogCapture`] when dropped.
pub(crate) struct CaptureGuard;

impl Drop for CaptureGuard {
    fn drop(&mut self) {
        CAPTURING.with(|capture| capture.borrow_mut().take());
    }
}

/// Appends to the writing thread's [`LogCapture`], if it has one.
struct ThreadCapture;

impl std::io::Write for ThreadCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        CAPTURING.with(|capture| match capture.borrow().clone() {
            Some(mut logs) => std::io::Write::write(&mut logs, buf),
            None => Ok(buf.len()),
        })
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("BUG: log buffer poisoned")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogCapture {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}
