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

/// The largest stored file a file param may name, in bytes.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;

/// How far into a stored file its header is read; a header past it is refused.
/// The web app's re-encode keeps none of a camera's metadata, so its header ends well within this.
pub const FILE_HEADER_BYTES: u64 = 64 * 1024;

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{FieldSchemaError, MissingValues, UnreadableValue, ViolationKind, validate_values};

    fn hash(digit: char) -> String {
        digit.to_string().repeat(FileHash::LEN)
    }

    fn definition(json: serde_json::Value) -> ParamDefinition {
        let mut definition: ParamDefinition =
            serde_json::from_value(json).expect("BUG: the test param parses");
        definition.normalize();
        definition
    }

    fn rejection(json: serde_json::Value) -> String {
        match definition(json).validate("x") {
            Err(FieldSchemaError::InvalidParam { reason, .. }) => reason,
            other => panic!("BUG: expected an InvalidParam rejection, got {other:?}"),
        }
    }

    fn photo() -> serde_json::Value {
        json!({ "name": "Photo", "type": "file", "format": "image", "optional": true })
    }

    fn violation_kinds(fields: serde_json::Value, values: serde_json::Value) -> Vec<ViolationKind> {
        let fields: IndexMap<ParamKey, ParamDefinition> =
            serde_json::from_value(fields).expect("BUG: the test fields parse");
        let values: BTreeMap<String, Result<ParamValue, UnreadableValue>> = typed(values)
            .into_iter()
            .map(|(key, value)| (key.as_str().to_owned(), Ok(value)))
            .collect();
        validate_values(&fields, &values, MissingValues::Default)
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|violation| violation.kind)
            .collect()
    }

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

    #[test]
    fn a_file_param_keeps_its_manifest_form() {
        let json = photo();
        let back = serde_json::to_value(definition(json.clone())).expect("BUG: serialize");
        assert_eq!(back, json);
    }

    #[test]
    fn a_required_file_param_is_refused_as_a_manifest_cannot_ship_an_upload() {
        let reason = rejection(json!({ "name": "Photo", "type": "file", "format": "image" }));
        assert!(reason.contains("must be optional"), "{reason}");
    }

    #[test]
    fn an_optional_file_param_needs_no_default() {
        definition(photo())
            .validate("x")
            .expect("BUG: an optional file param without a default must validate");
    }

    #[test]
    fn a_list_holding_files_refuses_a_default_even_a_well_formed_one() {
        let lists = [
            json!({
                "name": "Gallery",
                "type": "array",
                "items": { "type": "file", "format": "image" },
                "max_items": 4,
                "default_value": [hash('a')],
            }),
            json!({
                "name": "Slides",
                "type": "array",
                "items": {
                    "type": "object",
                    "fields": {
                        "caption": { "name": "Caption", "type": "string" },
                        "picture": { "name": "Picture", "type": "file", "format": "image", "optional": true },
                    },
                },
                "max_items": 4,
                "default_value": [{ "caption": "Home", "picture": null }],
            }),
        ];
        for list in lists {
            let reason = rejection(list);
            assert!(reason.contains("cannot have a default_value"), "{reason}");
        }
    }

    fn slides() -> serde_json::Value {
        json!({
            "name": "Slides",
            "type": "array",
            "items": {
                "type": "object",
                "fields": {
                    "picture": { "name": "Picture", "type": "file", "format": "image" },
                    "caption": { "name": "Caption", "type": "string", "optional": true },
                },
            },
            "max_items": 4,
        })
    }

    #[test]
    fn a_required_file_field_of_a_row_is_accepted_without_a_default() {
        definition(slides())
            .validate("x")
            .expect("BUG: a required row file field starts blank, so it needs no default");
    }

    #[test]
    fn a_row_without_its_required_file_is_refused() {
        let kinds = violation_kinds(
            json!({ "slides": slides() }),
            json!({ "slides": [{ "caption": "Home" }] }),
        );
        assert!(kinds.contains(&ViolationKind::Required), "{kinds:?}");
    }

    #[test]
    fn a_file_value_passes_as_a_sha256() {
        let kinds = violation_kinds(json!({ "photo": photo() }), json!({ "photo": hash('0') }));
        assert!(kinds.is_empty(), "{kinds:?}");
    }

    #[test]
    fn a_file_value_that_is_no_sha256_is_refused() {
        let malformed = [
            json!(hash('A')),
            json!(hash('g')),
            json!("a".repeat(FileHash::LEN - 1)),
            json!(format!("{}0", hash('a'))),
            json!("/mnt/data/bmc/uploads/x"),
            json!(42),
        ];
        for value in malformed {
            let kinds = violation_kinds(json!({ "photo": photo() }), json!({ "photo": value }));
            assert_eq!(kinds, [ViolationKind::NotFileHash], "{value}");
        }
    }

    fn mixed_definitions() -> IndexMap<ParamKey, ParamDefinition> {
        serde_json::from_value(json!({
            "photo": photo(),
            "gallery": {
                "name": "Gallery",
                "type": "array",
                "items": { "type": "file", "format": "image" },
                "max_items": 4,
            },
            "slides": slides(),
            "note": { "name": "Note", "type": "string", "optional": true },
        }))
        .expect("BUG: the test definitions parse")
    }

    fn mixed_params() -> BTreeMap<ParamKey, ParamValue> {
        typed(json!({
            "photo": hash('1'),
            "gallery": [hash('2'), "not-a-hash"],
            "slides": [{ "picture": hash('3'), "caption": hash('4') }],
            "note": hash('5'),
        }))
    }

    #[test]
    fn file_refs_finds_each_file_under_the_path_a_violation_names_its_value_by() {
        let refs: BTreeSet<_> = file_refs(&mixed_definitions(), &mixed_params())
            .into_iter()
            .map(|(path, hash)| (path, hash.as_str().to_owned()))
            .collect();
        assert_eq!(
            refs,
            BTreeSet::from([
                (r#"["photo"]"#.to_owned(), hash('1')),
                (r#"["gallery"][0]"#.to_owned(), hash('2')),
                (r#"["slides"][0]["picture"]"#.to_owned(), hash('3')),
            ]),
            "a file in a param, a list item or a row field is found; a malformed item and a \
             hash-looking string field are not. The save check files a lost picture under the path, \
             and the web app marks that row"
        );
    }
}
