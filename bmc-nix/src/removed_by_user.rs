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

//! The packages the user removed from a profile, which
//! [`add_missing_packages`](crate::add_missing::add_missing_packages) does not add back.
//!
//! The record is `<profile_dir>/.removed-by-user.json`, beside the profile lock,
//! so it outlives reboots and activations, which replace only generations.
//! Every change to it is made under that lock.

use std::collections::BTreeSet;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::profile::ProfileLock;

const FILE_NAME: &str = ".removed-by-user.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    packages: BTreeSet<String>,
}

fn record_path(profile_dir: &Path) -> PathBuf {
    profile_dir.join(FILE_NAME)
}

/// The recorded names. A missing record holds none,
/// and so does one that cannot be read, which is logged.
#[must_use]
pub fn removed_by_user(profile_dir: &Path) -> BTreeSet<String> {
    let path = record_path(profile_dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return BTreeSet::new(),
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "Cannot read the packages the user removed");
            return BTreeSet::new();
        }
    };
    match serde_json::from_slice::<Record>(&bytes) {
        Ok(record) => record.packages,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "Cannot parse the packages the user removed");
            BTreeSet::new()
        }
    }
}

/// Adds `packages` to the record.
pub fn record_removed(
    _lock: &ProfileLock,
    profile_dir: &Path,
    packages: &[String],
) -> io::Result<()> {
    let mut removed = removed_by_user(profile_dir);
    removed.extend(packages.iter().cloned());
    write(profile_dir, removed)
}

/// Drops `packages` from the record, leaving it untouched when it holds none of them.
pub fn forget_removed(
    _lock: &ProfileLock,
    profile_dir: &Path,
    packages: &[String],
) -> io::Result<()> {
    let mut removed = removed_by_user(profile_dir);
    let before = removed.len();
    removed.retain(|name| !packages.contains(name));
    if removed.len() == before {
        return Ok(());
    }
    write(profile_dir, removed)
}

fn write(profile_dir: &Path, packages: BTreeSet<String>) -> io::Result<()> {
    let json =
        serde_json::to_vec_pretty(&Record { packages }).expect("BUG: a set of names serializes");
    let path = record_path(profile_dir);
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(&json)?;
    file.sync_all()?;
    std::fs::rename(&tmp, &path)?;
    crate::fs_sync::fsync_dir(profile_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn locked(profile_dir: &Path) -> ProfileLock {
        crate::profile::lock_profile(profile_dir)
            .await
            .expect("BUG: a fresh profile dir locks")
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[tokio::test]
    async fn a_recorded_removal_is_read_back() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let lock = locked(dir.path()).await;

        record_removed(&lock, dir.path(), &names(&["widget-a"])).expect("BUG: record");
        record_removed(&lock, dir.path(), &names(&["widget-b"])).expect("BUG: record");

        assert_eq!(
            removed_by_user(dir.path()),
            BTreeSet::from(["widget-a".to_owned(), "widget-b".to_owned()])
        );
    }

    #[tokio::test]
    async fn a_forgotten_name_is_no_longer_recorded() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let lock = locked(dir.path()).await;
        record_removed(&lock, dir.path(), &names(&["widget-a", "widget-b"])).expect("BUG: record");

        forget_removed(&lock, dir.path(), &names(&["widget-a"])).expect("BUG: forget");

        assert_eq!(
            removed_by_user(dir.path()),
            BTreeSet::from(["widget-b".to_owned()])
        );
    }

    #[test]
    fn a_missing_record_holds_nothing() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");

        assert!(removed_by_user(dir.path()).is_empty());
    }

    #[test]
    fn an_unreadable_record_holds_nothing() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        std::fs::write(record_path(dir.path()), "not json").expect("BUG: write");

        assert!(removed_by_user(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn an_unreadable_record_is_replaced_by_the_next_removal() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        std::fs::write(record_path(dir.path()), "not json").expect("BUG: write");
        let lock = locked(dir.path()).await;

        record_removed(&lock, dir.path(), &names(&["widget-a"])).expect("BUG: record");

        assert_eq!(
            removed_by_user(dir.path()),
            BTreeSet::from(["widget-a".to_owned()])
        );
    }
}
