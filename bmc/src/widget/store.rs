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

//! Lets a widget browse the signed catalogue and, once the user allows it,
//! install from it or uninstall a widget.

use bmc_upgrade::firmware::FirmwareIndex;
use bmc_upgrade::packages::{InstalledWidget, WidgetInstallError};
use bmc_upgrade::widget_package::WidgetUpload;
use bmc_widget_protocol::{InstallableWidgetEntry, PackageFile, WidgetInstallStatus};
use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::mpsc;
use tracing::{info, warn};

use super::install_confirm::{InstallConfirm, PromptTurn, Refusal, Requester};
use crate::BmcManager;
use crate::compositor::{InstallOrigin, InstanceId, WidgetChange, WidgetReply};
use crate::installable_widgets::{InstallableCategory, InstallableWidget};
use crate::system_upgrade::{CatalogueChangeError, SystemUpgradeError, SystemUpgradeService};
use crate::web::{SceneEditError, SceneManagementService};

pub(crate) trait WidgetStore: Send + Sync {
    /// Answers with one `WidgetReply::InstallableWidgets`,
    /// which may also answer the instance's other lists asked meanwhile.
    fn list(&self, instance_id: InstanceId);

    /// Answers with `WidgetReply::WidgetInstallStatus` replies under `request_id`.
    fn install(&self, instance_id: InstanceId, request_id: u32, package: String);

    /// Answers like [`WidgetStore::install`].
    fn install_file(&self, instance_id: InstanceId, request_id: u32, package: PackageFile);

    /// Answers like [`WidgetStore::install`].
    fn uninstall(&self, instance_id: InstanceId, request_id: u32, package: String);
}

pub(crate) struct UpgradeWidgetStore<T: FirmwareIndex, U: BmcManager> {
    service: SystemUpgradeService<T, U>,
    scenes: SceneManagementService,
    confirm: Arc<InstallConfirm>,
    reply_tx: mpsc::UnboundedSender<WidgetReply>,
    running: Errands,
}

impl<T: FirmwareIndex, U: BmcManager> UpgradeWidgetStore<T, U> {
    pub(crate) fn new(
        service: SystemUpgradeService<T, U>,
        scenes: SceneManagementService,
        confirm: InstallConfirm,
        reply_tx: mpsc::UnboundedSender<WidgetReply>,
    ) -> Self {
        Self {
            service,
            scenes,
            confirm: Arc::new(confirm),
            reply_tx,
            running: Errands::default(),
        }
    }
}

impl<T: FirmwareIndex, U: BmcManager> WidgetStore for UpgradeWidgetStore<T, U> {
    fn list(&self, instance_id: InstanceId) {
        let Some(running) = self.running.start(&instance_id, Errand::List) else {
            return;
        };
        let service = self.service.clone();
        let scenes = self.scenes.clone();
        let reply_tx = self.reply_tx.clone();
        tokio::spawn(async move {
            let _running = running;
            let (mut widgets, catalogued) = match service.list_catalogue_widgets().await {
                Ok(widgets) => {
                    let catalogued: Vec<String> = widgets
                        .iter()
                        .map(|(widget, _)| widget.package_name.clone())
                        .collect();
                    let entries: Vec<_> = widgets
                        .into_iter()
                        .map(|(widget, installed)| entry(widget, installed))
                        .collect();
                    (entries, catalogued)
                }
                Err(error) => {
                    warn!(%error, widget = %instance_id, "listing catalogue widgets failed");
                    (Vec::new(), Vec::new())
                }
            };
            match service.removable_widget_packages().await {
                Ok(removable) => {
                    widgets.extend(uploaded_entries(&catalogued, removable, |package| {
                        scenes.installed_widget_summary(package)
                    }));
                }
                Err(error) => {
                    warn!(%error, widget = %instance_id, "listing uploaded widgets failed");
                }
            }
            send(
                &reply_tx,
                WidgetReply::InstallableWidgets {
                    instance_id,
                    widgets,
                },
            );
        });
    }

    fn install(&self, instance_id: InstanceId, request_id: u32, package: String) {
        let Some(running) = start_change(&self.running, &self.reply_tx, &instance_id, request_id)
        else {
            return;
        };
        let service = self.service.clone();
        let scenes = self.scenes.clone();
        let confirm = Arc::clone(&self.confirm);
        let reply_tx = self.reply_tx.clone();
        tokio::spawn(async move {
            let _running = running;
            let report = reporter(&reply_tx, &instance_id, request_id);
            info!(widget = %instance_id, package, "widget asked to install a package");
            let requester = scenes.requester(&instance_id).await;
            let listing = installable_widget(&service, &instance_id, &package);
            let (turn, listed) = match reserve_listed(&confirm, requester, listing).await {
                Ok(reserved) => reserved,
                Err(refused) => return report(refused),
            };
            report(WidgetInstallStatus::Accepted);
            if !turn
                .ask(
                    listed.display_name,
                    WidgetChange::Install {
                        version: listed.version,
                        origin: InstallOrigin::Catalogue,
                    },
                )
                .await
            {
                return report(WidgetInstallStatus::Declined);
            }
            info!(widget = %instance_id, package, "the user allowed the install");
            let status = install_status(service.install_catalogue_widget(package).await);
            if status == WidgetInstallStatus::Succeeded {
                place(&scenes, &listed.uid).await;
            }
            report(status);
        });
    }

    fn install_file(&self, instance_id: InstanceId, request_id: u32, package: PackageFile) {
        let Some(running) = start_change(&self.running, &self.reply_tx, &instance_id, request_id)
        else {
            return;
        };
        let service = self.service.clone();
        let scenes = self.scenes.clone();
        let confirm = Arc::clone(&self.confirm);
        let reply_tx = self.reply_tx.clone();
        tokio::spawn(async move {
            let _running = running;
            let report = reporter(&reply_tx, &instance_id, request_id);
            info!(widget = %instance_id, bytes = package.0.len(), "widget asked to install a package file");
            let requester = scenes.requester(&instance_id).await;
            let turn = match take_turn(&confirm, requester) {
                Ok(turn) => turn,
                Err(refused) => return report(refused),
            };
            report(WidgetInstallStatus::Accepted);
            let upload = WidgetUpload {
                announced_bytes: u64::try_from(package.0.len()).ok(),
                nar: Box::pin(std::io::Cursor::new(package.0)),
                confirm: Some(Box::new(move |preview| {
                    Box::pin(async move {
                        turn.ask(
                            preview.display_name,
                            WidgetChange::Install {
                                version: preview.version,
                                origin: InstallOrigin::PackageFile,
                            },
                        )
                        .await
                        .then_some(())
                        .ok_or(WidgetInstallError::NotConfirmed)
                    })
                })),
            };
            let installed = service.install_widget_package(upload).await;
            if let Ok(installed) = &installed {
                place(&scenes, &installed.uid.to_string()).await;
            }
            report(file_install_status(&installed));
        });
    }

    fn uninstall(&self, instance_id: InstanceId, request_id: u32, package: String) {
        let Some(running) = start_change(&self.running, &self.reply_tx, &instance_id, request_id)
        else {
            return;
        };
        let profile = Profile {
            service: self.service.clone(),
            scenes: self.scenes.clone(),
        };
        let confirm = Arc::clone(&self.confirm);
        let reply_tx = self.reply_tx.clone();
        tokio::spawn(async move {
            let _running = running;
            info!(widget = %instance_id, package, "widget asked to uninstall a package");
            let report = reporter(&reply_tx, &instance_id, request_id);
            uninstall(&profile, &confirm, report, &instance_id, package).await;
        });
    }
}

/// What an uninstall reads and changes.
trait WidgetRemoval {
    async fn requester(&self, instance_id: &InstanceId) -> Option<Requester>;
    async fn removable_packages(&self) -> Result<Vec<String>, CatalogueChangeError>;
    /// The uid and name of the widget `package` installed, if the registry shows one.
    fn installed_widget(&self, package: &str) -> Option<(uuid::Uuid, String)>;
    async fn scenes_with_widget(&self, uid: uuid::Uuid) -> usize;
    /// Takes the widget `uid`, if any, off every scene, then removes `package`,
    /// holding the profile throughout so a refusal changes nothing.
    async fn remove(
        &self,
        package: String,
        uid: Option<uuid::Uuid>,
    ) -> Result<(), CatalogueChangeError>;
}

struct Profile<T: FirmwareIndex, U: BmcManager> {
    service: SystemUpgradeService<T, U>,
    scenes: SceneManagementService,
}

impl<T: FirmwareIndex, U: BmcManager> WidgetRemoval for Profile<T, U> {
    async fn requester(&self, instance_id: &InstanceId) -> Option<Requester> {
        self.scenes.requester(instance_id).await
    }

    async fn removable_packages(&self) -> Result<Vec<String>, CatalogueChangeError> {
        self.service.removable_widget_packages().await
    }

    fn installed_widget(&self, package: &str) -> Option<(uuid::Uuid, String)> {
        self.scenes.installed_widget(package)
    }

    async fn scenes_with_widget(&self, uid: uuid::Uuid) -> usize {
        self.scenes.scenes_with_widget(uid).await
    }

    async fn remove(
        &self,
        package: String,
        uid: Option<uuid::Uuid>,
    ) -> Result<(), CatalogueChangeError> {
        let scenes = self.scenes.clone();
        let off_its_scenes = async move {
            let Some(uid) = uid else {
                return Ok(());
            };
            scenes
                .remove_widget_everywhere(uid)
                .await
                .map(drop)
                .map_err(|error| {
                    warn!(?error, %uid, "could not take the widget off its scenes");
                    match error {
                        SceneEditError::Busy => CatalogueChangeError::Busy,
                        SceneEditError::SaveFailed => CatalogueChangeError::Failed,
                    }
                })
        };
        self.service
            .uninstall_widget_package(package, off_its_scenes)
            .await
    }
}

/// Uninstall `package` for the widget `instance_id` once the user allows it,
/// taking the widget off its scenes first.
/// Nothing here waits on the requester, which may be the widget it stops.
async fn uninstall(
    profile: &impl WidgetRemoval,
    confirm: &Arc<InstallConfirm>,
    report: impl Fn(WidgetInstallStatus),
    instance_id: &InstanceId,
    package: String,
) {
    let Some(requester) = profile.requester(instance_id).await else {
        return report(WidgetInstallStatus::Unavailable);
    };
    if confirm.is_blocked(requester.uid) {
        return report(WidgetInstallStatus::Blocked);
    }
    match profile.removable_packages().await {
        Ok(removable) if removable.contains(&package) => {}
        Ok(_) => {
            warn!(widget = %instance_id, package, "refused to uninstall a package that is no widget a user installed");
            return report(WidgetInstallStatus::Unavailable);
        }
        Err(error) => {
            warn!(%error, widget = %instance_id, "listing the removable packages failed");
            return report(WidgetInstallStatus::Unavailable);
        }
    }
    let widget = profile.installed_widget(&package);
    if widget.is_none() {
        info!(
            package,
            "no widget in the registry belongs to the package to remove"
        );
    }
    let turn = match take_turn(confirm, Some(requester)) {
        Ok(turn) => turn,
        Err(refused) => return report(refused),
    };
    report(WidgetInstallStatus::Accepted);
    let (name, scenes) = match &widget {
        Some((uid, name)) => (name.clone(), profile.scenes_with_widget(*uid).await),
        None => (package.clone(), 0),
    };
    if !turn.ask(name, WidgetChange::Uninstall { scenes }).await {
        return report(WidgetInstallStatus::Declined);
    }
    info!(widget = %instance_id, package, "the user allowed the uninstall");
    let uid = widget.map(|(uid, _)| uid);
    report(uninstall_status(profile.remove(package, uid).await));
}

fn uninstall_status(removed: Result<(), CatalogueChangeError>) -> WidgetInstallStatus {
    match removed {
        Ok(()) => WidgetInstallStatus::Succeeded,
        Err(CatalogueChangeError::Busy) => WidgetInstallStatus::Busy,
        Err(CatalogueChangeError::NotInstalled) => WidgetInstallStatus::Unavailable,
        Err(CatalogueChangeError::Failed | CatalogueChangeError::NotForThisFirmware) => {
            WidgetInstallStatus::Failed
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Errand {
    List,
    /// An install, from the catalogue or a package file, or an uninstall.
    Change,
}

/// The errands each widget instance has running, one of each kind at most,
/// so a widget calling in a loop cannot pile up catalogue reads or installs.
#[derive(Debug, Default)]
struct Errands(Arc<StdMutex<HashSet<(InstanceId, Errand)>>>);

impl Errands {
    /// Holds `errand` for `instance_id` until the returned guard drops,
    /// or `None` while the same errand already runs.
    fn start(&self, instance_id: &InstanceId, errand: Errand) -> Option<RunningErrand> {
        let key = (instance_id.clone(), errand);
        self.0
            .lock()
            .expect("BUG: running errands lock poisoned")
            .insert(key.clone())
            .then(|| RunningErrand {
                errands: Arc::clone(&self.0),
                key,
            })
    }
}

struct RunningErrand {
    errands: Arc<StdMutex<HashSet<(InstanceId, Errand)>>>,
    key: (InstanceId, Errand),
}

impl Drop for RunningErrand {
    fn drop(&mut self) {
        self.errands
            .lock()
            .expect("BUG: running errands lock poisoned")
            .remove(&self.key);
    }
}

/// Holds the instance's one install or uninstall until the guard drops,
/// or answers `request_id` busy while another runs.
fn start_change(
    running: &Errands,
    reply_tx: &mpsc::UnboundedSender<WidgetReply>,
    instance_id: &InstanceId,
    request_id: u32,
) -> Option<RunningErrand> {
    let started = running.start(instance_id, Errand::Change);
    if started.is_none() {
        reporter(reply_tx, instance_id, request_id)(WidgetInstallStatus::Busy);
    }
    started
}

/// The prompt's turn for `requester`, or why the request is refused.
/// A widget the config does not hold has no app to ask for.
fn take_turn(
    confirm: &Arc<InstallConfirm>,
    requester: Option<Requester>,
) -> Result<PromptTurn, WidgetInstallStatus> {
    let requester = requester.ok_or(WidgetInstallStatus::Unavailable)?;
    confirm.reserve(requester).map_err(|refusal| match refusal {
        Refusal::Busy => WidgetInstallStatus::Busy,
        Refusal::Blocked => WidgetInstallStatus::Blocked,
    })
}

/// The prompt's turn for `requester` and the widget `listing` finds.
/// A blocked app reads no catalogue, and the turn is taken only after the listing,
/// so a request for a package nobody offers never keeps other apps busy.
async fn reserve_listed(
    confirm: &Arc<InstallConfirm>,
    requester: Option<Requester>,
    listing: impl Future<Output = Result<InstallableWidget, WidgetInstallStatus>>,
) -> Result<(PromptTurn, InstallableWidget), WidgetInstallStatus> {
    let requester = requester.ok_or(WidgetInstallStatus::Unavailable)?;
    if confirm.is_blocked(requester.uid) {
        return Err(WidgetInstallStatus::Blocked);
    }
    let listed = listing.await?;
    Ok((take_turn(confirm, Some(requester))?, listed))
}

fn reporter<'a>(
    reply_tx: &'a mpsc::UnboundedSender<WidgetReply>,
    instance_id: &'a InstanceId,
    request_id: u32,
) -> impl Fn(WidgetInstallStatus) + 'a {
    move |status| {
        send(
            reply_tx,
            WidgetReply::WidgetInstallStatus {
                instance_id: instance_id.clone(),
                request_id,
                status,
            },
        );
    }
}

/// The running firmware's widget `package`, while it is not installed,
/// or why the store refuses it.
/// An install resolves any name in the signed index, system packages included;
/// a widget may only ask for what that same index lists as a widget.
async fn installable_widget<T: FirmwareIndex, U: BmcManager>(
    service: &SystemUpgradeService<T, U>,
    instance_id: &InstanceId,
    package: &str,
) -> Result<InstallableWidget, WidgetInstallStatus> {
    let offered = |widgets: Vec<(InstallableWidget, bool)>| {
        widgets
            .into_iter()
            .find(|(widget, installed)| widget.package_name == package && !installed)
            .map(|(widget, _)| widget)
    };
    let listing_failed = |error: &SystemUpgradeError| warn!(%error, widget = %instance_id, "listing catalogue widgets failed");
    let running = service
        .list_running_catalogue_widgets()
        .await
        .inspect_err(listing_failed)
        .map_err(|_| WidgetInstallStatus::Unavailable)?;
    if let Some(widget) = offered(running) {
        return Ok(widget);
    }
    let in_newer_firmware = service
        .list_catalogue_widgets()
        .await
        .inspect_err(listing_failed)
        .ok()
        .and_then(offered)
        .is_some();
    warn!(widget = %instance_id, package, in_newer_firmware, "refused a package the running firmware does not offer to install");
    Err(if in_newer_firmware {
        WidgetInstallStatus::NeedsFirmware
    } else {
        WidgetInstallStatus::Unavailable
    })
}

/// A failed placement leaves the install standing: the widget waits in the web app's picker.
async fn place(scenes: &SceneManagementService, uid: &str) {
    let placed = match uuid::Uuid::parse_str(uid) {
        Ok(widget_uid) => scenes
            .place_installed_widget(widget_uid)
            .await
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    match placed {
        Ok(scene_id) => info!(
            uid,
            scene_id, "placed an installed widget on a scene of its own"
        ),
        Err(error) => warn!(uid, error, "could not place an installed widget"),
    }
}

fn file_install_status(
    installed: &Result<InstalledWidget, WidgetInstallError>,
) -> WidgetInstallStatus {
    match installed {
        Ok(_) => WidgetInstallStatus::Succeeded,
        Err(WidgetInstallError::NotConfirmed) => WidgetInstallStatus::Declined,
        Err(WidgetInstallError::ProfileBusy) => WidgetInstallStatus::Busy,
        Err(
            WidgetInstallError::AlreadyInstalled { .. }
            | WidgetInstallError::Rejected(_)
            | WidgetInstallError::Downgrade { .. }
            | WidgetInstallError::FolderTaken { .. }
            | WidgetInstallError::UidTaken { .. },
        ) => WidgetInstallStatus::Unavailable,
        Err(
            WidgetInstallError::UploadStalled
            | WidgetInstallError::UploadAborted
            | WidgetInstallError::ReadProfile(_)
            | WidgetInstallError::Staging(_)
            | WidgetInstallError::Store(_)
            | WidgetInstallError::Install(_)
            | WidgetInstallError::Failed(_),
        ) => WidgetInstallStatus::Failed,
    }
}

fn install_status(installed: Result<(), CatalogueChangeError>) -> WidgetInstallStatus {
    match installed {
        Ok(()) => WidgetInstallStatus::Succeeded,
        Err(CatalogueChangeError::Busy) => WidgetInstallStatus::Busy,
        // The running firmware's index dropped the package after the store checked it.
        Err(CatalogueChangeError::NotForThisFirmware) => WidgetInstallStatus::NeedsFirmware,
        Err(CatalogueChangeError::Failed | CatalogueChangeError::NotInstalled) => {
            WidgetInstallStatus::Failed
        }
    }
}

/// Entries for the removable widget packages the catalogue does not list,
/// such as one installed from an uploaded package file.
/// `installed` gives a package's manifest name and version.
fn uploaded_entries(
    catalogued: &[String],
    removable: Vec<String>,
    installed: impl Fn(&str) -> Option<(String, String)>,
) -> Vec<InstallableWidgetEntry> {
    removable
        .into_iter()
        .filter(|package| !catalogued.contains(package))
        .map(|package| {
            let (name, version) =
                installed(&package).unwrap_or_else(|| (package.clone(), String::new()));
            InstallableWidgetEntry {
                package,
                name,
                description: String::new(),
                category: String::new(),
                version,
                installed: true,
            }
        })
        .collect()
}

fn entry(widget: InstallableWidget, installed: bool) -> InstallableWidgetEntry {
    let category = match widget.category {
        InstallableCategory::Known(category) => serde_json::to_value(category)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default(),
        InstallableCategory::Unknown => String::new(),
    };
    InstallableWidgetEntry {
        package: widget.package_name,
        name: widget.display_name,
        description: widget.description.unwrap_or_default(),
        category,
        version: widget.version,
        installed,
    }
}

/// The store of a device whose upgrades another system manages.
pub(crate) struct NoWidgetStore {
    reply_tx: mpsc::UnboundedSender<WidgetReply>,
}

impl NoWidgetStore {
    pub(crate) fn new(reply_tx: mpsc::UnboundedSender<WidgetReply>) -> Self {
        Self { reply_tx }
    }

    fn refuse(&self, instance_id: InstanceId, request_id: u32) {
        send(
            &self.reply_tx,
            WidgetReply::WidgetInstallStatus {
                instance_id,
                request_id,
                status: WidgetInstallStatus::Unavailable,
            },
        );
    }
}

impl WidgetStore for NoWidgetStore {
    fn list(&self, instance_id: InstanceId) {
        send(
            &self.reply_tx,
            WidgetReply::InstallableWidgets {
                instance_id,
                widgets: Vec::new(),
            },
        );
    }

    fn install(&self, instance_id: InstanceId, request_id: u32, _package: String) {
        self.refuse(instance_id, request_id);
    }

    fn install_file(&self, instance_id: InstanceId, request_id: u32, _package: PackageFile) {
        self.refuse(instance_id, request_id);
    }

    fn uninstall(&self, instance_id: InstanceId, request_id: u32, _package: String) {
        self.refuse(instance_id, request_id);
    }
}

fn send(reply_tx: &mpsc::UnboundedSender<WidgetReply>, reply: WidgetReply) {
    if reply_tx.send(reply).is_err() {
        warn!("widget reply receiver gone; dropping a store reply");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::{InstallAnswer, InstallConfirmAnswer};

    #[test]
    fn a_package_only_the_next_firmware_carries_needs_the_firmware() {
        assert_eq!(
            install_status(Err(CatalogueChangeError::NotForThisFirmware)),
            WidgetInstallStatus::NeedsFirmware
        );
    }

    #[test]
    fn a_package_file_the_user_refused_reads_as_declined() {
        assert_eq!(
            file_install_status(&Err(WidgetInstallError::NotConfirmed)),
            WidgetInstallStatus::Declined
        );
    }

    #[test]
    fn a_package_file_of_an_installed_widget_is_refused_not_failed() {
        let installed = Err(WidgetInstallError::AlreadyInstalled {
            package_name: "widget-weather".to_owned(),
        });

        assert_eq!(
            file_install_status(&installed),
            WidgetInstallStatus::Unavailable
        );
    }

    #[test]
    fn a_held_profile_reads_as_busy() {
        assert_eq!(
            install_status(Err(CatalogueChangeError::Busy)),
            WidgetInstallStatus::Busy
        );
    }

    fn confirm() -> Arc<InstallConfirm> {
        let (_answers, rx) = mpsc::unbounded_channel();
        let compositor: Arc<dyn crate::compositor::Compositor> =
            Arc::new(crate::compositor::testing::RecordingCompositor::default());
        Arc::new(InstallConfirm::new(compositor, rx))
    }

    fn app(uid: u128) -> Requester {
        Requester {
            uid: uuid::Uuid::from_u128(uid),
            name: "App".to_owned(),
        }
    }

    #[test]
    fn a_repeated_errand_waits_for_the_running_one() {
        let errands = Errands::default();
        let instance = "app-store-1".to_owned();
        let _running = errands.start(&instance, Errand::Change);

        assert!(errands.start(&instance, Errand::Change).is_none());
    }

    #[test]
    fn a_finished_errand_lets_the_next_one_run() {
        let errands = Errands::default();
        let instance = "app-store-1".to_owned();
        drop(errands.start(&instance, Errand::Change));

        assert!(errands.start(&instance, Errand::Change).is_some());
    }

    #[test]
    fn a_running_errand_holds_back_no_other_errand_or_instance() {
        let errands = Errands::default();
        let _running = errands.start(&"app-store-1".to_owned(), Errand::Change);

        assert!(
            errands
                .start(&"app-store-1".to_owned(), Errand::List)
                .is_some()
                && errands
                    .start(&"app-store-2".to_owned(), Errand::Change)
                    .is_some()
        );
    }

    #[test]
    fn a_change_running_turns_the_next_one_away_busy() {
        let errands = Errands::default();
        let (reply_tx, mut replies) = mpsc::unbounded_channel();
        let instance = "app-store-1".to_owned();
        let _running = start_change(&errands, &reply_tx, &instance, 1);

        assert!(start_change(&errands, &reply_tx, &instance, 2).is_none());
        assert!(matches!(
            replies.try_recv(),
            Ok(WidgetReply::WidgetInstallStatus {
                request_id: 2,
                status: WidgetInstallStatus::Busy,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn an_unknown_requester_is_unavailable() {
        assert_eq!(
            take_turn(&confirm(), None).err(),
            Some(WidgetInstallStatus::Unavailable)
        );
    }

    #[tokio::test]
    async fn a_busy_prompt_reads_as_busy() {
        let confirm = confirm();
        let _held = take_turn(&confirm, Some(app(1))).expect("BUG: nothing holds the turn yet");

        assert_eq!(
            take_turn(&confirm, Some(app(2))).err(),
            Some(WidgetInstallStatus::Busy)
        );
    }

    /// An `InstallConfirm` on which `app(1)` was refused once, then refused with a block.
    async fn blocking_app() -> Arc<InstallConfirm> {
        let (answers, rx) = mpsc::unbounded_channel();
        let compositor: Arc<dyn crate::compositor::Compositor> =
            Arc::new(crate::compositor::testing::RecordingCompositor::default());
        let confirm = Arc::new(InstallConfirm::new(compositor, rx));
        for (request_id, answer) in [
            (1, InstallAnswer::Decline),
            (2, InstallAnswer::DeclineAndBlock),
        ] {
            let turn = take_turn(&confirm, Some(app(1))).expect("BUG: nothing is blocked yet");
            let asking = turn.ask(
                "Weather".to_owned(),
                WidgetChange::Install {
                    version: "1".to_owned(),
                    origin: InstallOrigin::Catalogue,
                },
            );
            let answering = async {
                tokio::task::yield_now().await;
                answers
                    .send(InstallConfirmAnswer { request_id, answer })
                    .expect("BUG: the router listens");
            };
            let (allowed, ()) = tokio::join!(asking, answering);
            assert!(!allowed);
        }
        confirm
    }

    fn weather() -> InstallableWidget {
        InstallableWidget {
            package_name: "widget-weather".to_owned(),
            uid: uuid::Uuid::from_u128(3).to_string(),
            version: "1.2.0".to_owned(),
            display_name: "Weather".to_owned(),
            subname: None,
            category: InstallableCategory::Unknown,
            description: None,
            icon: None,
            previews: Vec::new(),
            supported_viewports: Vec::new(),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_blocked_app_reads_as_blocked() {
        let confirm = blocking_app().await;

        assert_eq!(
            take_turn(&confirm, Some(app(1))).err(),
            Some(WidgetInstallStatus::Blocked)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_blocked_app_reads_no_catalogue() {
        let confirm = blocking_app().await;
        let read = std::sync::atomic::AtomicBool::new(false);

        let _ = reserve_listed(&confirm, Some(app(1)), async {
            read.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(weather())
        })
        .await;

        assert!(
            !read.load(std::sync::atomic::Ordering::SeqCst),
            "an app looping on requests while blocked must cost no catalogue read"
        );
    }

    #[tokio::test]
    async fn a_package_the_catalogue_lacks_is_unavailable() {
        let refused = reserve_listed(&confirm(), Some(app(1)), async {
            Err(WidgetInstallStatus::Unavailable)
        })
        .await;

        assert_eq!(refused.err(), Some(WidgetInstallStatus::Unavailable));
    }

    #[tokio::test]
    async fn listing_the_catalogue_holds_no_turn() {
        let confirm = confirm();
        let mut another_app = None;

        let _ = reserve_listed(&confirm, Some(app(1)), async {
            another_app = Some(take_turn(&confirm, Some(app(2))).err());
            Err(WidgetInstallStatus::Unavailable)
        })
        .await;

        assert_eq!(
            another_app,
            Some(None),
            "an app looping on a package nobody offers must not keep the others busy"
        );
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Removal {
        Scenes(uuid::Uuid),
        Package(String),
    }

    /// A profile holding [`WEATHER`], the widget [`weather_uid`] on 2 scenes,
    /// which `app(1)` asks to remove.
    struct FakeProfile {
        requester: std::sync::Mutex<Option<Requester>>,
        removable: Vec<String>,
        widget: Option<(uuid::Uuid, String)>,
        profile_held: bool,
        scene_removal: Result<(), CatalogueChangeError>,
        package_removal: Result<(), CatalogueChangeError>,
        lookups: std::sync::atomic::AtomicUsize,
        removals: std::sync::Mutex<Vec<Removal>>,
    }

    const WEATHER: &str = "widget-weather";

    fn weather_uid() -> uuid::Uuid {
        uuid::Uuid::from_u128(3)
    }

    impl Default for FakeProfile {
        fn default() -> Self {
            Self {
                requester: std::sync::Mutex::new(Some(app(1))),
                removable: vec![WEATHER.to_owned()],
                widget: Some((weather_uid(), "Weather".to_owned())),
                profile_held: false,
                scene_removal: Ok(()),
                package_removal: Ok(()),
                lookups: std::sync::atomic::AtomicUsize::new(0),
                removals: std::sync::Mutex::default(),
            }
        }
    }

    impl FakeProfile {
        fn removals(&self) -> Vec<Removal> {
            self.removals.lock().expect("BUG: removals lock").clone()
        }
    }

    impl WidgetRemoval for FakeProfile {
        async fn requester(&self, _instance_id: &InstanceId) -> Option<Requester> {
            self.requester.lock().expect("BUG: requester lock").clone()
        }

        async fn removable_packages(&self) -> Result<Vec<String>, CatalogueChangeError> {
            self.lookups
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(self.removable.clone())
        }

        fn installed_widget(&self, package: &str) -> Option<(uuid::Uuid, String)> {
            (package == WEATHER).then(|| self.widget.clone()).flatten()
        }

        async fn scenes_with_widget(&self, uid: uuid::Uuid) -> usize {
            if uid == weather_uid() { 2 } else { 0 }
        }

        async fn remove(
            &self,
            package: String,
            uid: Option<uuid::Uuid>,
        ) -> Result<(), CatalogueChangeError> {
            if self.profile_held {
                return Err(CatalogueChangeError::Busy);
            }
            if let Some(uid) = uid {
                let mut requester = self.requester.lock().expect("BUG: requester lock");
                if requester
                    .as_ref()
                    .is_some_and(|requester| requester.uid == uid)
                {
                    // The requester's own instance is stopped and leaves the config.
                    *requester = None;
                }
                self.removals
                    .lock()
                    .expect("BUG: removals lock")
                    .push(Removal::Scenes(uid));
                self.scene_removal?;
            }
            self.removals
                .lock()
                .expect("BUG: removals lock")
                .push(Removal::Package(package));
            self.package_removal
        }
    }

    struct Prompts {
        confirm: Arc<InstallConfirm>,
        compositor: Arc<crate::compositor::testing::RecordingCompositor>,
        answers: mpsc::UnboundedSender<InstallConfirmAnswer>,
    }

    impl Prompts {
        fn new() -> Self {
            let (answers, rx) = mpsc::unbounded_channel();
            let compositor = Arc::new(crate::compositor::testing::RecordingCompositor::default());
            let confirm = Arc::new(InstallConfirm::new(
                Arc::clone(&compositor) as Arc<dyn crate::compositor::Compositor>,
                rx,
            ));
            Self {
                confirm,
                compositor,
                answers,
            }
        }

        fn shown(&self) -> Vec<crate::compositor::InstallPrompt> {
            self.compositor
                .install_prompts
                .lock()
                .expect("BUG: install prompt lock")
                .clone()
        }

        /// Run an uninstall of `package`, giving `answer` to the prompt it shows, if any.
        async fn uninstall(
            &self,
            profile: &FakeProfile,
            package: &str,
            answer: Option<InstallAnswer>,
        ) -> Vec<WidgetInstallStatus> {
            let statuses = std::sync::Mutex::new(Vec::new());
            let instance_id = "instance-1".to_owned();
            let uninstalling = uninstall(
                profile,
                &self.confirm,
                |status| statuses.lock().expect("BUG: statuses lock").push(status),
                &instance_id,
                package.to_owned(),
            );
            let answering = async {
                let Some(answer) = answer else {
                    return;
                };
                let request_id = loop {
                    if let Some(prompt) = self.shown().first() {
                        break prompt.request_id;
                    }
                    tokio::task::yield_now().await;
                };
                self.answers
                    .send(InstallConfirmAnswer { request_id, answer })
                    .expect("BUG: the router listens");
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(uninstalling, answering)
            })
            .await
            .expect("BUG: an uninstall must finish once its prompt is answered");
            statuses.into_inner().expect("BUG: statuses lock")
        }
    }

    #[tokio::test]
    async fn uninstalling_removes_scenes_then_the_package() {
        let profile = FakeProfile::default();

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (statuses, profile.removals()),
            (
                vec![
                    WidgetInstallStatus::Accepted,
                    WidgetInstallStatus::Succeeded
                ],
                vec![
                    Removal::Scenes(weather_uid()),
                    Removal::Package(WEATHER.to_owned())
                ],
            ),
            "a scene left holding a removed widget would show nothing"
        );
    }

    #[tokio::test]
    async fn the_prompt_names_the_widget_and_counts_its_scenes() {
        let prompts = Prompts::new();

        prompts
            .uninstall(
                &FakeProfile::default(),
                WEATHER,
                Some(InstallAnswer::Decline),
            )
            .await;

        let shown = prompts.shown();
        assert_eq!(
            (shown[0].name.as_str(), &shown[0].change),
            ("Weather", &WidgetChange::Uninstall { scenes: 2 })
        );
    }

    #[tokio::test]
    async fn a_package_no_widget_shows_is_removed_under_its_own_name() {
        let profile = FakeProfile {
            widget: None,
            ..FakeProfile::default()
        };
        let prompts = Prompts::new();

        let statuses = prompts
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (
                statuses.last(),
                prompts.shown()[0].name.as_str(),
                profile.removals()
            ),
            (
                Some(&WidgetInstallStatus::Succeeded),
                WEATHER,
                vec![Removal::Package(WEATHER.to_owned())]
            )
        );
    }

    #[tokio::test]
    async fn a_declined_uninstall_removes_nothing() {
        let profile = FakeProfile::default();

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Decline))
            .await;

        assert_eq!(
            (statuses, profile.removals()),
            (
                vec![WidgetInstallStatus::Accepted, WidgetInstallStatus::Declined],
                Vec::new()
            )
        );
    }

    #[tokio::test]
    async fn an_unremovable_package_is_never_prompted() {
        let prompts = Prompts::new();
        let profile = FakeProfile::default();

        let statuses = [
            prompts.uninstall(&profile, "core", None).await,
            prompts.uninstall(&profile, "widget-unknown", None).await,
        ];

        assert_eq!(
            (statuses, prompts.shown().len()),
            (
                [
                    vec![WidgetInstallStatus::Unavailable],
                    vec![WidgetInstallStatus::Unavailable]
                ],
                0
            )
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_blocked_app_cannot_uninstall() {
        let prompts = Prompts {
            confirm: blocking_app().await,
            ..Prompts::new()
        };
        let profile = FakeProfile::default();

        let statuses = prompts.uninstall(&profile, WEATHER, None).await;

        assert_eq!(
            (
                statuses,
                profile.lookups.load(std::sync::atomic::Ordering::SeqCst)
            ),
            (vec![WidgetInstallStatus::Blocked], 0),
            "an app looping on requests while blocked must cost no profile read"
        );
    }

    #[tokio::test]
    async fn uninstall_waits_its_turn() {
        let prompts = Prompts::new();
        let _standing =
            take_turn(&prompts.confirm, Some(app(9))).expect("BUG: nothing holds the turn yet");

        let statuses = prompts
            .uninstall(&FakeProfile::default(), WEATHER, None)
            .await;

        assert_eq!(statuses, vec![WidgetInstallStatus::Busy]);
    }

    #[tokio::test]
    async fn a_widget_can_remove_itself() {
        let profile = FakeProfile {
            requester: std::sync::Mutex::new(Some(Requester {
                uid: weather_uid(),
                name: "Weather".to_owned(),
            })),
            ..FakeProfile::default()
        };

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (statuses.last(), profile.removals().last()),
            (
                Some(&WidgetInstallStatus::Succeeded),
                Some(&Removal::Package(WEATHER.to_owned()))
            ),
            "the package must go once the requester itself is stopped"
        );
    }

    #[tokio::test]
    async fn a_failed_removal_reports_failed() {
        let profile = FakeProfile {
            package_removal: Err(CatalogueChangeError::Failed),
            ..FakeProfile::default()
        };

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (statuses, profile.removals().first()),
            (
                vec![WidgetInstallStatus::Accepted, WidgetInstallStatus::Failed],
                Some(&Removal::Scenes(weather_uid()))
            )
        );
    }

    #[tokio::test]
    async fn a_failed_scene_removal_keeps_the_package() {
        let profile = FakeProfile {
            scene_removal: Err(CatalogueChangeError::Failed),
            ..FakeProfile::default()
        };

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (statuses, profile.removals()),
            (
                vec![WidgetInstallStatus::Accepted, WidgetInstallStatus::Failed],
                vec![Removal::Scenes(weather_uid())]
            ),
            "a package removed under scenes still holding it would leave them showing nothing"
        );
    }

    #[tokio::test]
    async fn busy_scenes_read_as_busy_and_keep_the_package() {
        let profile = FakeProfile {
            scene_removal: Err(CatalogueChangeError::Busy),
            ..FakeProfile::default()
        };

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (statuses, profile.removals()),
            (
                vec![WidgetInstallStatus::Accepted, WidgetInstallStatus::Busy],
                vec![Removal::Scenes(weather_uid())]
            )
        );
    }

    #[tokio::test]
    async fn a_held_profile_reads_as_busy_and_keeps_the_scenes() {
        let profile = FakeProfile {
            profile_held: true,
            ..FakeProfile::default()
        };

        let statuses = Prompts::new()
            .uninstall(&profile, WEATHER, Some(InstallAnswer::Accept))
            .await;

        assert_eq!(
            (statuses, profile.removals()),
            (
                vec![WidgetInstallStatus::Accepted, WidgetInstallStatus::Busy],
                Vec::new()
            )
        );
    }

    #[test]
    fn a_package_gone_before_its_removal_reads_as_unavailable() {
        assert_eq!(
            uninstall_status(Err(CatalogueChangeError::NotInstalled)),
            WidgetInstallStatus::Unavailable
        );
    }

    fn installed_summary(package: &str) -> Option<(String, String)> {
        (package == "widget-uploaded").then(|| ("Uploaded".to_owned(), "0.3.1".to_owned()))
    }

    #[test]
    fn an_uploaded_widget_is_listed_as_installed() {
        let entries = uploaded_entries(
            &["widget-weather".to_owned()],
            vec!["widget-weather".to_owned(), "widget-uploaded".to_owned()],
            installed_summary,
        );

        assert_eq!(
            entries,
            vec![InstallableWidgetEntry {
                package: "widget-uploaded".to_owned(),
                name: "Uploaded".to_owned(),
                description: String::new(),
                category: String::new(),
                version: "0.3.1".to_owned(),
                installed: true,
            }]
        );
    }

    #[test]
    fn an_uploaded_widget_the_registry_lacks_is_listed_under_its_package() {
        let entries = uploaded_entries(&[], vec!["widget-orphan".to_owned()], installed_summary);

        assert_eq!(
            entries.first().map(|entry| entry.name.as_str()),
            Some("widget-orphan")
        );
    }
}
