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

//! Files uploaded from the web app for widget params,
//! stored flat under the hash the web app names them by.

mod format;
mod gc;
mod jpeg;

use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use bmc_field_schema::{FILE_HEADER_BYTES, FileFormat, FileHash};
use bmc_upgrade::widget_package::ArchiveStream;
use tracing::warn;

pub(crate) use format::media_type;
pub(crate) use gc::UploadCollector;

pub(crate) const MAX_UPLOAD_BYTES: usize = bmc_field_schema::MAX_FILE_BYTES;
pub(crate) const UPLOADS_BUDGET_BYTES: u64 = 256 * 1024 * 1024;
/// Free space an upload must leave on its partition, which the Nix store, the widget cache and language packs share.
pub(crate) const DISK_RESERVE_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum UploadRefusal {
    #[error("not a file of the requested format")]
    Unsupported,
    #[error("larger than {MAX_UPLOAD_BYTES} bytes")]
    TooLarge,
    #[error("more pixels than a widget decodes at full size")]
    TooManyPixels,
    #[error("the uploads budget or the disk is full")]
    NoSpace,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StoreError {
    #[error(transparent)]
    Refused(#[from] UploadRefusal),
    #[error("the upload ended before its last byte")]
    Aborted,
    #[error("uploads store: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub(crate) struct UploadStore {
    dir: PathBuf,
    budget_bytes: u64,
    reserve_bytes: u64,
    /// Held across the dedup check, the space checks and the rename,
    /// so two uploads cannot both fit into the same remaining space.
    writing: Mutex<()>,
    /// Whether this process has committed the directories above `dir`,
    /// which an earlier one may have made and stopped before committing.
    parents_committed: AtomicBool,
}

impl UploadStore {
    pub(crate) fn new(dir: PathBuf, budget_bytes: u64) -> Self {
        Self {
            dir,
            budget_bytes,
            reserve_bytes: DISK_RESERVE_BYTES,
            writing: Mutex::new(()),
            parents_committed: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_reserve(self, reserve_bytes: u64) -> Self {
        Self {
            reserve_bytes,
            ..self
        }
    }

    pub(crate) fn path_of(&self, hash: &FileHash) -> PathBuf {
        self.dir.join(hash.as_str())
    }

    pub(crate) fn contains(&self, hash: &FileHash) -> bool {
        self.path_of(hash).is_file()
    }

    fn new_part(&self, hash: &FileHash) -> PathBuf {
        self.dir
            .join(format!(".{hash}.{}.part", uuid::Uuid::new_v4()))
    }

    /// Restarts the age of the file stored under `hash`; `false` when there is none.
    /// Blocking: call it from `spawn_blocking`.
    pub(crate) fn keep(&self, hash: &FileHash) -> io::Result<bool> {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        self.keep_locked(hash)
    }

    fn keep_locked(&self, hash: &FileHash) -> io::Result<bool> {
        let path = self.path_of(hash);
        if !path.is_file() {
            return Ok(false);
        }
        // Restarts the collector's grace for a file the settings dialog
        // is about to reference again.
        File::options()
            .write(true)
            .open(&path)?
            .set_modified(SystemTime::now())?;
        // An earlier store may have stopped between its rename and its commit.
        self.commit_dir()?;
        Ok(true)
    }

    /// Stores the synced upload at `part` under `hash` without the metadata segments ahead of its first scan,
    /// or refuses it.
    /// `part` is moved when there was no metadata to drop, and otherwise left to the caller.
    /// Blocking: call it from `spawn_blocking`.
    pub(crate) fn store(
        &self,
        hash: &FileHash,
        format: FileFormat,
        part: &Path,
    ) -> Result<(), StoreError> {
        // The lock guards no data,
        // so a decoder panic on a hostile body must not disable uploads until a restart.
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        if self.keep_locked(hash)? {
            return Ok(());
        }
        let mut file = File::open(part)?;
        let size = file.metadata()?.len();
        if size > MAX_UPLOAD_BYTES as u64 {
            return Err(UploadRefusal::TooLarge.into());
        }
        let mut header = Vec::new();
        (&mut file)
            .take(FILE_HEADER_BYTES)
            .read_to_end(&mut header)?;
        let stripped = match format {
            FileFormat::Image => jpeg::strip(&header).ok_or(UploadRefusal::Unsupported)?,
        };
        format::check(format, &[&stripped.head, &header[stripped.scan..]].concat())?;
        let stored_size = size - stripped.removed_bytes() as u64;
        if self.used_bytes()?.saturating_add(stored_size) > self.budget_bytes {
            return Err(UploadRefusal::NoSpace.into());
        }
        // The part already takes its room, so what is free now is what renaming it leaves;
        // a copy takes its own room on top.
        let copy_bytes = if stripped.removed_bytes() == 0 {
            0
        } else {
            stored_size
        };
        if bmc_nix::store::statvfs_free_bytes(&self.dir)?
            < self.reserve_bytes.saturating_add(copy_bytes)
        {
            return Err(UploadRefusal::NoSpace.into());
        }
        if stripped.removed_bytes() == 0 {
            fs::rename(part, self.path_of(hash))?;
        } else {
            self.store_stripped(hash, file, &stripped)?;
        }
        // Commits the rename, so a saved widget never names a picture a power cut lost.
        self.commit_dir()?;
        Ok(())
    }

    fn store_stripped(
        &self,
        hash: &FileHash,
        upload: File,
        stripped: &jpeg::Stripped,
    ) -> io::Result<()> {
        let copy = self.new_part(hash);
        let written = write_stripped(&copy, upload, stripped)
            .and_then(|()| fs::rename(&copy, self.path_of(hash)));
        if written.is_err() {
            remove_partial(&copy);
        }
        written
    }

    /// Syncs `dir`, and once per process each directory above it on the same filesystem.
    fn commit_dir(&self) -> io::Result<()> {
        if !self.parents_committed.load(Ordering::Relaxed) {
            let device = fs::metadata(&self.dir)?.dev();
            for parent in self.dir.ancestors().skip(1) {
                if parent.as_os_str().is_empty() || fs::metadata(parent)?.dev() != device {
                    break;
                }
                File::open(parent)?.sync_all()?;
            }
            self.parents_committed.store(true, Ordering::Relaxed);
        }
        File::open(&self.dir)?.sync_all()
    }

    fn used_bytes(&self) -> io::Result<u64> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let mut used = 0_u64;
        for entry in entries {
            let entry = entry?;
            let is_stored = entry
                .file_name()
                .to_str()
                .is_some_and(|name| FileHash::parse(name).is_ok());
            if is_stored {
                used = used.saturating_add(entry.metadata()?.len());
            }
        }
        Ok(used)
    }
}

fn write_stripped(path: &Path, mut upload: File, stripped: &jpeg::Stripped) -> io::Result<()> {
    let mut out = File::create_new(path)?;
    out.write_all(&stripped.head)?;
    upload.seek(io::SeekFrom::Start(stripped.scan as u64))?;
    io::copy(&mut upload, &mut out)?;
    out.sync_all()
}

fn remove_partial(partial: &Path) {
    if let Err(error) = fs::remove_file(partial)
        && error.kind() != io::ErrorKind::NotFound
    {
        warn!(%error, path = %partial.display(), "failed to remove a partial upload");
    }
}

/// Reads an upload to its end and drops it, cut off by the same size cap and deadline as storing it.
pub(crate) async fn discard(mut upload: ArchiveStream) -> Result<(), StoreError> {
    tokio::io::copy(&mut upload, &mut tokio::io::sink())
        .await
        .map_err(read_error)?;
    Ok(())
}

async fn write_part(mut upload: ArchiveStream, part: &Path) -> Result<(), StoreError> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut file = tokio::fs::File::create_new(part).await?;
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let read = upload.read(&mut chunk).await.map_err(read_error)?;
        if read == 0 {
            break;
        }
        file.write_all(&chunk[..read]).await?;
    }
    file.sync_all().await?;
    Ok(())
}

/// The size cap, the deadline and the client going away end an upload as read errors of their own kinds;
/// any other is the device's.
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "io::ErrorKind is non-exhaustive"
)]
fn read_error(error: std::io::Error) -> StoreError {
    match error.kind() {
        std::io::ErrorKind::FileTooLarge => UploadRefusal::TooLarge.into(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::ConnectionAborted => StoreError::Aborted,
        _ => StoreError::Io(error),
    }
}

#[cfg(test)]
mod tests;
