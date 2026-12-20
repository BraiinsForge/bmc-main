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

use std::sync::{Arc, Mutex};

use super::*;

/// Records the store paths each realization asks for, then fails it,
/// so a test sees what an install would fetch without a store.
#[derive(Clone, Debug, Default)]
struct RecordingStore {
    realized: Arc<Mutex<Vec<String>>>,
}

impl RecordingStore {
    fn realized(&self) -> Vec<String> {
        self.realized
            .lock()
            .expect("BUG: recording lock poisoned")
            .clone()
    }
}

impl bmc_nix::store::StoreOperations for RecordingStore {
    async fn estimate_realization(
        &self,
        _packages: &[bmc_nix::types::ResolvedPackage],
    ) -> Result<bmc_nix::store::RealizeEstimate, bmc_nix::store::StorePathError> {
        Ok(bmc_nix::store::RealizeEstimate {
            fetch_paths: 1,
            download_bytes: 1,
            unpacked_bytes: 1,
        })
    }

    fn store_free_bytes(&self, _profile_dir: &Path) -> std::io::Result<u64> {
        Ok(u64::MAX)
    }

    async fn realize_store_paths(
        &self,
        packages: &[bmc_nix::types::ResolvedPackage],
        _progress: Option<&dyn bmc_nix::store::RealizeProgress>,
    ) -> Result<(), bmc_nix::store::StorePathError> {
        self.realized
            .lock()
            .expect("BUG: recording lock poisoned")
            .extend(packages.iter().map(|package| package.store_path.clone()));
        Err(bmc_nix::store::StorePathError::RealiseFailed(
            std::io::Error::other("scripted realization failure"),
        ))
    }

    async fn verify_store_paths(
        &self,
        _packages: &[bmc_nix::types::ResolvedPackage],
    ) -> Result<(), bmc_nix::store::StorePathError> {
        unreachable!("BUG: the scripted realization fails first")
    }

    async fn collect_garbage(
        &self,
        _progress: Option<&dyn bmc_nix::gc::CollectGarbageProgress>,
    ) -> Result<(), bmc_nix::gc::CollectGarbageError> {
        unreachable!("BUG: a catalogue install disables garbage collection")
    }

    async fn add_to_store(&self, _path: &Path) -> Result<String, bmc_nix::store::AddToStoreError> {
        unreachable!("BUG: a catalogue install takes indexed packages only")
    }

    async fn delete_store_path(
        &self,
        _store_path: &str,
    ) -> Result<(), bmc_nix::store::StoreCommandError> {
        unreachable!("BUG: a catalogue install deletes nothing")
    }
}

/// A profile holding `core` at one build, and a feed serving another build of it
/// beside `widget-weather`.
async fn feed_with_a_rebuilt_core(dir: &Path) -> NixUpgradeConfig {
    let servers = dir.join("servers.json");
    write_base_manifest(
        &dir.join("profile"),
        &[("core", "1.0.0", "/nix/store/core-installed")],
    );
    let base_url = spawn_index_server(index_json(&[
        ("core", "1.0.0", "/nix/store/core-rebuilt"),
        ("widget-weather", "1.0.0", "/nix/store/widget-weather"),
    ]))
    .await;
    write_enabled_server(&servers, &base_url);
    test_nix_config(dir, &servers)
}

#[tokio::test]
async fn an_install_fetches_only_the_package_it_names() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let store = RecordingStore::default();
    let upgrader =
        PackageUpgrader::with_store(feed_with_a_rebuilt_core(dir.path()).await, store.clone());

    let result = upgrader
        .install_packages(None, &["widget-weather".to_owned()])
        .await;

    assert!(
        matches!(result, Err(ApplyError::Install(_))),
        "the scripted store fails the realization, got {result:?}"
    );
    let mut realized = store.realized();
    realized.sort();
    assert_eq!(
        realized,
        vec![
            "/nix/store/core-installed".to_owned(),
            "/nix/store/widget-weather".to_owned(),
        ],
        "core must stay at its installed build, not the feed's rebuild"
    );
}

#[tokio::test]
async fn an_install_of_an_installed_package_leaves_it_at_its_build() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let store = RecordingStore::default();
    let upgrader =
        PackageUpgrader::with_store(feed_with_a_rebuilt_core(dir.path()).await, store.clone());

    let result = upgrader.install_packages(None, &["core".to_owned()]).await;

    assert!(result.is_ok(), "got {result:?}");
    assert!(
        store.realized().is_empty(),
        "core is installed, so the feed's rebuild must not be fetched"
    );
}

#[tokio::test]
async fn an_install_of_a_package_the_feed_lacks_fails_to_resolve() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let store = RecordingStore::default();
    let upgrader =
        PackageUpgrader::with_store(feed_with_a_rebuilt_core(dir.path()).await, store.clone());

    let result = upgrader
        .install_packages(None, &["widget-clock".to_owned()])
        .await;

    assert!(
        matches!(result, Err(ApplyError::Resolve(_))),
        "got {result:?}"
    );
    assert!(
        store.realized().is_empty(),
        "nothing resolved, so nothing is fetched"
    );
}

#[tokio::test]
async fn the_catalogue_marks_what_the_profile_holds() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let store = RecordingStore::default();
    let upgrader =
        PackageUpgrader::with_store(feed_with_a_rebuilt_core(dir.path()).await, store.clone());

    let mut catalogue: Vec<(String, bool)> = upgrader
        .list_catalogue_packages(None)
        .await
        .expect("BUG: the served feed lists")
        .into_iter()
        .map(|entry| (entry.package.name, entry.installed))
        .collect();
    catalogue.sort();

    assert_eq!(
        catalogue,
        vec![
            ("core".to_owned(), true),
            ("widget-weather".to_owned(), false),
        ]
    );
}

#[tokio::test]
async fn an_install_gives_up_on_a_profile_another_writer_keeps_locked() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let store = RecordingStore::default();
    let mut upgrader =
        PackageUpgrader::with_store(feed_with_a_rebuilt_core(dir.path()).await, store.clone());
    upgrader.profile_lock_timeout = Duration::from_millis(50);
    let _held = bmc_nix::profile::lock_profile(&upgrader.config.profile_dir)
        .await
        .expect("BUG: profile lock");

    let result = upgrader
        .install_packages(None, &["widget-weather".to_owned()])
        .await;

    assert!(
        matches!(result, Err(ApplyError::ProfileBusy)),
        "got {result:?}"
    );
    assert!(
        store.realized().is_empty(),
        "nothing is fetched before the profile is locked"
    );
}
