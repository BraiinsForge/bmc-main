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

//! Local files the operator names for the widget's file params.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bmc_widget_manifest::{FileHash, ItemShape, Manifest, ParamKey, ParamValue, Scalar, Shape};
use sha2::{Digest as _, Sha256};

use super::TestbedApp;
use super::view::{Delivery, ViewCommand};

/// Hashes each named file once per change, since the sidebar validates every frame.
#[derive(Default)]
pub(crate) struct LocalFiles {
    hashed: HashMap<PathBuf, (u64, SystemTime, FileHash)>,
}

impl LocalFiles {
    /// The draft with each file value's local path replaced by the file's SHA-256,
    /// as the web app would send it, and the files those hashes name.
    /// A file value is a param, a list item or a field of an object row.
    /// A value naming no readable file stays as typed, for the validator to refuse.
    pub(crate) fn resolve(
        &mut self,
        manifest: &Manifest,
        draft: &BTreeMap<ParamKey, ParamValue>,
    ) -> (BTreeMap<ParamKey, ParamValue>, HashMap<FileHash, PathBuf>) {
        let mut files = HashMap::new();
        let mut resolved = draft.clone();
        for (key, value) in &mut resolved {
            let Some(definition) = manifest.params.get(key) else {
                continue;
            };
            match definition.kind.shape() {
                Shape::Scalar(scalar) => self.resolve_value(scalar, value, &mut files),
                Shape::Array(array) => {
                    if let ParamValue::List(items) = value {
                        for item in items {
                            self.resolve_item(array.items.shape(), item, &mut files);
                        }
                    }
                }
            }
        }
        (resolved, files)
    }

    fn resolve_item(
        &mut self,
        shape: ItemShape<'_>,
        item: &mut ParamValue,
        files: &mut HashMap<FileHash, PathBuf>,
    ) {
        match shape {
            ItemShape::Scalar(scalar) => self.resolve_value(scalar, item, files),
            ItemShape::Object(object) => {
                if let ParamValue::Object(row) = item {
                    for (key, field) in &object.fields {
                        if let Some(value) = row.get_mut(key) {
                            self.resolve_value(field.kind.as_scalar(), value, files);
                        }
                    }
                }
            }
        }
    }

    fn resolve_value(
        &mut self,
        scalar: Scalar<'_>,
        value: &mut ParamValue,
        files: &mut HashMap<FileHash, PathBuf>,
    ) {
        if let (Scalar::File(_), ParamValue::String(path)) = (scalar, &mut *value)
            && let Some(hash) = self.hash(Path::new(path.as_str()))
        {
            files.insert(hash.clone(), PathBuf::from(path.as_str()));
            hash.as_str().clone_into(path);
        }
    }

    fn hash(&mut self, path: &Path) -> Option<FileHash> {
        let meta = std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)?;
        let stamp = (meta.len(), meta.modified().ok()?);
        if let Some((len, modified, hash)) = self.hashed.get(path)
            && (*len, *modified) == stamp
        {
            return Some(hash.clone());
        }
        let mut hasher = Sha256::new();
        std::io::copy(&mut File::open(path).ok()?, &mut hasher).ok()?;
        let hash = FileHash::parse(&format!("{:x}", hasher.finalize()))
            .expect("BUG: a SHA-256 in lower hex is a file id");
        self.hashed
            .insert(path.to_path_buf(), (stamp.0, stamp.1, hash.clone()));
        Some(hash)
    }
}

impl TestbedApp {
    /// Hand every tile the files the params name.
    pub(super) fn apply_files_update(&mut self, files: HashMap<FileHash, PathBuf>) {
        if files == self.state().files {
            return;
        }
        for view in self.stage.tiles_mut() {
            view.send(ViewCommand::Deliver(Delivery::Files(files.clone())));
        }
        self.recording_mode.note_files(&files);
        self.state_mut().files = files;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::fs::File;

    use bmc_widget_manifest::{FileHash, Manifest, ParamKey, ParamValue};
    use serde_json::json;

    use super::LocalFiles;

    /// SHA-256 of `abc`.
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn manifest() -> Manifest {
        json!({
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "0.1.0",
            "name": "X",
            "description": "Local files fixture",
            "binary": "bin/x",
            "supported_viewports": [{
                "type": "rectangular",
                "min_width": 317,
                "max_width": 317,
                "min_height": 238,
                "max_height": 238,
            }],
            "params": {
                "photo": {"type": "file", "format": "image", "name": "P", "optional": true},
                "gallery": {
                    "name": "G",
                    "type": "array",
                    "items": {"type": "file", "format": "image"},
                    "max_items": 4,
                },
                "slides": {
                    "name": "S",
                    "type": "array",
                    "items": {
                        "type": "object",
                        "fields": {
                            "picture": {"name": "P", "type": "file", "format": "image"},
                            "caption": {"name": "C", "type": "string", "optional": true},
                        },
                    },
                    "max_items": 4,
                },
            },
        })
        .to_string()
        .parse()
        .expect("BUG: the local files fixture must be a valid manifest")
    }

    fn draft(key: &str, value: &str) -> BTreeMap<ParamKey, ParamValue> {
        let manifest = manifest();
        let key = manifest
            .params
            .keys()
            .find(|k| k.as_str() == key)
            .expect("BUG: the fixture declares the key")
            .clone();
        BTreeMap::from([(key, ParamValue::String(value.to_owned()))])
    }

    /// Params from JSON, converted as the sidebar's draft holds them.
    fn typed(values: serde_json::Value) -> BTreeMap<ParamKey, ParamValue> {
        serde_json::from_value::<BTreeMap<ParamKey, serde_json::Value>>(values)
            .expect("BUG: the test values parse")
            .iter()
            .map(|(key, value)| {
                let value = ParamValue::try_from(value).expect("BUG: the test value converts");
                (key.clone(), value)
            })
            .collect()
    }

    fn value(resolved: &BTreeMap<ParamKey, ParamValue>) -> &str {
        match resolved.values().next() {
            Some(ParamValue::String(s)) => s,
            other => panic!("BUG: one string value expected, got {other:?}"),
        }
    }

    #[test]
    fn a_path_naming_no_file_stays_for_the_validator_to_refuse() {
        let (resolved, files) =
            LocalFiles::default().resolve(&manifest(), &draft("photo", "/nonexistent/p"));

        assert_eq!((value(&resolved), files.len()), ("/nonexistent/p", 0));
    }

    #[test]
    fn a_local_file_becomes_its_sha256_as_the_device_would_send() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let path = dir.path().join("p");
        std::fs::write(&path, b"abc").expect("BUG: tempdir is writable");
        let typed_path = path.to_string_lossy().into_owned();

        let (resolved, files) = LocalFiles::default().resolve(
            &manifest(),
            &typed(json!({
                "photo": typed_path,
                "gallery": [typed_path],
                "slides": [{"picture": typed_path, "caption": typed_path}],
            })),
        );

        let id = FileHash::parse(ABC_SHA256).expect("BUG: a SHA-256 is a file id");
        assert_eq!(
            (resolved, files),
            (
                typed(json!({
                    "photo": ABC_SHA256,
                    "gallery": [ABC_SHA256],
                    "slides": [{"picture": ABC_SHA256, "caption": typed_path}],
                })),
                HashMap::from([(id, path)])
            ),
            "a picture param, list item or row field reaches the widget as the id the web app would compute, \
             and the host gets its path; a text field beside it stays as typed"
        );
    }

    #[test]
    fn a_changed_file_is_hashed_again() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let path = dir.path().join("p");
        let typed = draft("photo", &path.to_string_lossy());
        let mut local = LocalFiles::default();
        std::fs::write(&path, b"abc").expect("BUG: tempdir is writable");
        let (first, _) = local.resolve(&manifest(), &typed);

        std::fs::write(&path, b"abcd").expect("BUG: tempdir is writable");
        let (second, _) = local.resolve(&manifest(), &typed);

        assert_ne!(
            value(&first),
            value(&second),
            "a file edited before the next save of its field must resolve to a new id"
        );
    }

    #[test]
    fn a_file_is_hashed_again_only_when_its_time_or_length_changes() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let path = dir.path().join("p");
        let typed = draft("photo", &path.to_string_lossy());
        let mut local = LocalFiles::default();
        std::fs::write(&path, b"abc").expect("BUG: tempdir is writable");
        let written = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .expect("BUG: tempdir files have a time");
        local.resolve(&manifest(), &typed);
        let set_time = |time| {
            File::options()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(time))
                .expect("BUG: tempdir files take a time");
        };

        std::fs::write(&path, b"abd").expect("BUG: tempdir is writable");
        set_time(written);
        let (cached, _) = local.resolve(&manifest(), &typed);
        set_time(written + std::time::Duration::from_secs(1));
        let (rehashed, _) = local.resolve(&manifest(), &typed);

        assert_eq!(
            (value(&cached), value(&rehashed) == ABC_SHA256),
            (ABC_SHA256, false),
            "an unchanged length and time must reuse the hash, since the sidebar resolves every frame; a new time must not"
        );
    }
}
