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

//! Lets a widget browse the signed catalogue and, once the user allows it, install from it.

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
use crate::compositor::{InstallOrigin, InstanceId, WidgetReply};
use crate::installable_widgets::{InstallableCategory, InstallableWidget};
use crate::system_upgrade::{CatalogueChangeError, SystemUpgradeError, SystemUpgradeService};
use crate::web::SceneManagementService;

pub(crate) trait WidgetStore: Send + Sync {
    /// Answers with one `WidgetReply::InstallableWidgets`,
    /// which may also answer the instance's other lists asked meanwhile.
    fn list(&self, instance_id: InstanceId);

    /// Answers with `WidgetReply::WidgetInstallStatus` replies under `request_id`.
    fn install(&self, instance_id: InstanceId, request_id: u32, package: String);

    /// Answers like [`WidgetStore::install`].
    fn install_file(&self, instance_id: InstanceId, request_id: u32, package: PackageFile);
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
        let reply_tx = self.reply_tx.clone();
        tokio::spawn(async move {
            let _running = running;
            let widgets = match service.list_catalogue_widgets().await {
                Ok(widgets) => widgets
                    .into_iter()
                    .map(|(widget, installed)| entry(widget, installed))
                    .collect(),
                Err(error) => {
                    warn!(%error, widget = %instance_id, "listing catalogue widgets failed");
                    Vec::new()
                }
            };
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
        let Some(running) = start_install(&self.running, &self.reply_tx, &instance_id, request_id)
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
                    listed.version,
                    InstallOrigin::Catalogue,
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
        let Some(running) = start_install(&self.running, &self.reply_tx, &instance_id, request_id)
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
                            preview.version,
                            InstallOrigin::PackageFile,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Errand {
    List,
    Install,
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

/// Holds the instance's one install, catalogue or package file, until the guard drops,
/// or answers `request_id` busy while another runs.
fn start_install(
    running: &Errands,
    reply_tx: &mpsc::UnboundedSender<WidgetReply>,
    instance_id: &InstanceId,
    request_id: u32,
) -> Option<RunningErrand> {
    let started = running.start(instance_id, Errand::Install);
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
        Err(CatalogueChangeError::Failed) => WidgetInstallStatus::Failed,
    }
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
        let _running = errands.start(&instance, Errand::Install);

        assert!(errands.start(&instance, Errand::Install).is_none());
    }

    #[test]
    fn a_finished_errand_lets_the_next_one_run() {
        let errands = Errands::default();
        let instance = "app-store-1".to_owned();
        drop(errands.start(&instance, Errand::Install));

        assert!(errands.start(&instance, Errand::Install).is_some());
    }

    #[test]
    fn a_running_errand_holds_back_no_other_errand_or_instance() {
        let errands = Errands::default();
        let _running = errands.start(&"app-store-1".to_owned(), Errand::Install);

        assert!(
            errands
                .start(&"app-store-1".to_owned(), Errand::List)
                .is_some()
                && errands
                    .start(&"app-store-2".to_owned(), Errand::Install)
                    .is_some()
        );
    }

    #[test]
    fn an_install_running_turns_the_next_one_away_busy() {
        let errands = Errands::default();
        let (reply_tx, mut replies) = mpsc::unbounded_channel();
        let instance = "app-store-1".to_owned();
        let _running = start_install(&errands, &reply_tx, &instance, 1);

        assert!(start_install(&errands, &reply_tx, &instance, 2).is_none());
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
                "1".to_owned(),
                InstallOrigin::Catalogue,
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
}
