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

//! Deletes uploads no saved widget refers to.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use bmc_field_schema::{FileFormat, FileHash, ParamValue};
use bmc_shared_utils::env::period_secs;
use bmc_upgrade::widget_package::ArchiveStream;
use tokio::sync::RwLock;
use tokio::task::JoinHandle;

use super::{StoreError, UploadRefusal, UploadStore, remove_partial, write_part};
use crate::config::ConfigHandle;

/// Covers the gap between uploading a picture in the settings dialog and saving it.
pub(crate) const MIN_UNREFERENCED_AGE: Duration = Duration::from_hours(24);

const GC_PERIOD_DEFAULT: Duration = Duration::from_mins(30);

/// Override the cadence (seconds) for on-device testing.
const GC_PERIOD_ENV: &str = "BMC_UPLOAD_GC_PERIOD_SECS";

fn gc_period() -> Duration {
    static PERIOD: OnceLock<Duration> = OnceLock::new();
    *PERIOD.get_or_init(|| match period_secs(GC_PERIOD_ENV) {
        Some(period) => {
            tracing::info!(?period, "upload GC period overridden");
            period
        }
        None => GC_PERIOD_DEFAULT,
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SweepReport {
    pub(crate) removed: usize,
    pub(crate) freed_bytes: u64,
    pub(crate) kept: usize,
}

impl UploadStore {
    /// Deletes every file that is not in `referenced` and is older than [`MIN_UNREFERENCED_AGE`] at `now`.
    /// A name that is not a hash is never referenced, so a crashed upload's temporary file goes the same way.
    pub(crate) fn sweep(&self, referenced: &BTreeSet<FileHash>, now: SystemTime) -> SweepReport {
        // A re-upload's dedup check and mtime refresh share this lock,
        // so a file it keeps is never deleted between the two.
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut report = SweepReport::default();
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return report,
            Err(error) => {
                tracing::warn!(%error, dir = %self.dir.display(), "cannot list the uploads");
                return report;
            }
        };
        for entry in entries {
            let (entry, metadata) = match entry
                .and_then(|entry| entry.metadata().map(|metadata| (entry, metadata)))
            {
                Ok(found) => found,
                Err(error) => {
                    tracing::warn!(%error, dir = %self.dir.display(), "cannot inspect an upload; it is kept");
                    continue;
                }
            };
            if !metadata.is_file() {
                continue;
            }
            let is_referenced = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<FileHash>().ok())
                .is_some_and(|hash| referenced.contains(&hash));
            let is_old = metadata
                .modified()
                .ok()
                .and_then(|mtime| now.duration_since(mtime).ok())
                .is_some_and(|age| age > MIN_UNREFERENCED_AGE);
            if is_referenced || !is_old {
                report.kept += 1;
                continue;
            }
            match std::fs::remove_file(entry.path()) {
                Ok(()) => {
                    report.removed += 1;
                    report.freed_bytes += metadata.len();
                }
                Err(error) => {
                    tracing::warn!(%error, path = %entry.path().display(), "cannot delete an upload");
                    report.kept += 1;
                }
            }
        }
        report
    }
}

/// Every upload a saved widget refers to.
/// Untyped on purpose: a manifest that changed since the save must not decide which pictures survive.
pub(crate) fn referenced_hashes(config: &ConfigHandle) -> BTreeSet<FileHash> {
    config
        .scenes()
        .values()
        .flat_map(|scene| scene.widgets.values())
        .flat_map(|widget| hash_shaped(&widget.params))
        .collect()
}

fn hash_shaped<K>(params: &BTreeMap<K, ParamValue>) -> BTreeSet<FileHash> {
    let mut hashes = BTreeSet::new();
    for value in params.values() {
        collect_hash_shaped(value, &mut hashes);
    }
    hashes
}

fn collect_hash_shaped(value: &ParamValue, into: &mut BTreeSet<FileHash>) {
    match value {
        ParamValue::String(text) => into.extend(text.parse::<FileHash>().ok()),
        ParamValue::List(items) => items
            .iter()
            .for_each(|item| collect_hash_shaped(item, into)),
        ParamValue::Object(fields) => fields
            .values()
            .for_each(|field| collect_hash_shaped(field, into)),
        ParamValue::Null
        | ParamValue::Boolean(_)
        | ParamValue::Integer(_)
        | ParamValue::Double(_) => {}
    }
}

impl UploadStore {
    /// Restarts the age of each upload `before` names and `after` does not.
    /// The settings dialog's preview saves every edit, and its Cancel restores the picture an edit dropped.
    /// Call it under the config write lock, so no sweep sees the save before the restart.
    pub(crate) fn restart_dropped<K>(
        &self,
        before: &BTreeMap<K, ParamValue>,
        after: &BTreeMap<K, ParamValue>,
    ) {
        for hash in hash_shaped(before).difference(&hash_shaped(after)) {
            let path = self.path_of(hash);
            let restarted = File::options()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_modified(SystemTime::now()));
            match restarted {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(%error, path = %path.display(), "cannot restart a dropped upload's age");
                }
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct UploadCollector {
    store: Arc<UploadStore>,
    config: Arc<RwLock<ConfigHandle>>,
}

impl UploadCollector {
    pub(crate) fn new(store: Arc<UploadStore>, config: Arc<RwLock<ConfigHandle>>) -> Self {
        Self { store, config }
    }

    pub(crate) fn path_of(&self, hash: &FileHash) -> PathBuf {
        self.store.path_of(hash)
    }

    /// Holds the config read lock from mark to the last delete; saves check their files under the write lock.
    pub(crate) async fn sweep_now(&self) -> SweepReport {
        let config = Arc::clone(&self.config).read_owned().await;
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || {
            let referenced = referenced_hashes(&config);
            store.sweep(&referenced, SystemTime::now())
        })
        .await
        .expect("BUG: the upload sweep panicked")
    }

    pub(crate) async fn keep(&self, hash: FileHash) -> std::io::Result<bool> {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || store.keep(&hash))
            .await
            .unwrap_or_else(|panicked| Err(std::io::Error::other(panicked)))
    }

    /// Stores an upload as it arrives; over the budget or the disk reserve, sweeps once before refusing.
    pub(crate) async fn store(
        &self,
        hash: FileHash,
        format: FileFormat,
        upload: ArchiveStream,
    ) -> Result<(), StoreError> {
        let part = PartFile(self.store.new_part(&hash));
        self.store_part(hash, format, upload, &part.0).await
    }

    async fn store_part(
        &self,
        hash: FileHash,
        format: FileFormat,
        upload: ArchiveStream,
        part: &Path,
    ) -> Result<(), StoreError> {
        tokio::fs::create_dir_all(&self.store.dir).await?;
        write_part(upload, part).await?;
        match self
            .store_blocking(hash.clone(), format, part.to_path_buf())
            .await
        {
            Err(StoreError::Refused(UploadRefusal::NoSpace)) => {
                let report = self.sweep_now().await;
                tracing::info!(
                    removed = report.removed,
                    freed_bytes = report.freed_bytes,
                    kept = report.kept,
                    "swept the uploads to make room"
                );
                self.store_blocking(hash, format, part.to_path_buf()).await
            }
            outcome => outcome,
        }
    }

    async fn store_blocking(
        &self,
        hash: FileHash,
        format: FileFormat,
        part: PathBuf,
    ) -> Result<(), StoreError> {
        let store = Arc::clone(&self.store);
        // A decoder panic on a hostile body fails that one upload, not the request's connection.
        tokio::task::spawn_blocking(move || store.store(&hash, format, &part))
            .await
            .unwrap_or_else(|panicked| Err(StoreError::Io(std::io::Error::other(panicked))))
    }

    /// Sweeps at once, which is the startup sweep, then every [`gc_period`].
    pub(crate) fn spawn_periodic(self: Arc<Self>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(gc_period());
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                let report = self.sweep_now().await;
                if report.removed > 0 {
                    tracing::info!(
                        removed = report.removed,
                        freed_bytes = report.freed_bytes,
                        kept = report.kept,
                        "collected unreferenced uploads"
                    );
                }
            }
        })
    }
}

/// Removed on drop, so a request dropped mid-body leaves no part for the sweep a day later.
struct PartFile(PathBuf);

impl Drop for PartFile {
    fn drop(&mut self) {
        remove_partial(&self.0);
    }
}

#[cfg(test)]
mod tests;
