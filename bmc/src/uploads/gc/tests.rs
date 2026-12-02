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

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use bmc_field_schema::{FileFormat, FileHash};
use bmc_upgrade::widget_package::ArchiveStream;
use bmc_widget_manifest::ParamValue;
use futures::StreamExt as _;
use tokio::sync::RwLock;

use super::UploadCollector;
use crate::config::ConfigHandle;
use crate::test_support::manifest::param_key;
use crate::uploads::{StoreError, UploadRefusal, UploadStore};

const PAST_THE_AGE: Duration = Duration::from_hours(25);
const WITHIN_THE_AGE: Duration = Duration::from_hours(23);

fn hash(fill: char) -> FileHash {
    fill.to_string()
        .repeat(64)
        .parse()
        .expect("BUG: a well-formed test hash")
}

fn put(dir: &Path, hash: &FileHash, len: usize, age: Duration) {
    let path = dir.join(hash.as_str());
    std::fs::write(&path, vec![0_u8; len]).expect("BUG: write a test upload");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("BUG: open for mtime")
        .set_modified(SystemTime::now() - age)
        .expect("BUG: age the test upload");
}

fn arriving(bytes: Vec<u8>) -> ArchiveStream {
    Box::pin(std::io::Cursor::new(bytes))
}

fn tiny_jpeg() -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut out)
        .encode(&[128_u8; 2 * 2 * 3], 2, 2, image::ExtendedColorType::Rgb8)
        .expect("BUG: encode a test JPEG");
    out
}

#[test]
fn an_unreferenced_upload_is_collected_once_the_user_had_a_day_to_save() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let store = UploadStore::new(temp.path().to_path_buf(), 1 << 20);
    put(temp.path(), &hash('a'), 10, PAST_THE_AGE);
    put(temp.path(), &hash('b'), 10, WITHIN_THE_AGE);

    let report = store.sweep(&BTreeSet::new(), SystemTime::now());

    assert_eq!(
        (
            report.removed,
            store.contains(&hash('a')),
            store.contains(&hash('b'))
        ),
        (1, false, true),
        "a day-old upload no widget refers to must go; one waiting for Save in an open dialog stays"
    );
}

#[test]
fn only_the_pictures_an_edit_drops_get_a_fresh_day() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let store = UploadStore::new(temp.path().to_path_buf(), 1 << 20);
    put(temp.path(), &hash('a'), 10, PAST_THE_AGE);
    put(temp.path(), &hash('b'), 10, PAST_THE_AGE);
    let photo = |picture: &FileHash| ParamValue::String(picture.to_string());
    let before = BTreeMap::from([
        (param_key("dropped"), photo(&hash('a'))),
        (param_key("kept"), photo(&hash('b'))),
    ]);
    let after = BTreeMap::from([(param_key("kept"), photo(&hash('b')))]);

    store.restart_dropped(&before, &after);
    store.sweep(&BTreeSet::new(), SystemTime::now());

    assert_eq!(
        (store.contains(&hash('a')), store.contains(&hash('b'))),
        (true, false),
        "a Cancel may restore the dropped picture; one still named has no such wait"
    );
}

fn collector(
    dir: &Path,
    budget: u64,
    config: Arc<RwLock<ConfigHandle>>,
) -> (Arc<UploadStore>, UploadCollector) {
    std::fs::create_dir_all(dir.join("uploads")).expect("BUG: create the store dir");
    let store = Arc::new(UploadStore::new(dir.join("uploads"), budget));
    (Arc::clone(&store), UploadCollector::new(store, config))
}

async fn empty_config(dir: &Path) -> Arc<RwLock<ConfigHandle>> {
    Arc::new(RwLock::new(
        ConfigHandle::init(
            dir.join("bmc-config.json"),
            50,
            50,
            50,
            50,
            bmc_platform::Product::Bmc100,
        )
        .await
        .0,
    ))
}

#[tokio::test]
async fn a_full_budget_sweeps_before_refusing() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let config = empty_config(temp.path()).await;
    let jpeg = tiny_jpeg();
    let budget = u64::try_from(jpeg.len() * 2).expect("BUG: a tiny JPEG's size fits");
    let (store, collector) = collector(temp.path(), budget, config);
    put(
        &temp.path().join("uploads"),
        &hash('a'),
        jpeg.len() * 2,
        PAST_THE_AGE,
    );

    collector
        .store(hash('b'), FileFormat::Image, arriving(jpeg))
        .await
        .expect("the stale upload must make room for the new one");

    assert!(store.contains(&hash('b')));
    assert!(!store.contains(&hash('a')));
}

#[tokio::test]
async fn a_budget_full_of_referenced_uploads_refuses() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let config = empty_config(temp.path()).await;
    let held = hash('a');
    // No package backs this widget: its hash-shaped value alone must keep the file.
    let scene = crate::scene::Scene::fullscreen(
        uuid::Uuid::new_v4(),
        BTreeMap::from([(param_key("photo"), ParamValue::String(held.to_string()))]),
    );
    config.write().await.scenes_mut().insert(scene.id, scene);
    let jpeg = tiny_jpeg();
    let budget = u64::try_from(jpeg.len() * 2).expect("BUG: a tiny JPEG's size fits");
    let (store, collector) = collector(temp.path(), budget, config);
    put(
        &temp.path().join("uploads"),
        &held,
        jpeg.len() * 2,
        PAST_THE_AGE,
    );

    let refusal = collector
        .store(hash('b'), FileFormat::Image, arriving(jpeg))
        .await
        .expect_err("a sweep that frees nothing leaves the budget full");

    assert!(matches!(
        refusal,
        StoreError::Refused(UploadRefusal::NoSpace)
    ));
    assert!(
        store.contains(&held),
        "a widget's picture must not be collected to make room"
    );
    assert_eq!(
        std::fs::read_dir(temp.path().join("uploads"))
            .expect("BUG: list the store dir")
            .count(),
        1,
        "the refused upload must not stay behind as a partial file"
    );
}

#[tokio::test]
async fn a_picture_in_a_list_or_in_a_list_row_is_referenced() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let config = empty_config(temp.path()).await;
    let in_list = hash('a');
    let in_row = hash('b');
    let scene = crate::scene::Scene::fullscreen(
        uuid::Uuid::new_v4(),
        BTreeMap::from([
            (
                param_key("photos"),
                ParamValue::List(vec![ParamValue::String(in_list.to_string())]),
            ),
            (
                param_key("slides"),
                ParamValue::List(vec![ParamValue::Object(BTreeMap::from([(
                    param_key("picture"),
                    ParamValue::String(in_row.to_string()),
                )]))]),
            ),
        ]),
    );
    config.write().await.scenes_mut().insert(scene.id, scene);

    let referenced = super::referenced_hashes(&*config.read().await);

    assert_eq!(
        referenced,
        BTreeSet::from([in_list, in_row]),
        "a photo frame's pictures sit in a list, and a sweep must not take them"
    );
}

#[test]
fn a_sweep_still_runs_after_an_upload_panicked() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let store = UploadStore::new(temp.path().to_path_buf(), 1 << 20);
    put(temp.path(), &hash('a'), 10, PAST_THE_AGE);
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _writing = store.writing.lock();
        panic!("a decoder panicked on a hostile picture");
    }));
    assert!(poisoned.is_err());

    let report = store.sweep(&BTreeSet::new(), SystemTime::now());

    assert_eq!(
        report.removed, 1,
        "one bad upload must not stop collection until a restart"
    );
}

#[tokio::test]
async fn an_upload_that_breaks_off_is_aborted_and_leaves_nothing() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let config = empty_config(temp.path()).await;
    let (store, collector) = collector(temp.path(), 1 << 20, config);
    let broken: ArchiveStream =
        Box::pin(tokio_util::io::StreamReader::new(futures::stream::iter([
            Ok(bytes::Bytes::from(tiny_jpeg())),
            Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted)),
        ])));

    let outcome = collector.store(hash('a'), FileFormat::Image, broken).await;

    assert!(matches!(outcome, Err(StoreError::Aborted)), "{outcome:?}");
    assert!(!store.contains(&hash('a')));
    assert_eq!(
        std::fs::read_dir(temp.path().join("uploads"))
            .expect("BUG: list the store dir")
            .count(),
        0,
        "the part that arrived must not stay behind"
    );
}

#[tokio::test]
async fn an_upload_whose_request_is_dropped_mid_body_leaves_no_part() {
    let temp = tempfile::tempdir().expect("BUG: tempdir");
    let config = empty_config(temp.path()).await;
    let (store, collector) = collector(temp.path(), 1 << 20, config);
    let stalled: ArchiveStream = Box::pin(tokio_util::io::StreamReader::new(
        futures::stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from(tiny_jpeg()))])
            .chain(futures::stream::pending()),
    ));
    let files_in_store = || {
        std::fs::read_dir(temp.path().join("uploads"))
            .expect("BUG: list the store dir")
            .count()
    };

    let mut storing = Box::pin(collector.store(hash('a'), FileFormat::Image, stalled));
    tokio::time::timeout(Duration::from_secs(10), async {
        while files_in_store() == 0 {
            tokio::select! {
                outcome = &mut storing => panic!("a stalled upload must not end: {outcome:?}"),
                () = tokio::time::sleep(Duration::from_millis(5)) => {}
            }
        }
    })
    .await
    .expect("the upload's part appears once its first bytes arrive");
    drop(storing);

    assert!(!store.contains(&hash('a')));
    assert_eq!(
        files_in_store(),
        0,
        "a client gone mid-body must not leave its part until the sweep a day later"
    );
}
