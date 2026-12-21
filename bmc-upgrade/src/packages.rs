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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::widget_package::{
    FolderClash, UPLOAD_DEADLINE_MINS, WidgetPackageError, WidgetUpload, shown,
};
use bmc_nix::store::{ESTIMATE_TIMEOUT, StoreCommandError};
use tracing::{info, warn};

pub use bmc_upgrade_types::{
    InstallablePackage, PackageChange as SystemPackageChange, PackagesPreview,
};

mod widget_install;

pub use widget_install::{SavedUpload, StagingArea, StagingDir, package_error};
use widget_install::{StagedUpload, blocking, install_outcome};

/// Package-index fetches run under the upgrade run gate: a hung index
/// server must time out instead of wedging every check/start in
/// `UpgradeInProgress`.
const INDEX_FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// A widget install waits this long for another writer of the profile,
/// such as the CLI, while it holds the upgrade run gate.
const PROFILE_LOCK_TIMEOUT: Duration = Duration::from_mins(1);

#[derive(Clone, Debug)]
pub struct NixUpgradeConfig {
    pub servers_config_path: PathBuf,
    pub gc_config_path: PathBuf,
    pub profile_dir: PathBuf,
    /// Where an uploaded archive unpacks before the store takes it; on the
    /// store's filesystem, since tmpfs would hold it in RAM.
    /// Removed before every upload, so nothing else may live in it.
    pub staging_dir: PathBuf,
    pub hooks_dir: String,
    pub hooks_override_path: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug)]
pub enum EstimateMode {
    Estimate,
    Skip,
}

#[derive(Debug)]
pub enum PackageProbe {
    Available(crate::offers::PackageOffer),
    /// All package preconditions succeeded and the plan is empty.
    UpToDate,
    /// The package check could not produce a trustworthy answer.
    Failed(PackageProbeError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageProbeError {
    NoEnabledServers,
    ServersConfigUnavailable(String),
    IndexFetchFailed(String),
    IndexUnusable(String),
    NoFeedEntry {
        firmware: String,
    },
    ManifestReadFailed(String),
    PlanFailed(PackagePlanFailure),
    Unrealizable(String),
    InstallTargetUnavailable {
        package: String,
    },
    /// Servers tied on version and priority offer different builds of the package.
    InstallTargetAmbiguous {
        package: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackagePlanFailure {
    MissingSystemPackages { names: Vec<String> },
    Other(String),
}

impl PackageProbeError {
    /// Only a transient index fetch is worth an autoupgrade retry.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::IndexFetchFailed(_))
    }
}

impl std::fmt::Display for PackageProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoEnabledServers => write!(f, "no enabled package servers are configured"),
            Self::ServersConfigUnavailable(_) => {
                write!(f, "package server configuration is unavailable")
            }
            Self::IndexFetchFailed(msg) => write!(f, "package index fetch failed: {msg}"),
            Self::IndexUnusable(msg) => write!(f, "package index is unusable: {msg}"),
            Self::NoFeedEntry { firmware } => {
                write!(f, "no package feed entry for BOS version '{firmware}'")
            }
            Self::ManifestReadFailed(msg) => write!(f, "package manifest could not be read: {msg}"),
            Self::PlanFailed(failure) => write!(f, "{failure}"),
            Self::Unrealizable(paths) => {
                write!(
                    f,
                    "package upgrade cannot be realized; no substituter provides: {paths}"
                )
            }
            Self::InstallTargetUnavailable { package } => {
                write!(f, "requested package '{package}' is unavailable")
            }
            Self::InstallTargetAmbiguous { package } => {
                write!(
                    f,
                    "requested package '{package}' is ambiguous across package servers"
                )
            }
        }
    }
}

impl std::error::Error for PackageProbeError {}

/// Classify a dry-run estimate failure. An unsubstitutable store path means
/// the upgrade could never realize, so the probe must fail loud instead of
/// offering a doomed upgrade. Every other estimate failure is transient — a
/// dead substituter, a killed dry-run, an unparsed summary — and only costs
/// the optional download-size preview.
fn unrealizable_estimate(err: &bmc_nix::store::StorePathError) -> Option<String> {
    match err {
        bmc_nix::store::StorePathError::UnsubstitutablePaths { paths } => Some(paths.join(", ")),
        bmc_nix::store::StorePathError::CheckValidityFailed(_)
        | bmc_nix::store::StorePathError::MissingStorePath { .. }
        | bmc_nix::store::StorePathError::RealiseFailed(_)
        | bmc_nix::store::StorePathError::RealiseExited { .. }
        | bmc_nix::store::StorePathError::EstimateFailed(_)
        | bmc_nix::store::StorePathError::EstimateExited { .. }
        | bmc_nix::store::StorePathError::EstimateSummaryUnparsed { .. } => None,
    }
}

impl std::fmt::Display for PackagePlanFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingSystemPackages { names } => {
                let (noun, verb) = if names.len() == 1 {
                    ("package", "is")
                } else {
                    ("packages", "are")
                };
                let quoted: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
                let list = match quoted.as_slice() {
                    [] => String::new(),
                    [single] => single.clone(),
                    [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
                };
                write!(
                    f,
                    "package source is incomplete; required system {noun} {list} {verb} missing"
                )
            }
            Self::Other(msg) => write!(f, "package upgrade plan failed: {msg}"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("resolving requested packages failed")]
    Resolve(#[source] PackageProbeError),
    #[error("installing packages failed")]
    Install(#[source] bmc_nix::upgrade::InstallError),
    #[error("another package change kept the profile locked")]
    ProfileBusy,
    #[error("{0}")]
    Failed(String),
}

/// A package the index offers, installed or not.
#[derive(Clone, Debug)]
pub struct CataloguePackage {
    pub package: InstallablePackage,
    pub installed: bool,
}

/// How an uploaded widget package ended up in the profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WidgetInstallOutcome {
    Installed,
    Replaced {
        previous_version: String,
    },
    /// The same version was in the profile with different contents.
    Reinstalled,
    /// The same version at the same store path was already in the profile.
    AlreadyInstalled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledWidget {
    pub package_name: String,
    pub uid: uuid::Uuid,
    pub display_name: String,
    pub version: String,
    pub outcome: WidgetInstallOutcome,
}

#[derive(Debug, thiserror::Error)]
#[cfg_attr(
    feature = "test-support",
    derive(strum::EnumDiscriminants),
    strum_discriminants(derive(strum::EnumIter))
)]
pub enum WidgetInstallError {
    #[error("{0}")]
    Rejected(#[source] WidgetPackageError),
    #[error(
        "{} {} is installed; uploading the older {} would downgrade it",
        shown(.package_name),
        shown(.installed),
        shown(.uploaded)
    )]
    Downgrade {
        package_name: String,
        installed: String,
        uploaded: String,
    },
    #[error("{} cannot be installed next to {installed}: only one of them would show", .uploaded.display())]
    FolderTaken {
        uploaded: PathBuf,
        installed: FolderClash,
    },
    #[error(
        "{} has the uid of the installed widget {}: only one of them would show",
        .uploaded.display(),
        .installed.display()
    )]
    UidTaken {
        uploaded: PathBuf,
        installed: PathBuf,
    },
    #[error("upload did not finish within {UPLOAD_DEADLINE_MINS} minutes")]
    UploadStalled,
    #[error("another package change kept the profile locked")]
    ProfileBusy,
    #[error("the upload ended before the archive was complete")]
    UploadAborted,
    #[error("reading the installed packages failed: {0}")]
    ReadProfile(#[source] bmc_nix::manifest::ReadManifestError),
    #[error("staging the widget package failed: {0}")]
    Staging(#[source] std::io::Error),
    #[error("importing the widget package into the store failed: {0}")]
    Store(#[source] StoreCommandError),
    #[error("installing the widget package failed: {0}")]
    Install(#[source] bmc_nix::upgrade::InstallError),
    #[error("{} is installed; only the web app may replace it", shown(.package_name))]
    AlreadyInstalled { package_name: String },
    #[error("the install was not allowed")]
    NotConfirmed,
    #[error("{0}")]
    Failed(String),
}

pub type PackageGcOutcome = bmc_nix::gc::ProfileGcOutcome;
pub type PackageGcRequest = bmc_nix::gc::GcRequest;

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum PackageGcError {
    #[error("failed to read gc configuration: {0}")]
    ConfigRead(String),
    #[error("failed to parse gc configuration: {0}")]
    ConfigParse(String),
    /// Cleanup removed entries and the run then failed before a sweep
    /// completed, so the next run must sweep unconditionally.
    #[error("garbage collection failed after removing {removed} profile entries: {message}")]
    UnsweptRemovals { removed: usize, message: String },
    #[error("garbage collection failed: {0}")]
    Operational(String),
}

impl PackageGcError {
    /// Entries removed that no completed sweep accounted for.
    #[must_use]
    pub fn unswept_removals(&self) -> usize {
        match self {
            Self::ConfigRead(_) | Self::ConfigParse(_) | Self::Operational(_) => 0,
            Self::UnsweptRemovals { removed, .. } => *removed,
        }
    }
}

/// Mockability seam for the package half of system upgrades: probing for
/// available package changes and applying them.
#[async_trait::async_trait]
pub trait PackageBackend: Send + Sync + std::fmt::Debug + 'static {
    async fn gc(&self, request: PackageGcRequest) -> Result<PackageGcOutcome, PackageGcError>;
    async fn probe(
        &self,
        firmware: Option<&str>,
        estimate: EstimateMode,
        install: &[String],
    ) -> PackageProbe;
    async fn apply(
        &self,
        merged: bmc_nix::types::MergedIndex,
        install: Vec<String>,
        progress: Arc<dyn bmc_nix::upgrade::UpgradeProgress>,
    ) -> Result<(), ApplyError>;
    async fn list_installable_packages(
        &self,
        firmware: Option<&str>,
    ) -> Result<Vec<InstallablePackage>, PackageProbeError>;
    /// Every package the index for `firmware` offers, each with whether it is installed.
    /// A backend that cannot read the profile lists each one as not installed.
    async fn list_catalogue_packages(
        &self,
        firmware: Option<&str>,
    ) -> Result<Vec<CataloguePackage>, PackageProbeError> {
        Ok(self
            .list_installable_packages(firmware)
            .await?
            .into_iter()
            .map(|package| CataloguePackage {
                package,
                installed: false,
            })
            .collect())
    }
    /// Add `install` from the index for `firmware`, leaving every installed package as it is.
    async fn install_packages(
        &self,
        _firmware: Option<&str>,
        _install: &[String],
    ) -> Result<(), ApplyError> {
        Err(ApplyError::Failed(
            "this backend installs only through an upgrade".to_owned(),
        ))
    }
    /// Remove `remove` from the profile, leaving every other installed package as it is,
    /// and record them as removed by the user, so no auto-install adds them back.
    async fn remove_packages(&self, _remove: &[String]) -> Result<(), ApplyError> {
        Err(ApplyError::Failed(
            "this backend removes no packages".to_owned(),
        ))
    }
    /// Installed widget packages a user may remove, any not installed by the system:
    /// category `widget`, or no category and a widget package's name,
    /// as a package added outside the catalogue has.
    /// A backend that cannot read the profile lists none.
    async fn removable_widget_packages(&self) -> Result<Vec<String>, PackageProbeError> {
        Ok(Vec::new())
    }
    /// Validate an uploaded widget archive and install it into the profile.
    /// A rejected or failed upload leaves the profile as it was,
    /// unless undoing a failed activation fails as well.
    /// Calls must not overlap: each one starts by clearing the staging dir.
    async fn install_widget_package(
        &self,
        upload: WidgetUpload,
    ) -> Result<InstalledWidget, WidgetInstallError>;
    /// Free bytes on the filesystem holding the package store.
    fn store_free_bytes(&self) -> std::io::Result<u64>;
}

/// The nix-backed [`PackageBackend`]: fetches package indexes over HTTP,
/// reads the profile manifest, and applies profile changes through
/// `bmc-nix`.
#[derive(Debug)]
pub struct PackageUpgrader<N = bmc_nix::store::Nix> {
    config: NixUpgradeConfig,
    client: reqwest::Client,
    /// Estimates dry-run realization. The default shells out to `nix-store`;
    /// tests inject a stub to drive the probe's estimate-routing branches
    /// (transient error keeps offering, unsubstitutable paths fail the probe).
    nix: N,
    profile_lock_timeout: Duration,
    staging: widget_install::StagingArea,
    /// What running widget installs may still write, summed.
    space_claims: Arc<std::sync::Mutex<u64>>,
}

impl PackageUpgrader {
    #[must_use]
    pub fn new(config: NixUpgradeConfig) -> Self {
        Self::with_store(config, bmc_nix::store::Nix)
    }
}

impl<N> PackageUpgrader<N> {
    fn with_store(config: NixUpgradeConfig, nix: N) -> Self {
        let client = reqwest::Client::builder()
            .timeout(INDEX_FETCH_TIMEOUT)
            .build()
            .expect("BUG: client builder failed");
        Self {
            staging: widget_install::StagingArea::new(config.staging_dir.clone()),
            space_claims: Arc::default(),
            config,
            client,
            nix,
            profile_lock_timeout: PROFILE_LOCK_TIMEOUT,
        }
    }

    /// Adds whichever of `add` the profile lacks, leaving installed packages as they are.
    /// The profile is read under the change's own lock,
    /// so a package another writer installed meanwhile is skipped, not replaced.
    /// Passing no merged index is what keeps the rest:
    /// with one, every installed package would move to the index's build too.
    async fn add_packages(&self, add: &[bmc_nix::types::ResolvedPackage]) -> Result<(), ApplyError>
    where
        N: bmc_nix::store::StoreOperations,
    {
        let lock = bmc_nix::profile::lock_profile_with_timeout(
            &self.config.profile_dir,
            self.profile_lock_timeout,
        )
        .await
        .map_err(|error| ApplyError::Install(bmc_nix::upgrade::InstallError::Lock(error)))?
        .ok_or(ApplyError::ProfileBusy)?;
        let names: Vec<String> = add.iter().map(|package| package.name.clone()).collect();
        self.forget_removed(&lock, &names);
        let installed = bmc_nix::manifest::read_base_manifest(&self.config.profile_dir)
            .map_err(|error| ApplyError::Install(error.into()))?;
        let missing: Vec<_> = add
            .iter()
            .filter(|package| !installed.packages.contains_key(&package.name))
            .cloned()
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        bmc_nix::upgrade::apply_locked_profile_change(
            &lock,
            &self.nix,
            &self.config.profile_dir,
            Some(installed),
            None,
            &missing,
            bmc_nix::manifest::DowngradePolicy::KeepInstalled,
            &[],
            bmc_nix::upgrade::ActivationMode::Activate,
            None,
            None,
            &self.config.hooks_dir,
            self.config.hooks_override_path.as_deref(),
        )
        .await
        .map(|_| ())
        .map_err(ApplyError::Install)
    }

    /// Lets the auto-install add `packages` again, logging a record it cannot change.
    fn forget_removed(&self, lock: &bmc_nix::profile::ProfileLock, packages: &[String]) {
        if let Err(error) =
            bmc_nix::removed_by_user::forget_removed(lock, &self.config.profile_dir, packages)
        {
            warn!(%error, ?packages, "Cannot clear the record of removed packages");
        }
    }

    fn read_profile_manifest(&self) -> Result<bmc_nix::types::Manifest, PackageProbeError> {
        match bmc_nix::manifest::read_current_manifest(&self.config.profile_dir) {
            Ok(manifest) => Ok(manifest),
            Err(bmc_nix::manifest::ReadManifestError::CurrentNotFound { .. }) => {
                bmc_nix::manifest::read_latest_manifest(&self.config.profile_dir).map_err(|err| {
                    warn!(error = %err, "Failed to read the profile manifest");
                    PackageProbeError::ManifestReadFailed(err.to_string())
                })
            }
            Err(err) => {
                warn!(error = %err, "Failed to read the profile manifest");
                Err(PackageProbeError::ManifestReadFailed(err.to_string()))
            }
        }
    }

    /// Fetch merged indexes and the current manifest, falling back to the latest manifest.
    /// Scope feeds to the explicit target firmware when supplied,
    /// otherwise read the running firmware only if an enabled feed needs it.
    /// Direct index servers need no firmware scope or local version file.
    async fn fetch_index_and_manifest(
        &self,
        firmware: Option<&str>,
    ) -> Result<(bmc_nix::types::MergedIndex, bmc_nix::types::Manifest), PackageProbeError> {
        // Same convention as the CLI: the read-only shipped default lives
        // next to the runtime config under a literal ".default" suffix.
        let default_path = {
            let mut derived = self.config.servers_config_path.as_os_str().to_owned();
            derived.push(".default");
            PathBuf::from(derived)
        };
        let config = bmc_nix::servers_config::load_servers_config(
            &self.config.servers_config_path,
            &default_path,
        )
        .map_err(|err| {
            warn!(error = %err, "Servers config unavailable");
            PackageProbeError::ServersConfigUnavailable(err.to_string())
        })?;
        let servers = config.servers;

        if !servers.iter().any(|server| server.enabled) {
            warn!("No enabled package servers");
            return Err(PackageProbeError::NoEnabledServers);
        }

        let firmware_scope = if let Some(version) = firmware {
            Some(version.to_owned())
        } else if servers.iter().any(|server| {
            server.enabled && matches!(server.source, bmc_nix::types::ServerSource::Feed { .. })
        }) {
            let version = std::fs::read_to_string("/etc/bos_version").map_err(|err| {
                warn!(error = %err, "Cannot read the BOS version for feed resolution");
                PackageProbeError::IndexUnusable(format!(
                    "failed to read the BOS version from /etc/bos_version: {err}"
                ))
            })?;
            Some(version.trim().to_owned())
        } else {
            None
        };

        let merged = match bmc_nix::index::fetch_and_merge_indexes(
            &self.client,
            &servers,
            &[],
            firmware_scope.as_deref(),
        )
        .await
        {
            Ok(merged) => merged,
            Err(err @ bmc_nix::index::FetchIndexesError::Fetch { .. }) => {
                warn!(error = %err, "Package index fetch failed");
                return Err(PackageProbeError::IndexFetchFailed(err.to_string()));
            }
            Err(
                ref err @ bmc_nix::index::FetchIndexesError::FeedResolution {
                    ref firmware,
                    source: bmc_nix::feed::FeedError::MissingEntry { .. },
                    ..
                },
            ) => {
                warn!(error = %err, "Package feed has no entry for the firmware");
                return Err(PackageProbeError::NoFeedEntry {
                    firmware: firmware.clone(),
                });
            }
            Err(err) => {
                warn!(error = %err, "Package index unusable");
                return Err(PackageProbeError::IndexUnusable(err.to_string()));
            }
        };

        let base = self.read_profile_manifest()?;

        Ok((merged, base))
    }
}

#[async_trait::async_trait]
impl<N: bmc_nix::store::StoreOperations> PackageBackend for PackageUpgrader<N> {
    async fn gc(&self, request: PackageGcRequest) -> Result<PackageGcOutcome, PackageGcError> {
        // Loaded per call, so a retention policy edit applies to the next
        // collection without a restart.
        let config =
            bmc_nix::gc::load_gc_config(&self.config.gc_config_path).map_err(|err| match err {
                bmc_nix::gc::LoadGcConfigError::Read { .. } => {
                    PackageGcError::ConfigRead(err.to_string())
                }
                bmc_nix::gc::LoadGcConfigError::Parse { .. } => {
                    PackageGcError::ConfigParse(err.to_string())
                }
            })?;

        bmc_nix::gc::collect_profile_garbage(
            &self.nix,
            &self.config.profile_dir,
            &config,
            request,
            None,
        )
        .await
        .map_err(|err| {
            let removed = err.unswept_removals();
            let message = err.to_string();
            if removed > 0 {
                PackageGcError::UnsweptRemovals { removed, message }
            } else {
                PackageGcError::Operational(message)
            }
        })
    }

    async fn probe(
        &self,
        firmware: Option<&str>,
        estimate: EstimateMode,
        install: &[String],
    ) -> PackageProbe {
        let (merged, base) = match self.fetch_index_and_manifest(firmware).await {
            Ok(pair) => pair,
            Err(err) => return PackageProbe::Failed(err),
        };

        let installs = match resolve_installs(&merged, install) {
            Ok(installs) => installs,
            Err(err) => return PackageProbe::Failed(err),
        };

        let plan = match bmc_nix::manifest::compute_upgrade_plan(
            &base,
            Some(&merged),
            &installs,
            bmc_nix::manifest::DowngradePolicy::KeepInstalled,
            &[],
        ) {
            Ok(plan) => plan,
            Err(bmc_nix::manifest::ComputeUpgradePlanError::MissingSystemPackages { names }) => {
                warn!(
                    ?names,
                    "Package plan failed: missing required system packages"
                );
                return PackageProbe::Failed(PackageProbeError::PlanFailed(
                    PackagePlanFailure::MissingSystemPackages { names },
                ));
            }
            Err(err) => {
                warn!(error = %err, "Failed to plan the package upgrade");
                return PackageProbe::Failed(PackageProbeError::PlanFailed(
                    PackagePlanFailure::Other(err.to_string()),
                ));
            }
        };

        if plan.changed.is_empty() && plan.added.is_empty() && plan.removed.is_empty() {
            info!("Packages are up to date");
            return PackageProbe::UpToDate;
        }

        let realize_estimate = match estimate {
            EstimateMode::Estimate => {
                match tokio::time::timeout(
                    ESTIMATE_TIMEOUT,
                    self.nix.estimate_realization(&plan.packages),
                )
                .await
                {
                    Ok(Ok(realize_estimate)) => Some(realize_estimate),
                    Ok(Err(err)) => {
                        if let Some(paths) = unrealizable_estimate(&err) {
                            warn!(%paths, "Package upgrade requires unsubstitutable store paths");
                            return PackageProbe::Failed(PackageProbeError::Unrealizable(paths));
                        }
                        warn!(error = %err, "Failed to estimate the package download size");
                        None
                    }
                    Err(_) => {
                        warn!(
                            timeout_secs = ESTIMATE_TIMEOUT.as_secs(),
                            "Package download size estimate timed out"
                        );
                        None
                    }
                }
            }
            EstimateMode::Skip => None,
        };

        PackageProbe::Available(crate::offers::PackageOffer {
            index: merged,
            manifest: base,
            preview: build_packages_preview(&plan, realize_estimate),
        })
    }

    async fn apply(
        &self,
        merged: bmc_nix::types::MergedIndex,
        install: Vec<String>,
        progress: Arc<dyn bmc_nix::upgrade::UpgradeProgress>,
    ) -> Result<(), ApplyError> {
        // Unlike the probe estimate (ESTIMATE_TIMEOUT) and the firmware path
        // (DOWNLOAD_IDLE_TIMEOUT), the real realization has no tokio deadline
        // by design: a slow substituter on a large upgrade is legitimate and a
        // wall-clock cap would kill it. nix's own `stalled-download-timeout`
        // plus `kill_on_drop(true)` on the child bound a genuinely stuck fetch.
        let installs = resolve_installs(&merged, &install).map_err(ApplyError::Resolve)?;
        bmc_nix::upgrade::apply_profile_change(
            &self.nix,
            &self.config.profile_dir,
            None, // base manifest is re-read under the profile lock
            Some(&merged),
            &installs,
            bmc_nix::manifest::DowngradePolicy::KeepInstalled,
            &[],
            bmc_nix::upgrade::ActivationMode::Activate,
            None, // GC is disabled on the packages path
            Some(progress.as_ref()),
            &self.config.hooks_dir,
            self.config.hooks_override_path.as_deref(),
        )
        .await
        .map(|_| ())
        .map_err(ApplyError::Install)
    }

    async fn list_installable_packages(
        &self,
        firmware: Option<&str>,
    ) -> Result<Vec<InstallablePackage>, PackageProbeError> {
        let (merged, base) = self.fetch_index_and_manifest(firmware).await?;
        let installed = base.packages.keys().cloned().collect();
        Ok(installable_packages_from(&merged, &installed))
    }

    async fn list_catalogue_packages(
        &self,
        firmware: Option<&str>,
    ) -> Result<Vec<CataloguePackage>, PackageProbeError> {
        let (merged, base) = self.fetch_index_and_manifest(firmware).await?;
        Ok(
            installable_packages_from(&merged, &std::collections::BTreeSet::new())
                .into_iter()
                .map(|package| CataloguePackage {
                    installed: base.packages.contains_key(&package.name),
                    package,
                })
                .collect(),
        )
    }

    async fn install_packages(
        &self,
        firmware: Option<&str>,
        install: &[String],
    ) -> Result<(), ApplyError> {
        let (merged, _) = self
            .fetch_index_and_manifest(firmware)
            .await
            .map_err(|error| ApplyError::Failed(error.to_string()))?;
        let installs = resolve_installs(&merged, install).map_err(ApplyError::Resolve)?;
        self.add_packages(&installs).await
    }

    async fn remove_packages(&self, remove: &[String]) -> Result<(), ApplyError> {
        let lock = bmc_nix::profile::lock_profile_with_timeout(
            &self.config.profile_dir,
            self.profile_lock_timeout,
        )
        .await
        .map_err(|error| ApplyError::Install(bmc_nix::upgrade::InstallError::Lock(error)))?
        .ok_or(ApplyError::ProfileBusy)?;
        let already_removed = bmc_nix::removed_by_user::removed_by_user(&self.config.profile_dir);
        let newly_removed: Vec<String> = remove
            .iter()
            .filter(|package| !already_removed.contains(*package))
            .cloned()
            .collect();
        // Recorded before the activation that registers the auto-install,
        // which waits for this lock and then reads the record.
        if let Err(error) =
            bmc_nix::removed_by_user::record_removed(&lock, &self.config.profile_dir, remove)
        {
            warn!(%error, ?remove, "Cannot record the removal; the auto-install may add the packages back");
        }
        let result = bmc_nix::upgrade::apply_locked_profile_change(
            &lock,
            &self.nix,
            &self.config.profile_dir,
            None,
            None,
            &[],
            bmc_nix::manifest::DowngradePolicy::KeepInstalled,
            remove,
            bmc_nix::upgrade::ActivationMode::Activate,
            None,
            None,
            &self.config.hooks_dir,
            self.config.hooks_override_path.as_deref(),
        )
        .await
        .map(|_| ())
        .map_err(ApplyError::Install);
        if result.is_err() {
            self.forget_removed(&lock, &newly_removed);
        }
        result
    }

    async fn removable_widget_packages(&self) -> Result<Vec<String>, PackageProbeError> {
        let manifest = self.read_profile_manifest()?;
        Ok(manifest
            .packages
            .into_iter()
            .filter(|(name, package)| {
                let is_widget = match package.category.as_deref() {
                    Some(category) => category == "widget",
                    None => crate::widget_package::is_widget_package_name(name),
                };
                is_widget && package.installed_by == bmc_nix::types::InstalledBy::User
            })
            .map(|(name, _)| name)
            .collect())
    }

    fn store_free_bytes(&self) -> std::io::Result<u64> {
        // The profile directory lives on the same filesystem as the store.
        bmc_nix::store::statvfs_free_bytes(&self.config.profile_dir)
    }

    async fn install_widget_package(
        &self,
        upload: WidgetUpload,
    ) -> Result<InstalledWidget, WidgetInstallError> {
        self.staging
            .sweep()
            .await
            .map_err(WidgetInstallError::Staging)?;
        let mut space = self.refuse_unless_it_fits(upload.announced_bytes)?;
        let staging = self
            .staging
            .claim()
            .await
            .map_err(WidgetInstallError::Staging)?;
        let added = self
            .add_upload(staging.path(), upload.nar, upload.confirm, &mut space)
            .await;
        blocking(move || drop(staging)).await;
        let StagedUpload {
            package,
            store_path,
            lock,
            generations_before,
        } = added?;
        let package_name = package.package_name();
        self.forget_removed(&lock, std::slice::from_ref(&package_name));

        let result = bmc_nix::upgrade::apply_locked_profile_change(
            &lock,
            &self.nix,
            &self.config.profile_dir,
            None,
            None,
            &[package.resolved(store_path.clone())],
            bmc_nix::manifest::DowngradePolicy::Allow,
            &[],
            bmc_nix::upgrade::ActivationMode::Activate,
            None,
            None,
            &self.config.hooks_dir,
            self.config.hooks_override_path.as_deref(),
        )
        .await;
        // A crash between the add and here leaves the path unreferenced
        // as well; the periodic GC reclaims it.
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                // A failed activation leaves its generation behind, still
                // pinning the store path; drop the generation first or the
                // delete refuses the path as live.
                match bmc_nix::gc::discard_generations_above(
                    &lock,
                    &self.config.profile_dir,
                    generations_before,
                ) {
                    Ok(discarded) if !discarded.is_empty() => {
                        info!(
                            ?discarded,
                            "discarded the generation the failed widget install built"
                        );
                    }
                    Ok(_) => {}
                    Err(discard_error) => {
                        warn!(%discard_error, "could not discard the failed widget install's generation");
                    }
                }
                if let Err(delete_error) = self.nix.delete_store_path(&store_path).await {
                    warn!(store_path, %delete_error, "could not discard the rejected widget package");
                }
                return Err(WidgetInstallError::Install(error));
            }
        };

        let outcome = install_outcome(&result, &package_name);
        info!(package = package_name, version = %package.manifest().version, ?outcome, "widget package installed");
        Ok(InstalledWidget {
            package_name,
            uid: package.manifest().uid,
            display_name: package.manifest().name.clone(),
            version: package.manifest().version.to_string(),
            outcome,
        })
    }
}

/// Resolve uninstalled names using the same index selection as installation.
#[must_use]
pub fn installable_packages_from(
    merged: &bmc_nix::types::MergedIndex,
    installed: &std::collections::BTreeSet<String>,
) -> Vec<InstallablePackage> {
    merged
        .by_name
        .keys()
        .filter(|name| !installed.contains(*name))
        .filter_map(|name| {
            let resolved = bmc_nix::index::resolve_new_package(
                merged,
                name,
                None,
                bmc_nix::types::InstalledBy::User,
            )
            .ok()?;
            Some(InstallablePackage {
                name: resolved.name,
                version: resolved.version,
                category: resolved.category,
                description: resolved.description,
                metadata: resolved.metadata,
            })
        })
        .collect()
}

/// Resolve requested install names against the merged index into
/// user-installed [`ResolvedPackage`]s for the plan/apply add-set.
pub fn resolve_installs(
    merged: &bmc_nix::types::MergedIndex,
    names: &[String],
) -> Result<Vec<bmc_nix::types::ResolvedPackage>, PackageProbeError> {
    names
        .iter()
        .map(|name| {
            bmc_nix::index::resolve_new_package(
                merged,
                name,
                None,
                bmc_nix::types::InstalledBy::User,
            )
            .map_err(|err| {
                warn!(error = %err, "Requested package cannot be resolved");
                let package = name.clone();
                match err {
                    bmc_nix::index::ResolvePackageError::Ambiguous { .. } => {
                        PackageProbeError::InstallTargetAmbiguous { package }
                    }
                    bmc_nix::index::ResolvePackageError::PackageNotFound(_)
                    | bmc_nix::index::ResolvePackageError::VersionNotFound { .. }
                    | bmc_nix::index::ResolvePackageError::InvalidVersionConstraint { .. } => {
                        PackageProbeError::InstallTargetUnavailable { package }
                    }
                }
            })
        })
        .collect()
}

#[must_use]
pub fn build_packages_preview(
    plan: &bmc_nix::types::UpgradePlan,
    realize_estimate: Option<bmc_nix::store::RealizeEstimate>,
) -> PackagesPreview {
    let resolved_by_name: HashMap<&str, &bmc_nix::types::ResolvedPackage> = plan
        .packages
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect();

    let mut changes = Vec::new();
    for change in &plan.changed {
        let resolved = resolved_by_name.get(change.name.as_str());
        changes.push(SystemPackageChange {
            name: change.name.clone(),
            version_from: Some(change.from_version.clone()),
            version_to: Some(change.to_version.clone()),
            category: resolved.and_then(|package| package.category.clone()),
            changelog: resolved.and_then(|package| {
                package
                    .metadata
                    .get("changelog")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned)
            }),
        });
    }
    for added in &plan.added {
        let resolved = resolved_by_name.get(added.name.as_str());
        changes.push(SystemPackageChange {
            name: added.name.clone(),
            version_from: None,
            version_to: Some(added.version.clone()),
            category: resolved.and_then(|package| package.category.clone()),
            changelog: resolved.and_then(|package| {
                package
                    .metadata
                    .get("changelog")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned)
            }),
        });
    }
    for removed in &plan.removed {
        changes.push(SystemPackageChange {
            name: removed.name.clone(),
            version_from: Some(removed.version.clone()),
            version_to: None,
            category: None,
            changelog: None,
        });
    }

    let core = resolved_by_name.get("core");
    let bmc_version = core.and_then(|package| {
        package
            .metadata
            .get("bmc_version")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned)
    });
    let bmc_changelog = core.and_then(|package| {
        package
            .metadata
            .get("changelog")
            .and_then(serde_json::Value::as_str)
            .map(ToOwned::to_owned)
    });

    PackagesPreview {
        changes,
        download_size_bytes: realize_estimate.map(|estimate| estimate.download_bytes),
        unpacked_size_bytes: realize_estimate.map(|estimate| estimate.unpacked_bytes),
        bmc_version,
        bmc_changelog,
    }
}

#[cfg(test)]
mod widget_install_tests;

#[cfg(test)]
mod tests;
