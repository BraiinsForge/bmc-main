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

/// Lists a fixed set of removable packages and records the removals it is asked for.
#[derive(Debug)]
struct RemovalBackend {
    removable: Vec<String>,
    removed: StdMutex<Vec<Vec<String>>>,
    outcome: fn() -> Result<(), ApplyError>,
}

impl RemovalBackend {
    fn listing(removable: &[&str]) -> Arc<Self> {
        Self::with_outcome(removable, || Ok(()))
    }

    fn with_outcome(removable: &[&str], outcome: fn() -> Result<(), ApplyError>) -> Arc<Self> {
        Arc::new(Self {
            removable: removable.iter().map(|name| (*name).to_owned()).collect(),
            removed: StdMutex::new(Vec::new()),
            outcome,
        })
    }

    fn removed(&self) -> Vec<Vec<String>> {
        self.removed.lock().expect("BUG: removed poisoned").clone()
    }
}

#[async_trait::async_trait]
impl PackageBackend for RemovalBackend {
    async fn remove_packages(&self, remove: &[String]) -> Result<(), ApplyError> {
        self.removed
            .lock()
            .expect("BUG: removed poisoned")
            .push(remove.to_vec());
        (self.outcome)()
    }
    async fn removable_widget_packages(&self) -> Result<Vec<String>, PackageProbeError> {
        Ok(self.removable.clone())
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

fn nothing_before() -> std::future::Ready<Result<(), CatalogueChangeError>> {
    std::future::ready(Ok(()))
}

/// A step before the removal that notes how many removals preceded it,
/// and ends in `outcome`.
fn noting_step(
    backend: &Arc<RemovalBackend>,
    outcome: Result<(), CatalogueChangeError>,
) -> (
    Arc<StdMutex<Option<usize>>>,
    impl Future<Output = Result<(), CatalogueChangeError>> + Send + 'static,
) {
    let ran = Arc::new(StdMutex::new(None));
    let noted = Arc::clone(&ran);
    let backend = Arc::clone(backend);
    let step = async move {
        *noted.lock().expect("BUG: ran poisoned") = Some(backend.removed().len());
        outcome
    };
    (ran, step)
}

#[tokio::test]
async fn the_step_before_runs_ahead_of_the_removal() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;
    let (ran, step) = noting_step(&backend, Ok(()));

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), step)
        .await;

    assert_eq!(
        (
            result,
            *ran.lock().expect("BUG: ran poisoned"),
            backend.removed().len()
        ),
        (Ok(()), Some(0), 1)
    );
}

#[tokio::test]
async fn a_busy_profile_runs_no_step_before() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;
    let _upgrade = service
        .run_gate
        .try_lock()
        .expect("BUG: nothing holds the gate yet");
    let (ran, step) = noting_step(&backend, Ok(()));

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), step)
        .await;

    assert_eq!(
        (result, *ran.lock().expect("BUG: ran poisoned")),
        (Err(CatalogueChangeError::Busy), None),
        "a refusal must leave the widget on its scenes"
    );
}

#[tokio::test]
async fn an_unremovable_package_runs_no_step_before() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;
    let (ran, step) = noting_step(&backend, Ok(()));

    let result = service
        .uninstall_widget_package("core".to_owned(), step)
        .await;

    assert_eq!(
        (result, *ran.lock().expect("BUG: ran poisoned")),
        (Err(CatalogueChangeError::NotInstalled), None)
    );
}

#[tokio::test]
async fn a_failed_step_before_keeps_the_package() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;
    let (_ran, step) = noting_step(&backend, Err(CatalogueChangeError::Failed));

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), step)
        .await;

    assert_eq!(
        (result, backend.removed()),
        (Err(CatalogueChangeError::Failed), Vec::<Vec<String>>::new())
    );
}

#[tokio::test]
async fn removing_an_installed_widget_package_removes_it() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let lifecycle = Arc::new(RefreshCounter::default());
    let (service, _timezone) = service_with(backend.clone(), lifecycle.clone()).await;

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), nothing_before())
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(backend.removed(), vec![vec!["widget-weather".to_owned()]]);
    assert_eq!(lifecycle.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_system_package_is_not_removable() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;

    let result = service
        .uninstall_widget_package("core".to_owned(), nothing_before())
        .await;

    assert_eq!(result, Err(CatalogueChangeError::NotInstalled));
    assert!(backend.removed().is_empty());
}

#[tokio::test]
async fn a_non_widget_package_is_not_removable() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;

    let result = service
        .uninstall_widget_package("bmc-frontend".to_owned(), nothing_before())
        .await;

    assert_eq!(result, Err(CatalogueChangeError::NotInstalled));
    assert!(backend.removed().is_empty());
}

#[tokio::test]
async fn an_absent_package_is_not_removable() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;

    let result = service
        .uninstall_widget_package("widget-nope".to_owned(), nothing_before())
        .await;

    assert_eq!(result, Err(CatalogueChangeError::NotInstalled));
    assert!(backend.removed().is_empty());
}

#[tokio::test]
async fn a_busy_profile_refuses_removal() {
    let backend = RemovalBackend::listing(&["widget-weather"]);
    let (service, _timezone) =
        service_with(backend.clone(), Arc::new(RefreshCounter::default())).await;
    let _upgrade = service
        .run_gate
        .try_lock()
        .expect("BUG: nothing holds the gate yet");

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), nothing_before())
        .await;

    assert_eq!(result, Err(CatalogueChangeError::Busy));
    assert!(backend.removed().is_empty());
}

#[tokio::test]
async fn a_failed_removal_leaves_the_widget_list_alone() {
    let backend = RemovalBackend::with_outcome(&["widget-weather"], || {
        Err(ApplyError::Failed("scripted".to_owned()))
    });
    let lifecycle = Arc::new(RefreshCounter::default());
    let (service, _timezone) = service_with(backend, lifecycle.clone()).await;

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), nothing_before())
        .await;

    assert_eq!(result, Err(CatalogueChangeError::Failed));
    assert_eq!(lifecycle.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_removal_on_a_profile_another_writer_keeps_locked_fails_as_the_scenes_changed() {
    let backend =
        RemovalBackend::with_outcome(&["widget-weather"], || Err(ApplyError::ProfileBusy));
    let (service, _timezone) = service_with(backend, Arc::new(RefreshCounter::default())).await;

    let result = service
        .uninstall_widget_package("widget-weather".to_owned(), nothing_before())
        .await;

    assert_eq!(
        result,
        Err(CatalogueChangeError::Failed),
        "busy promises the widget nothing changed, but the step before already ran"
    );
}
