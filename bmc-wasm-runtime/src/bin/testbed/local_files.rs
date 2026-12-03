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
