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

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use bmc_nix::store::{AddToStoreError, required_with_headroom};
use nix_archive::nar;

use super::{PackageUpgrader, WidgetInstallError, WidgetInstallOutcome};
use crate::widget_package::{
    ArchiveStream, ConfirmUpload, MAX_ARCHIVE_BYTES, MAX_ARCHIVE_ENTRIES, UploadPreview,
    WASM_PROTOCOL_MAJOR, WidgetPackage, WidgetPackageError, limit_archive,
};

pub(super) fn install_outcome(
    result: &bmc_nix::types::InstallResult,
    package_name: &str,
) -> WidgetInstallOutcome {
    if result.added.iter().any(|added| added.name == package_name) {
        WidgetInstallOutcome::Installed
    } else if let Some(change) = result.changed.iter().find(|c| c.name == package_name) {
        if same_version(&change.from_version, &change.to_version) {
            WidgetInstallOutcome::Reinstalled
        } else {
            WidgetInstallOutcome::Replaced {
                previous_version: change.from_version.clone(),
            }
        }
    } else {
        WidgetInstallOutcome::AlreadyInstalled
    }
}

/// Read the way the downgrade check reads them, so `1.0` and `1.0.0` are one version.
pub(super) fn same_version(installed: &str, uploaded: &str) -> bool {
    bmc_nix::index::parse_package_version(installed)
        .zip(bmc_nix::index::parse_package_version(uploaded))
        .map_or(installed == uploaded, |(installed, uploaded)| {
            installed == uploaded
        })
}

/// An upload never replaces a newer installed widget.
/// The plan would install the older store path it is given,
/// so refuse up front with an error the uploader sees.
fn refuse_downgrade(profile_dir: &Path, package: &WidgetPackage) -> Result<(), WidgetInstallError> {
    let installed = bmc_nix::manifest::read_base_manifest(profile_dir)
        .map_err(WidgetInstallError::ReadProfile)?;
    let package_name = package.package_name();
    let Some(current) = installed.packages.get(&package_name) else {
        return Ok(());
    };
    let is_downgrade = bmc_nix::index::parse_package_version(&current.version)
        .is_some_and(|installed| package.manifest().version < installed);
    if is_downgrade {
        return Err(WidgetInstallError::Downgrade {
            package_name,
            installed: current.version.clone(),
            uploaded: package.manifest().version.to_string(),
        });
    }
    Ok(())
}

fn refuse_installed(profile_dir: &Path, package: &WidgetPackage) -> Result<(), WidgetInstallError> {
    let installed = bmc_nix::manifest::read_base_manifest(profile_dir)
        .map_err(WidgetInstallError::ReadProfile)?;
    let package_name = package.package_name();
    if installed.packages.contains_key(&package_name) {
        return Err(WidgetInstallError::AlreadyInstalled { package_name });
    }
    Ok(())
}

fn refuse_folder_clash(
    profile_dir: &Path,
    package: &WidgetPackage,
) -> Result<(), WidgetInstallError> {
    let current = bmc_nix::profile::current_generation_link(profile_dir)
        .map_err(|error| WidgetInstallError::Failed(error.to_string()))?;
    let clash = current.and_then(|current| package.folder_clash(&current.join("lib/bmc-widgets")));
    match clash {
        Some(installed) => Err(WidgetInstallError::FolderTaken {
            uploaded: package.relative_dir(),
            installed,
        }),
        None => Ok(()),
    }
}

fn refuse_uid_clash(profile_dir: &Path, package: &WidgetPackage) -> Result<(), WidgetInstallError> {
    let current = bmc_nix::profile::current_generation_link(profile_dir)
        .map_err(|error| WidgetInstallError::Failed(error.to_string()))?;
    let clash = current.and_then(|current| package.uid_clash(&current.join("lib/bmc-widgets")));
    match clash {
        Some(installed) => Err(WidgetInstallError::UidTaken {
            uploaded: package.relative_dir(),
            installed,
        }),
        None => Ok(()),
    }
}

/// A checked upload in the store, with the profile lock
/// that keeps the GC off it until the profile roots it.
pub(super) struct StagedUpload {
    pub(super) package: WidgetPackage,
    pub(super) store_path: String,
    pub(super) lock: bmc_nix::profile::ProfileLock,
    pub(super) generations_before: Option<usize>,
}

impl<N: bmc_nix::store::StoreOperations> PackageUpgrader<N> {
    /// Save the upload under `staging`, unpack it if it fits and check it,
    /// ask `confirm` about it, then lock the profile and add it to the store.
    pub(super) async fn add_upload(
        &self,
        staging: &Path,
        nar: ArchiveStream,
        confirm: Option<ConfirmUpload>,
        space: &mut SpaceClaim,
    ) -> Result<StagedUpload, WidgetInstallError> {
        let saved = SavedUpload::save(staging, nar).await?;
        // The tree lands once in staging and once more in the store.
        self.claim_space(space, saved.unpacked_bytes().saturating_mul(2))?;
        let unpacked = saved.unpack().await?;
        let checked = unpacked.clone();
        let package = blocking(move || WidgetPackage::from_dir(&checked, WASM_PROTOCOL_MAJOR))
            .await
            .map_err(package_error)?;
        let asked = confirm.is_some();
        if let Some(confirm) = confirm {
            // A refusal the lock would find anyway is not put to the user.
            refuse_installed(&self.config.profile_dir, &package)?;
            refuse_folder_clash(&self.config.profile_dir, &package)?;
            refuse_uid_clash(&self.config.profile_dir, &package)?;
            confirm(UploadPreview::of(&package)).await?;
        }

        // The store path is named after the directory added, so the name
        // matches what the index-built package would have.
        let tree = staging.join(format!("bmc-{}", package.package_name()));
        std::fs::rename(&unpacked, &tree).map_err(WidgetInstallError::Staging)?;
        let (lock, generations_before) = self.lock_for_install(&package, asked).await?;
        let store_path = self
            .nix
            .add_to_store(&tree)
            .await
            .map_err(|error| match error {
                AddToStoreError::Command(error) => WidgetInstallError::Store(error),
                AddToStoreError::NoPath => WidgetInstallError::Failed(error.to_string()),
            })?;
        Ok(StagedUpload {
            package,
            store_path,
            lock,
            generations_before,
        })
    }

    /// The installed widgets and the floor are read under the lock the build
    /// holds, so another writer's install meanwhile can neither slip past
    /// the checks nor be mistaken for this one's generation.
    /// An `asked` upload is checked again for an installed package,
    /// which another writer may have added while the user answered.
    async fn lock_for_install(
        &self,
        package: &WidgetPackage,
        asked: bool,
    ) -> Result<(bmc_nix::profile::ProfileLock, Option<usize>), WidgetInstallError> {
        let lock = bmc_nix::profile::lock_profile_with_timeout(
            &self.config.profile_dir,
            self.profile_lock_timeout,
        )
        .await
        .map_err(|error| WidgetInstallError::Install(bmc_nix::upgrade::InstallError::Lock(error)))?
        .ok_or(WidgetInstallError::ProfileBusy)?;
        if asked {
            refuse_installed(&self.config.profile_dir, package)?;
        }
        refuse_downgrade(&self.config.profile_dir, package)?;
        refuse_folder_clash(&self.config.profile_dir, package)?;
        refuse_uid_clash(&self.config.profile_dir, package)?;
        let generations_before = bmc_nix::profile::max_generation(&self.config.profile_dir)
            .map_err(|error| WidgetInstallError::Failed(error.to_string()))?;
        Ok((lock, generations_before))
    }

    /// Refuse an upload the filesystem cannot hold before any of it is staged:
    /// the archive lands once unpacked in staging and once more in the store,
    /// and an unannounced size is taken to be the cap.
    /// The space is claimed until the install ends,
    /// so installs that overlap cannot each count the same free bytes.
    pub(super) fn refuse_unless_it_fits(
        &self,
        announced_bytes: Option<u64>,
    ) -> Result<SpaceClaim, WidgetInstallError> {
        let announced = announced_bytes.unwrap_or(MAX_ARCHIVE_BYTES);
        let mut space = SpaceClaim {
            claims: Arc::clone(&self.space_claims),
            bytes: 0,
        };
        self.claim_space(&mut space, announced.saturating_mul(2))?;
        Ok(space)
    }

    /// Resize `space` to `unpacked_bytes`, refused unless the filesystem holds it
    /// beside what the other running installs claimed.
    fn claim_space(
        &self,
        space: &mut SpaceClaim,
        unpacked_bytes: u64,
    ) -> Result<(), WidgetInstallError> {
        let required_bytes = required_with_headroom(unpacked_bytes);
        let mut claimed = space.claims.lock().expect("BUG: space claims poisoned");
        let others = claimed.saturating_sub(space.bytes);
        let free_bytes = self
            .nix
            .store_free_bytes(&self.config.profile_dir)
            .map_err(WidgetInstallError::Staging)?
            .saturating_sub(others);
        if free_bytes < required_bytes {
            return Err(WidgetInstallError::Install(
                bmc_nix::upgrade::InstallError::NotEnoughSpace {
                    free_bytes,
                    required_bytes,
                    unpacked_bytes,
                },
            ));
        }
        *claimed = others.saturating_add(unpacked_bytes);
        space.bytes = unpacked_bytes;
        Ok(())
    }
}

/// Bytes an install may still write to the filesystem, held until it drops.
#[derive(Debug)]
pub(super) struct SpaceClaim {
    claims: Arc<StdMutex<u64>>,
    bytes: u64,
}

impl Drop for SpaceClaim {
    fn drop(&mut self) {
        let mut claimed = self.claims.lock().expect("BUG: space claims poisoned");
        *claimed = claimed.saturating_sub(self.bytes);
    }
}

/// Where uploads are staged, each in a directory of its own.
/// Installs overlap while the user answers one,
/// so a sweep removes only what no running install holds.
#[derive(Debug)]
pub struct StagingArea {
    root: PathBuf,
    held: Arc<StdMutex<HashSet<PathBuf>>>,
}

impl StagingArea {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            held: Arc::default(),
        }
    }

    /// Remove the leftovers, so a space check counts what they took as free.
    pub async fn sweep(&self) -> std::io::Result<()> {
        let root = self.root.clone();
        let held = Arc::clone(&self.held);
        blocking(move || sweep(&root, &held.lock().expect("BUG: staging lock poisoned"))).await
    }

    /// A fresh directory, held until it drops, after sweeping the leftovers.
    pub async fn claim(&self) -> std::io::Result<StagingDir> {
        let root = self.root.clone();
        let held = Arc::clone(&self.held);
        blocking(move || {
            let mut holding = held.lock().expect("BUG: staging lock poisoned");
            sweep(&root, &holding)?;
            std::fs::create_dir_all(&root)?;
            let dir = tempfile::tempdir_in(&root)?;
            holding.insert(dir.path().to_owned());
            drop(holding);
            Ok(StagingDir {
                dir: Some(dir),
                held,
            })
        })
        .await
    }
}

fn sweep(root: &Path, holding: &HashSet<PathBuf>) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        if !holding.contains(&entry.path()) {
            remove_entry(&entry)?;
        }
    }
    Ok(())
}

fn remove_entry(entry: &std::fs::DirEntry) -> std::io::Result<()> {
    if entry.file_type()?.is_dir() {
        std::fs::remove_dir_all(entry.path())
    } else {
        std::fs::remove_file(entry.path())
    }
}

/// An install's staging directory, removed on drop.
#[derive(Debug)]
pub struct StagingDir {
    dir: Option<tempfile::TempDir>,
    held: Arc<StdMutex<HashSet<PathBuf>>>,
}

impl StagingDir {
    #[must_use]
    pub fn path(&self) -> &Path {
        self.dir
            .as_ref()
            .expect("BUG: the directory is only taken on drop")
            .path()
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let dir = self
            .dir
            .take()
            .expect("BUG: the directory is only taken on drop");
        let path = dir.path().to_owned();
        // Released only once removed, so no sweep races the removal.
        drop(dir);
        self.held
            .lock()
            .expect("BUG: staging lock poisoned")
            .remove(&path);
    }
}

/// The block size of the device's ext4 data partition;
/// no entry unpacks into less than one block.
const BLOCK_BYTES: u64 = 4096;

/// An upload saved whole under staging and measured, none of it unpacked yet.
#[derive(Debug)]
pub struct SavedUpload {
    archive: PathBuf,
    unpacked_bytes: u64,
}

impl SavedUpload {
    /// Save an upload under `staging` and measure the tree it unpacks to,
    /// counting its entries before any is written out.
    pub async fn save(staging: &Path, nar: ArchiveStream) -> Result<Self, WidgetInstallError> {
        let archive = staging.join("upload.nar");
        write_archive(nar, &archive).await?;
        let measured = archive.clone();
        let unpacked_bytes = blocking(move || {
            let unpacked_bytes = measure(&measured);
            if unpacked_bytes.is_err() {
                std::fs::remove_file(&measured).map_err(WidgetInstallError::Staging)?;
            }
            unpacked_bytes
        })
        .await?;
        Ok(Self {
            archive,
            unpacked_bytes,
        })
    }

    /// What the unpacked tree takes on disk, each file's contents
    /// in whole blocks and every other entry in one.
    #[must_use]
    pub fn unpacked_bytes(&self) -> u64 {
        self.unpacked_bytes
    }

    /// Unpack to `package` beside the saved archive,
    /// which is gone before the tree can reach the store.
    pub async fn unpack(self) -> Result<PathBuf, WidgetInstallError> {
        let unpacked = self.archive.with_file_name("package");
        let target = unpacked.clone();
        blocking(move || {
            let restored = std::fs::File::open(&self.archive)
                .map(std::io::BufReader::new)
                .map_err(WidgetInstallError::Staging)
                .and_then(|mut archive| {
                    nar::restore_reader(&mut archive, &target, nar::CaseHack::Disabled)
                        .map_err(archive_error)
                });
            let removed = std::fs::remove_file(&self.archive).map_err(WidgetInstallError::Staging);
            restored.and(removed)
        })
        .await?;
        Ok(unpacked)
    }
}

async fn write_archive(nar: ArchiveStream, path: &Path) -> Result<(), WidgetInstallError> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut nar = limit_archive(nar);
    let mut file = tokio::fs::File::create_new(path)
        .await
        .map_err(WidgetInstallError::Staging)?;
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let read = nar.read(&mut chunk).await.map_err(upload_error)?;
        if read == 0 {
            break;
        }
        file.write_all(&chunk[..read])
            .await
            .map_err(WidgetInstallError::Staging)?;
    }
    file.flush().await.map_err(WidgetInstallError::Staging)
}

/// The size cap, the deadline and the client going away end the upload as
/// read errors of their own kinds; any other is the device's.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "io::ErrorKind is non-exhaustive"
)]
fn upload_error(error: std::io::Error) -> WidgetInstallError {
    match error.kind() {
        std::io::ErrorKind::FileTooLarge => {
            WidgetInstallError::Rejected(WidgetPackageError::TooLarge)
        }
        std::io::ErrorKind::TimedOut => WidgetInstallError::UploadStalled,
        std::io::ErrorKind::ConnectionAborted => WidgetInstallError::UploadAborted,
        _ => WidgetInstallError::Staging(error),
    }
}

fn measure(archive: &Path) -> Result<u64, WidgetInstallError> {
    let mut archive = std::fs::File::open(archive)
        .map(std::io::BufReader::new)
        .map_err(WidgetInstallError::Staging)?;
    let mut entries = 0_usize;
    let mut unpacked_bytes = 0_u64;
    let decoded = nar::decode_events_reader(&mut archive, |event| {
        let entry_bytes = match event {
            nar::Event::DirectoryStart { .. } | nar::Event::Symlink { .. } => BLOCK_BYTES,
            nar::Event::Regular { contents, .. } => contents
                .size()
                .checked_next_multiple_of(BLOCK_BYTES)
                .unwrap_or(u64::MAX)
                .max(BLOCK_BYTES),
            nar::Event::DirectoryEnd { .. } => return Ok(()),
        };
        entries += 1;
        unpacked_bytes = unpacked_bytes.saturating_add(entry_bytes);
        if entries > MAX_ARCHIVE_ENTRIES {
            return Err(nar::Error::Io(std::io::Error::other("entry bound reached")));
        }
        Ok(())
    });
    if entries > MAX_ARCHIVE_ENTRIES {
        return Err(WidgetInstallError::Rejected(
            WidgetPackageError::TooManyArchiveEntries,
        ));
    }
    decoded.map_err(archive_error)?;
    Ok(unpacked_bytes)
}

/// Failing to read the saved archive or write the tree is the device's
/// fault; anything else nix-archive refuses is the uploader's archive.
fn archive_error(error: nar::Error) -> WidgetInstallError {
    if let nar::Error::Io(source) = error {
        WidgetInstallError::Staging(source)
    } else {
        WidgetInstallError::Rejected(WidgetPackageError::Archive(error.to_string()))
    }
}

/// An upload's tree can hold enough entries to stall an async worker
/// for seconds while it is walked or deleted.
pub(super) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("BUG: blocking filesystem work does not panic")
}

/// Symlinks are refused before any read, so failing to read
/// the unpacked tree is the device's fault, not the package's.
#[must_use]
pub fn package_error(error: WidgetPackageError) -> WidgetInstallError {
    match error {
        WidgetPackageError::Io { .. } => WidgetInstallError::Failed(error.to_string()),
        WidgetPackageError::TooLarge
        | WidgetPackageError::Archive(_)
        | WidgetPackageError::TooManyArchiveEntries
        | WidgetPackageError::FileTooLarge { .. }
        | WidgetPackageError::NotOneWidget(_)
        | WidgetPackageError::NotADirectory(_)
        | WidgetPackageError::BadWidgetName(_)
        | WidgetPackageError::NotUtf8Name(_)
        | WidgetPackageError::Missing(_)
        | WidgetPackageError::NativeBinary(_)
        | WidgetPackageError::Symlink(_)
        | WidgetPackageError::TooDeep(_)
        | WidgetPackageError::TooManyEntries(_)
        | WidgetPackageError::Unexpected(_)
        | WidgetPackageError::UnexpectedExecutable(_)
        | WidgetPackageError::Manifest(_)
        | WidgetPackageError::BinaryPath { .. }
        | WidgetPackageError::Programs
        | WidgetPackageError::Icon(_)
        | WidgetPackageError::WrapperNotExecutable(_)
        | WidgetPackageError::ProtocolMajor { .. }
        | WidgetPackageError::Wrapper(_)
        | WidgetPackageError::NotWasm(_) => WidgetInstallError::Rejected(error),
    }
}
