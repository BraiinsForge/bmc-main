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

use super::*;

#[tokio::test]
async fn apply_keeps_an_installed_package_newer_than_the_feed() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let servers = dir.path().join("servers.json");
    write_base_manifest(
        &dir.path().join("profile"),
        &[("widget-weather", "2.0.0", "/nix/store/widget-weather-2")],
    );
    let upgrader = PackageUpgrader::with_store(
        test_nix_config(dir.path(), &servers),
        ApplyStore {
            outcome: ApplyStoreOutcome::SpaceRefusal,
        },
    );

    let result = upgrader
        .apply(
            merged_with(&[("widget-weather", "widget", None)]),
            vec!["widget-weather".to_owned()],
            Arc::new(SilentProgress),
        )
        .await;

    assert!(
        result.is_ok(),
        "merged_with serves 1.0.0 and SpaceRefusal fails any fetch, \
         so the plan must keep 2.0.0 and fetch nothing, got {result:?}"
    );
}

#[tokio::test]
async fn probe_keeps_an_installed_package_newer_than_the_feed() {
    let dir = tempfile::tempdir().expect("BUG: tempdir");
    let path = dir.path().join("servers.json");
    write_base_manifest(
        &dir.path().join("profile"),
        &[("widget-weather", "2.0.0", "/nix/store/widget-weather-2")],
    );
    let base_url = spawn_index_server(index_json(&[(
        "widget-weather",
        "1.0.0",
        "/nix/store/widget-weather-1",
    )]))
    .await;
    write_enabled_server(&path, &base_url);
    let upgrader = PackageUpgrader::with_store(
        test_nix_config(dir.path(), &path),
        StubStore(StubEstimate::Transient),
    );

    let probe = upgrader
        .probe(None, EstimateMode::Skip, &["widget-weather".to_owned()])
        .await;

    assert!(
        matches!(probe, PackageProbe::UpToDate),
        "a feed rolled back to 1.0.0 must not offer a downgrade, got {probe:?}"
    );
}
