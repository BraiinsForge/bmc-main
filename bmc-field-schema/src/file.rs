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
use std::fmt;
use std::str::FromStr;

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::validate::key_path;
use crate::{
    ItemShape, ListItems, ParamDefinition, ParamKey, ParamValue, Scalar, ScalarKind, Shape,
};

/// The options of a [`ParamKind::File`](crate::ParamKind::File) field: a file the operator uploads.
/// It has no `default_value`, as a manifest cannot ship an upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(inline)]
pub struct FileParam {
    /// What the upload must be.
    pub format: FileFormat,
}

/// What a file param accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileFormat {
    /// A picture.
    Image,
}

/// A file value: the SHA-256 of the picked file as 64 lowercase hex digits.
/// The device stores the upload, a re-encode, under it, so it is no checksum of the stored bytes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileHash(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("not a SHA-256 in 64 lowercase hex digits")]
pub struct InvalidFileHash;

impl FileHash {
    const LEN: usize = 64;

    pub fn parse(s: &str) -> Result<Self, InvalidFileHash> {
        let lower_hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        if s.len() == Self::LEN && s.bytes().all(lower_hex) {
            Ok(Self(s.to_owned()))
        } else {
            Err(InvalidFileHash)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for FileHash {
    type Err = InvalidFileHash;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for FileHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The files `params` hold where `definitions` declares a file:
/// a param, a list item or a field of an object row.
/// A malformed value names no file and is skipped.
#[must_use]
pub fn file_hashes(
    definitions: &IndexMap<ParamKey, ParamDefinition>,
    params: &BTreeMap<ParamKey, ParamValue>,
) -> BTreeSet<FileHash> {
    file_refs(definitions, params)
        .into_iter()
        .map(|(_, hash)| hash)
        .collect()
}

/// Each file [`file_hashes`] finds, with the path a [`Violation`](crate::Violation) gives its value:
/// `["photo"]`, `["photos"][0]`, `["slides"][0]["picture"]`.
#[must_use]
pub fn file_refs(
    definitions: &IndexMap<ParamKey, ParamDefinition>,
    params: &BTreeMap<ParamKey, ParamValue>,
) -> Vec<(String, FileHash)> {
    let mut refs = Vec::new();
    for (key, definition) in definitions {
        let Some(value) = params.get(key) else {
            continue;
        };
        let path = key_path(key.as_str());
        match definition.kind.shape() {
            Shape::Scalar(scalar) => push_file(scalar, value, path, &mut refs),
            Shape::Array(array) => {
                if let ParamValue::List(items) = value {
                    for (i, item) in items.iter().enumerate() {
                        push_item_files(
                            array.items.shape(),
                            item,
                            &format!("{path}[{i}]"),
                            &mut refs,
                        );
                    }
                }
            }
        }
    }
    refs
}

fn push_item_files(
    shape: ItemShape<'_>,
    item: &ParamValue,
    path: &str,
    refs: &mut Vec<(String, FileHash)>,
) {
    match shape {
        ItemShape::Scalar(scalar) => push_file(scalar, item, path.to_owned(), refs),
        ItemShape::Object(object) => {
            if let ParamValue::Object(row) = item {
                for (key, field) in &object.fields {
                    if let Some(value) = row.get(key) {
                        push_file(
                            field.kind.as_scalar(),
                            value,
                            format!("{path}{}", key_path(key.as_str())),
                            refs,
                        );
                    }
                }
            }
        }
    }
}

fn push_file(
    scalar: Scalar<'_>,
    value: &ParamValue,
    path: String,
    refs: &mut Vec<(String, FileHash)>,
) {
    if let (Scalar::File(_), ParamValue::String(s)) = (scalar, value)
        && let Ok(hash) = FileHash::parse(s)
    {
        refs.push((path, hash));
    }
}

impl ListItems {
    /// Whether an item is a file or has a file field.
    pub(crate) fn hold_files(&self) -> bool {
        match self.shape() {
            ItemShape::Scalar(scalar) => matches!(scalar, Scalar::File(_)),
            ItemShape::Object(object) => object
                .fields
                .values()
                .any(|field| matches!(field.kind, ScalarKind::File(_))),
        }
    }
}
