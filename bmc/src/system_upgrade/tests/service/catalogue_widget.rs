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

use std::sync::Mutex as StdMutex;
use std::sync::atomic::Ordering;

use super::widget_install::{RefreshCounter, service_with};
use super::*;

/// Answers one install with a scripted result and records every call in order.
#[derive(Debug)]
struct CatalogueBackend {
    install: StdMutex<Option<Result<(), ApplyError>>>,
    calls: Arc<StdMutex<Vec<String>>>,
}

impl CatalogueBackend {
    fn answering(result: Result<(), ApplyError>) -> Arc<Self> {
        Arc::new(Self {
            install: StdMutex::new(Some(result)),
            calls: Arc::new(StdMutex::new(Vec::new())),
        })
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("BUG: calls poisoned").clone()
    }

    fn record(&self, call: &str) {
        self.calls
            .lock()
            .expect("BUG: calls poisoned")
            .push(call.to_owned());
    }

    fn answer(&self) -> Result<(), ApplyError> {
        self.install
            .lock()
            .expect("BUG: result poisoned")
            .take()
            .expect("BUG: the backend answers one change")
    }
}

#[async_trait::async_trait]
impl PackageBackend for CatalogueBackend {
    async fn install_packages(
        &self,
        firmware: Option<&str>,
        install: &[String],
    ) -> Result<(), ApplyError> {
        assert_eq!(
            firmware, None,
            "an install takes the running firmware's index"
        );
        self.record(&format!("install {}", install.join(" ")));
        self.answer()
    }
    async fn list_catalogue_packages(
        &self,
        firmware: Option<&str>,
    ) -> Result<Vec<bmc_upgrade::packages::CataloguePackage>, PackageProbeError> {
        self.record(&format!("list {}", firmware.unwrap_or("running")));
        Ok(Vec::new())
    }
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
        _upload: bmc_upgrade::widget_package::WidgetUpload,
    ) -> Result<bmc_upgrade::packages::InstalledWidget, bmc_upgrade::packages::WidgetInstallError>
    {
        unimplemented!("{UNREACHABLE}")
    }
    fn store_free_bytes(&self) -> std::io::Result<u64> {
        unimplemented!("{UNREACHABLE}")
    }
}

fn weather() -> String {
    "widget-weather".to_owned()
}

#[tokio::test]
async fn an_installed_widget_becomes_placeable_without_a_restart() {
    let backend = CatalogueBackend::answering(Ok(()));
    let lifecycle = Arc::new(RefreshCounter::default());
    let (service, _timezone) = service_with(backend.clone(), lifecycle.clone()).await;

    let result = service.install_catalogue_widget(weather()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(backend.calls(), vec!["install widget-weather".to_owned()]);
    assert_eq!(lifecycle.0.load(Ordering::SeqCst), 1);
    assert!(
        service.run_gate.try_lock().is_ok(),
        "the gate is released after the install"
    );
}

#[tokio::test]
async fn an_install_while_another_upgrade_runs_is_busy() {
    let backend = CatalogueBackend::answering(Ok(()));
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;
    let _upgrade = service
        .run_gate
        .try_lock()
        .expect("BUG: nothing holds the gate yet");

    let result = service.install_catalogue_widget(weather()).await;

    assert_eq!(result, Err(CatalogueChangeError::Busy));
    assert!(
        backend.calls().is_empty(),
        "a busy install touches no package"
    );
}

#[tokio::test]
async fn a_package_the_running_firmware_lacks_needs_the_firmware() {
    let backend = CatalogueBackend::answering(Err(ApplyError::Resolve(
        PackageProbeError::IndexFetchFailed("not in this firmware's index".to_owned()),
    )));
    let lifecycle = Arc::new(RefreshCounter::default());
    let (service, _timezone) = service_with(backend, lifecycle.clone()).await;

    let result = service.install_catalogue_widget(weather()).await;

    assert_eq!(result, Err(CatalogueChangeError::NotForThisFirmware));
    assert_eq!(lifecycle.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_install_on_a_profile_another_writer_keeps_locked_is_busy() {
    let backend = CatalogueBackend::answering(Err(ApplyError::ProfileBusy));
    let lifecycle = Arc::new(RefreshCounter::default());
    let (service, _timezone) = service_with(backend, lifecycle.clone()).await;

    let result = service.install_catalogue_widget(weather()).await;

    assert_eq!(result, Err(CatalogueChangeError::Busy));
    assert_eq!(lifecycle.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_install_is_checked_against_the_index_it_resolves_in() {
    let backend = CatalogueBackend::answering(Ok(()));
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;

    service
        .list_running_catalogue_widgets()
        .await
        .expect("BUG: the backend lists the catalogue");

    assert_eq!(
        backend.calls(),
        vec!["list running".to_owned()],
        "the prompt must name what the running firmware's index installs"
    );
}
