// Copyright (C) 2025  Braiins Systems s.r.o.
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

//! Widget manifest types — the on-disk schema for `manifest.json`.
//!
//! The structure here is the source of truth for what a widget's `manifest.json` file may contain.
//! Field-level semantics are documented on each type and variant with `///` doc comments;
//! Those comments are propagated through `schemars` into the generated JSON Schema
//! as `description` properties, which is how the schema's editor tooling surfaces them.
//!
//! Validation has two layers. Structural constraints expressible in JSON Schema
//! (length caps, regex patterns, exclusive numeric bounds, required-fields-by-variant)
//! are encoded on the types via `schemars` attributes and enforced by any JSON Schema validator.
//!
//! Cross-field invariants that JSON Schema cannot describe live in [`Manifest::from_str`] and friends.
//! Examples:
//!
//!  - `default_value` lies within `[min, max]`
//!  - `default_value` is in `enum_values`
//!  - `+0.0` / `-0.0` collide in double enum dedup
//!
//! See the per-type docs for the complete split.

use std::fmt;
use std::io::Read;
use std::path::{Component, PathBuf};
use std::str::FromStr;

pub use bmc_field_schema::credential;
pub use bmc_field_schema::{
    ArrayParam, BooleanParam, DoubleOption, DoubleParam, EnumControl, FILE_HEADER_BYTES,
    FieldSchemaError, FileFormat, FileHash, FileParam, IntegerOption, IntegerParam, ItemShape,
    ListItems, MAX_ARRAY_ITEMS, MAX_FILE_BYTES, MAX_PARAM_KEY_LENGTH, MAX_PARAM_STRING_LENGTH,
    MissingValues, ObjectParam, ParamDefinition, ParamKey, ParamKind, ParamValue,
    ParamValueConversionError, RowUniqueness, Scalar, ScalarField, ScalarKind, Shape, StringFormat,
    StringOption, StringParam, TimezoneParam, Violation, f64_canonical_bits, validate_values,
};
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;
use uuid::Uuid;

mod widget_dirs;

pub use widget_dirs::{MAX_WIDGET_DIR_DEPTH, widget_dirs};

pub type CredentialKey = ParamKey;

const MAX_NAME_LENGTH: usize = 50;
const MAX_SUBNAME_LENGTH: usize = 30;
/// Semver puts no cap on pre-release and build parts.
const MAX_VERSION_LENGTH: usize = 64;
const MAX_DESCRIPTION_LENGTH: usize = 200;
/// Shorter than the widget's own name: a slot label sits inline beside a picker.
const MAX_CREDENTIAL_LABEL_LENGTH: usize = 40;
const MAX_CONFIG_HELP_LENGTH: usize = 2_000;

/// Errors produced by [`Manifest::from_str`] and the structural / semantic
/// validators it dispatches to. Each variant names the rule that was violated,
/// so a downstream caller can surface them without re-parsing the message.
#[derive(Debug, Error)]
pub enum ManifestError {
    /// JSON could not be parsed at all, or violated a `#[serde(...)]`
    /// schema constraint (e.g. wrong literal type on `default_value`).
    #[error("failed to parse manifest JSON: {0}")]
    ParseError(#[from] serde_json::Error),

    /// The `uid` field was not a syntactically-valid UUID.
    #[error("invalid UUID: {0}")]
    InvalidUuid(#[from] uuid::Error),

    /// The `uid` field parsed as a UUID but was not version 4.
    /// Widgets are required to use random UUIDs so that
    /// any new widget gets a fresh identifier without coordination.
    #[error("UUID must be version 4, got version {0}")]
    InvalidUuidVersion(usize),

    /// The `version` field could not be parsed as a semver string.
    #[error("invalid version '{version}': {source}")]
    InvalidVersion {
        version: String,
        source: semver::Error,
    },

    /// The `version` field exceeded the declared length cap.
    #[error("version exceeds maximum length of {max} characters")]
    VersionTooLong { max: usize },

    /// The `name` field exceeded the declared length cap.
    #[error("name exceeds maximum length of {max} characters")]
    NameTooLong { max: usize },

    /// The `subname` field exceeded the declared length cap.
    #[error("subname exceeds maximum length of {max} characters")]
    SubnameTooLong { max: usize },

    /// The `description` field exceeded the declared length cap.
    #[error("description exceeds maximum length of {max} characters")]
    DescriptionTooLong { max: usize },

    /// A credential slot's `label` exceeded the declared length cap.
    #[error("credential slot {slot:?}: label exceeds maximum length of {max} characters")]
    CredentialLabelTooLong { slot: String, max: usize },

    /// A credential slot's `description` exceeded the declared length cap.
    #[error("credential slot {slot:?}: description exceeds maximum length of {max} characters")]
    CredentialDescriptionTooLong { slot: String, max: usize },

    /// The `config_help` field exceeded the declared length cap.
    #[error("config_help exceeds maximum length of {max} characters")]
    ConfigHelpTooLong { max: usize },

    /// `supported_viewports` was empty after compatibility normalization.
    #[error("supported_viewports must not be empty")]
    EmptyViewports,

    /// A viewport constraint violated a numeric rule (zero provided bound, or min > max).
    #[error("invalid viewport constraint: {0}")]
    InvalidViewport(String),

    /// Two viewport constraints had identical display type and all six bounds.
    #[error("duplicate viewport constraint")]
    DuplicateViewport,

    /// A `settings` entry was not a recognised [`SettingKey`] variant.
    #[error("invalid setting key: {0}")]
    InvalidSettingKey(String),

    /// A field-schema validation failure in the manifest's `params` map,
    /// forwarded from the shared field-schema validator.
    #[error(transparent)]
    Field(#[from] FieldSchemaError),

    /// Lists the valid ids inline: discovery only logs this plus the manifest path.
    #[error("credential slot {slot:?}: unknown credential type {type_id:?} (valid types: {valid})")]
    UnknownCredentialType {
        slot: String,
        type_id: String,
        valid: String,
    },

    #[error("credential slot {slot:?}: label must not be empty")]
    EmptyCredentialLabel { slot: String },

    #[error("program path {0:?} must be relative and stay inside the package")]
    ProgramOutsidePackage(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RawManifest {
    uid: Uuid,
    version: String,
    name: String,
    #[serde(default)]
    subname: Option<String>,
    description: String,
    #[serde(default)]
    config_help: Option<String>,
    #[serde(default)]
    author: Option<Author>,
    binary: PathBuf,
    #[serde(default)]
    icon: Option<PathBuf>,
    #[serde(default)]
    category: WidgetCategory,
    #[serde(default)]
    settings: Vec<SettingKey>,
    #[serde(default)]
    supported_viewports: Vec<WidgetViewportConstraint>,
    #[serde(
        default,
        deserialize_with = "bmc_field_schema::deserialize_unique_params"
    )]
    params: IndexMap<ParamKey, ParamDefinition>,
    #[serde(default, deserialize_with = "deserialize_unique_credentials")]
    credentials: IndexMap<CredentialKey, CredentialSlot>,
    #[serde(default)]
    programs: Programs,
}

fn deserialize_unique_credentials<'de, D>(
    deserializer: D,
) -> Result<IndexMap<CredentialKey, CredentialSlot>, D::Error>
where
    D: Deserializer<'de>,
{
    bmc_field_schema::deserialize_unique_keyed(deserializer, "credential slot")
}

/// Helper programs a package ships beside its binary, run by the BMC application rather than the compositor.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Programs {
    /// Rewrites a widget instance's stored params when their stamp predates this package version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params_migrator: Option<ProgramEntry>,
}

impl Programs {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.params_migrator.is_none()
    }
}

/// One helper program: where it is and which protocol it speaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProgramEntry {
    /// Program path, relative to the widget directory; no absolute paths or `..`.
    #[schemars(with = "String")]
    pub path: PathBuf,
    /// Protocol version of the program's stdin/stdout contract.
    /// A version the BMC application does not implement is skipped with a warning.
    // Wire-format number, hence `u32`.
    #[serde(default)]
    pub protocol: u32,
}

impl ProgramEntry {
    /// The path comes from an uploaded manifest;
    /// one that leaves the package could name any program on the device.
    fn validate(&self) -> Result<(), ManifestError> {
        let mut components = self.path.components().peekable();
        let inside = components.peek().is_some()
            && components.all(|component| matches!(component, Component::Normal(_)));
        if inside {
            Ok(())
        } else {
            Err(ManifestError::ProgramOutsidePackage(self.path.clone()))
        }
    }
}

/// One credential slot a widget declares: which kind of account it accepts, and how the operator
/// sees it in the picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CredentialSlot {
    /// Id of the credential type this slot accepts,
    /// from the firmware catalog ([`credential::builtins`]).
    #[serde(rename = "type")]
    pub type_id: String,
    /// Operator-facing slot label, shown beside the account picker.
    /// Must not be blank, and is capped like the widget's own name
    /// — it reaches the editor's picker unabridged.
    #[schemars(length(max = 40))]
    pub label: String,
    /// Help text shown under the picker, for a slot whose label leaves something unsaid.
    /// Optional on purpose: requiring it only buys descriptions that restate the label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 200))]
    pub description: Option<String>,
    /// Whether the widget cannot work without this slot bound.
    ///
    /// Defaults to true: an omitted key means the author did not consider it,
    /// and the cautious reading warns an operator about an unbound slot
    /// rather than staying silent.
    #[serde(default = "required_by_default")]
    pub required: bool,
}

/// `serde(default)` would give `false`, inverting the documented default.
fn required_by_default() -> bool {
    true
}

impl CredentialSlot {
    fn validate(&self, slot: &str) -> Result<(), ManifestError> {
        if self.label.trim().is_empty() {
            return Err(ManifestError::EmptyCredentialLabel {
                slot: slot.to_owned(),
            });
        }

        if self.label.len() > MAX_CREDENTIAL_LABEL_LENGTH {
            return Err(ManifestError::CredentialLabelTooLong {
                slot: slot.to_owned(),
                max: MAX_CREDENTIAL_LABEL_LENGTH,
            });
        }

        if self
            .description
            .as_ref()
            .is_some_and(|d| d.len() > MAX_DESCRIPTION_LENGTH)
        {
            return Err(ManifestError::CredentialDescriptionTooLong {
                slot: slot.to_owned(),
                max: MAX_DESCRIPTION_LENGTH,
            });
        }

        let catalog = credential::builtins();
        if !catalog.iter().any(|t| t.id == self.type_id) {
            let mut valid: Vec<&str> = catalog.iter().map(|t| t.id.as_str()).collect();
            valid.sort_unstable();
            return Err(ManifestError::UnknownCredentialType {
                slot: slot.to_owned(),
                type_id: self.type_id.clone(),
                valid: valid.join(", "),
            });
        }

        Ok(())
    }
}

/// The parsed and validated form of a widget's `manifest.json`.
/// The canonical loader is [`Manifest::from_str`] (and [`Manifest::from_reader`]);
/// They enforce both the JSON Schema-expressible constraints (via the underlying `RawManifest` deserialize)
/// and the cross-field invariants the schema cannot describe.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Manifest {
    /// Stable unique identifier — must be UUID version 4. Used to distinguish widgets at runtime;
    /// never reused once a widget is published.
    #[schemars(with = "String")]
    pub uid: Uuid,
    /// Widget version, in semver.
    #[schemars(with = "String")]
    pub version: semver::Version,
    /// Human-readable widget name, shown in the operator UI.
    /// Capped at 50 characters.
    #[schemars(length(max = 50))]
    pub name: String,
    /// Optional short secondary label, shown grayed beside `name`.
    /// Capped at 30 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 30))]
    pub subname: Option<String>,
    /// One-line widget description, shown in the operator UI.
    /// Capped at 200 characters.
    #[schemars(length(max = 200))]
    pub description: String,
    /// Optional Markdown shown in the operator's widget-config window: a
    /// preface above the parameter fields, and the sole content when the
    /// widget declares no parameters. Capped at 2000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 2000))]
    pub config_help: Option<String>,
    /// Optional author block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Author>,
    /// Path to the widget binary, relative to the widget's directory.
    #[schemars(with = "String")]
    pub binary: PathBuf,
    /// Optional icon path, relative to the widget dir or absolute. Served by BMC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub icon: Option<PathBuf>,
    /// Catalog grouping for the Add-widget picker. Defaults to [`WidgetCategory::Misc`].
    #[serde(default)]
    pub category: WidgetCategory,
    /// System-provided settings the widget wants injected (locale, timezone, night mode, etc.).
    /// Order is preserved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<SettingKey>,
    /// Viewport families this widget supports. Must be non-empty.
    #[schemars(length(min = 1))]
    pub supported_viewports: Vec<WidgetViewportConstraint>,
    /// Per-instance parameter declarations, keyed by [`ParamKey`].
    /// Iteration order matches manifest order.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub params: IndexMap<ParamKey, ParamDefinition>,
    /// Credential slots the operator binds a saved account to, keyed by [`CredentialKey`].
    /// Iteration order matches manifest order.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub credentials: IndexMap<CredentialKey, CredentialSlot>,
    /// Helper programs the package ships.
    #[serde(default, skip_serializing_if = "Programs::is_empty")]
    pub programs: Programs,
}

impl FromStr for Manifest {
    type Err = ManifestError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let raw: RawManifest = serde_json::from_str(s)?;
        Self::from_raw(raw)
    }
}

impl Manifest {
    /// Whether any declared viewport accepts a `shape` surface of
    /// `width`×`height` pixels.
    #[must_use]
    pub fn supports_viewport(&self, shape: ViewportShape, width: u32, height: u32) -> bool {
        self.supported_viewports
            .iter()
            .any(|v| v.admits_size(shape, width, height))
    }

    /// Whether any declared viewport accepts a `shape` surface
    /// of `width`×`height` pixels on a display of `dpi`.
    ///
    /// The DPI bounds are checked on the same constraint that admits the size,
    /// since a widget may declare a different density range per geometry.
    #[must_use]
    pub fn supports_viewport_at_dpi(
        &self,
        shape: ViewportShape,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> bool {
        self.admits_viewport_at_dpi(shape, width, height, dpi)
            .is_ok()
    }

    /// As [`Self::supports_viewport_at_dpi`], but saying which half turned
    /// the viewport away, so a caller can report the two cases differently.
    ///
    /// # Errors
    /// [`ViewportDeclined`], naming which of the geometry or the density
    /// no declared viewport accepts.
    pub fn admits_viewport_at_dpi(
        &self,
        shape: ViewportShape,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<(), ViewportDeclined> {
        let mut fits_size = false;
        for viewport in &self.supported_viewports {
            if !viewport.admits_size(shape, width, height) {
                continue;
            }
            fits_size = true;
            if viewport.admits_dpi(dpi) {
                return Ok(());
            }
        }
        Err(if fits_size {
            ViewportDeclined::Dpi
        } else {
            ViewportDeclined::Geometry
        })
    }

    pub fn from_reader<R: Read>(reader: R) -> Result<Self, ManifestError> {
        let raw: RawManifest = serde_json::from_reader(reader)?;
        Self::from_raw(raw)
    }

    fn from_raw(raw: RawManifest) -> Result<Self, ManifestError> {
        let version =
            semver::Version::parse(&raw.version).map_err(|e| ManifestError::InvalidVersion {
                version: raw.version.clone(),
                source: e,
            })?;

        let mut manifest = Self {
            uid: raw.uid,
            version,
            name: raw.name,
            subname: raw.subname,
            description: raw.description,
            config_help: raw.config_help,
            author: raw.author,
            binary: raw.binary,
            icon: raw.icon,
            category: raw.category,
            settings: raw.settings,
            supported_viewports: raw.supported_viewports,
            params: raw.params,
            credentials: raw.credentials,
            programs: raw.programs,
        };

        for param in manifest.params.values_mut() {
            param.normalize();
        }
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), ManifestError> {
        if self.uid.get_version_num() != 4 {
            return Err(ManifestError::InvalidUuidVersion(
                self.uid.get_version_num(),
            ));
        }

        if self.version.to_string().len() > MAX_VERSION_LENGTH {
            return Err(ManifestError::VersionTooLong {
                max: MAX_VERSION_LENGTH,
            });
        }

        if self.name.len() > MAX_NAME_LENGTH {
            return Err(ManifestError::NameTooLong {
                max: MAX_NAME_LENGTH,
            });
        }

        if self
            .subname
            .as_ref()
            .is_some_and(|s| s.len() > MAX_SUBNAME_LENGTH)
        {
            return Err(ManifestError::SubnameTooLong {
                max: MAX_SUBNAME_LENGTH,
            });
        }

        if self.description.len() > MAX_DESCRIPTION_LENGTH {
            return Err(ManifestError::DescriptionTooLong {
                max: MAX_DESCRIPTION_LENGTH,
            });
        }

        if self
            .config_help
            .as_ref()
            .is_some_and(|s| s.len() > MAX_CONFIG_HELP_LENGTH)
        {
            return Err(ManifestError::ConfigHelpTooLong {
                max: MAX_CONFIG_HELP_LENGTH,
            });
        }

        if self.supported_viewports.is_empty() {
            return Err(ManifestError::EmptyViewports);
        }
        for vp in &self.supported_viewports {
            validate_viewport_constraint(vp)?;
        }
        for (i, a) in self.supported_viewports.iter().enumerate() {
            for b in &self.supported_viewports[i + 1..] {
                if a == b {
                    return Err(ManifestError::DuplicateViewport);
                }
            }
        }

        for (key, param) in &self.params {
            param.validate(key.as_str())?;
        }

        for (key, slot) in &self.credentials {
            slot.validate(key.as_str())?;
        }

        if let Some(migrator) = &self.programs.params_migrator {
            migrator.validate()?;
        }

        Ok(())
    }
}

/// Optional author block on a manifest, surfaced in the operator UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Author {
    /// Author name, as shown in the operator UI.
    pub name: String,
    /// Optional link to a project page or organisation site.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Catalog grouping a widget belongs to, used by the Add-widget picker to
/// section the list. A widget declares exactly one; the field defaults to
/// [`WidgetCategory::Misc`] when absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WidgetCategory {
    /// Miner, fleet, and pool / network mining stats.
    Mining,
    /// Time and date.
    Clock,
    /// Weather and forecast.
    Weather,
    /// Calendar and dated events.
    Calendar,
    /// Space and astronomy.
    Space,
    /// Facts & trivia.
    Knowledge,
    /// Sports results, standings, and live timing.
    Sports,
    /// Diagnostic, demo, and system tools.
    Utility,
    /// Audio, video, and image media.
    Media,
    /// Stock, currency, and crypto prices.
    Finance,
    /// Uncategorized — the default fallback.
    #[default]
    Misc,
}

/// System-provided settings a widget can request, listed in the manifest's `settings` array.
/// Each variant names a category the host injects automatically — the widget does not declare these as params.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SettingKey {
    /// Locale and language settings — the widget receives the configured locale on start.
    Localization,
    /// Time zone settings — the widget receives the configured zone on start and on change.
    Timezone,
    /// Night-mode dimming preference.
    NightMode,
}

/// Why a manifest turned a viewport away.
///
/// The two want different handling: undeclared geometry is a size the widget
/// cannot draw at all, a rejected density only a display it was not built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportDeclined {
    /// No declared viewport takes this shape and size.
    Geometry,
    /// One takes the size, but not at this display's density.
    Dpi,
}

impl fmt::Display for ViewportDeclined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Geometry => {
                f.write_str("the manifest declares no viewport of this shape and size")
            }
            Self::Dpi => {
                f.write_str("the manifest declares this size, but not at this display's dpi")
            }
        }
    }
}

/// Visible viewport shape a widget viewport constraint targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ViewportShape {
    /// Rectangular viewport.
    Rectangular,
    /// Round viewport.
    Round,
}

/// A viewport family a widget author declares support for. Ranges are
/// inclusive on both ends; `None` means unbounded in that direction, while
/// `min_* == max_*` pins one exact value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct WidgetViewportConstraint {
    /// Viewport shape this constraint targets.
    #[serde(rename = "type")]
    pub viewport_shape: ViewportShape,
    /// Inclusive minimum width in pixels, or unbounded.
    pub min_width: Option<u32>,
    /// Inclusive maximum width in pixels, or unbounded.
    pub max_width: Option<u32>,
    /// Inclusive minimum height in pixels, or unbounded.
    pub min_height: Option<u32>,
    /// Inclusive maximum height in pixels, or unbounded.
    pub max_height: Option<u32>,
    /// Inclusive minimum dpi, or unbounded.
    pub min_dpi: Option<u32>,
    /// Inclusive maximum dpi, or unbounded.
    pub max_dpi: Option<u32>,
}

impl WidgetViewportConstraint {
    #[must_use]
    fn admits_size(&self, shape: ViewportShape, width: u32, height: u32) -> bool {
        self.viewport_shape == shape
            && self.min_width.is_none_or(|min| width >= min)
            && self.max_width.is_none_or(|max| width <= max)
            && self.min_height.is_none_or(|min| height >= min)
            && self.max_height.is_none_or(|max| height <= max)
    }

    #[must_use]
    fn admits_dpi(&self, dpi: u32) -> bool {
        self.min_dpi.is_none_or(|min| dpi >= min) && self.max_dpi.is_none_or(|max| dpi <= max)
    }
}

fn validate_viewport_constraint(vp: &WidgetViewportConstraint) -> Result<(), ManifestError> {
    let invalid = |reason: &str| ManifestError::InvalidViewport(reason.to_owned());
    if vp.min_width == Some(0) || vp.max_width == Some(0) {
        return Err(invalid("provided width min/max must be nonzero"));
    }
    if vp.min_height == Some(0) || vp.max_height == Some(0) {
        return Err(invalid("provided height min/max must be nonzero"));
    }
    if vp.min_dpi == Some(0) || vp.max_dpi == Some(0) {
        return Err(invalid("provided dpi min/max must be nonzero"));
    }
    if matches!((vp.min_width, vp.max_width), (Some(min), Some(max)) if min > max) {
        return Err(invalid("min_width > max_width"));
    }
    if matches!((vp.min_height, vp.max_height), (Some(min), Some(max)) if min > max) {
        return Err(invalid("min_height > max_height"));
    }
    if matches!((vp.min_dpi, vp.max_dpi), (Some(min), Some(max)) if min > max) {
        return Err(invalid("min_dpi > max_dpi"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_manifest_json() -> &'static str {
        r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#
    }

    fn full_manifest_json() -> &'static str {
        r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.2.3",
            "name": "Clock",
            "description": "Analog and digital clock display",
            "author": {
                "name": "Braiins",
                "url": "https://braiins.com"
            },
            "binary": "bin/clock",
            "settings": ["localization", "timezone", "nightMode"],
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238},
                {"type":"rectangular","min_width":638,"max_width":638,
                 "min_height":238,"max_height":238},
                {"type":"rectangular","min_width":638,"max_width":638,
                 "min_height":480,"max_height":480},
                {"type":"rectangular","min_width":1280,"max_width":1280,
                 "min_height":480,"max_height":480}
            ],
            "params": {
                "style": {
                    "name": "Clock Style",
                    "type": "string",
                    "description": "Visual style of the clock",
                    "default_value": "digital",
                    "enum_values": [
                        {"value": "digital", "label": "Digital"},
                        {"value": "analog", "label": "Analog"}
                    ]
                },
                "showSeconds": {
                    "name": "Show Seconds",
                    "type": "boolean",
                    "description": "Display seconds on the clock",
                    "default_value": false
                }
            },
            "credentials": {
                "weather": {
                    "type": "generic-token",
                    "label": "Weather service",
                    "description": "Token for the forecast API",
                    "required": true
                },
                "media": {
                    "type": "generic-userpass",
                    "label": "Media server",
                    "required": false
                }
            }
        }"#
    }

    #[test]
    fn parse_minimal_manifest() {
        let manifest = Manifest::from_str(minimal_manifest_json()).expect("BUG: should parse");
        assert_eq!(
            manifest.uid,
            Uuid::parse_str("550e8400-e29b-41d4-a716-446655440000").expect("BUG: valid uuid")
        );
        assert_eq!(manifest.version, semver::Version::new(1, 0, 0));
        assert_eq!(manifest.name, "Test Widget");
        assert_eq!(manifest.description, "A test widget");
        assert_eq!(manifest.binary, PathBuf::from("bin/test"));
        assert_eq!(manifest.supported_viewports.len(), 1);
        assert_eq!(
            manifest.supported_viewports[0].viewport_shape,
            ViewportShape::Rectangular
        );
        assert!(manifest.author.is_none());
        assert!(manifest.icon.is_none());
        assert!(manifest.subname.is_none());
        assert!(manifest.settings.is_empty());
        assert!(manifest.params.is_empty());
    }

    #[test]
    fn parse_subname() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "subname": "Analog",
            "description": "A test widget",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        assert_eq!(manifest.subname.as_deref(), Some("Analog"));
    }

    #[test]
    fn reject_subname_too_long() {
        let json = format!(
            r#"{{
                "uid": "550e8400-e29b-41d4-a716-446655440000",
                "version": "1.0.0",
                "name": "Test Widget",
                "subname": "{}",
                "description": "A test widget",
                "binary": "bin/test",
                "supported_viewports": [
                    {{"type":"rectangular","min_width":317,"max_width":317,
                     "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}}
                ]
            }}"#,
            "x".repeat(MAX_SUBNAME_LENGTH + 1)
        );
        let result = Manifest::from_str(&json);
        assert!(matches!(result, Err(ManifestError::SubnameTooLong { .. })));
    }

    #[test]
    fn parse_config_help() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "config_help": "Use **markdown** here.",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        assert_eq!(
            manifest.config_help.as_deref(),
            Some("Use **markdown** here.")
        );
    }

    #[test]
    fn reject_config_help_too_long() {
        let json = format!(
            r#"{{
                "uid": "550e8400-e29b-41d4-a716-446655440000",
                "version": "1.0.0",
                "name": "Test Widget",
                "description": "A test widget",
                "config_help": "{}",
                "binary": "bin/test",
                "supported_viewports": [
                    {{"type":"rectangular","min_width":317,"max_width":317,
                     "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}}
                ]
            }}"#,
            "x".repeat(MAX_CONFIG_HELP_LENGTH + 1)
        );
        let result = Manifest::from_str(&json);
        assert!(matches!(
            result,
            Err(ManifestError::ConfigHelpTooLong { .. })
        ));
    }

    #[test]
    fn parse_relative_icon() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "icon": "assets/icon.svg",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        assert_eq!(manifest.icon, Some(PathBuf::from("assets/icon.svg")));
    }

    #[test]
    fn parse_absolute_icon() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "icon": "/usr/share/bmc/icons/test.png",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        assert_eq!(
            manifest.icon,
            Some(PathBuf::from("/usr/share/bmc/icons/test.png"))
        );
    }

    #[test]
    fn parse_category() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "category": "mining",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        assert_eq!(manifest.category, WidgetCategory::Mining);
    }

    #[test]
    fn category_defaults_to_misc_when_absent() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        assert_eq!(manifest.category, WidgetCategory::Misc);
    }

    #[test]
    fn reject_unknown_category() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "category": "bogus",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        let result = Manifest::from_str(json);
        assert!(matches!(result, Err(ManifestError::ParseError(_))));
    }

    #[test]
    fn parse_full_manifest() {
        let manifest = Manifest::from_str(full_manifest_json()).expect("BUG: should parse");
        assert_eq!(manifest.version, semver::Version::new(1, 2, 3));
        assert_eq!(manifest.name, "Clock");

        let author = manifest.author.expect("BUG: should have author");
        assert_eq!(author.name, "Braiins");
        assert_eq!(author.url, Some("https://braiins.com".to_owned()));

        let slots: Vec<(&str, &str, bool)> = manifest
            .credentials
            .iter()
            .map(|(key, slot)| (key.as_str(), slot.type_id.as_str(), slot.required))
            .collect();
        assert_eq!(
            slots,
            vec![
                ("weather", "generic-token", true),
                ("media", "generic-userpass", false),
            ],
            "credential slots keep manifest order; an omitted `required` reads true, an explicit false is kept"
        );

        assert_eq!(
            manifest.settings,
            vec![
                SettingKey::Localization,
                SettingKey::Timezone,
                SettingKey::NightMode
            ]
        );
        #[expect(
            clippy::type_complexity,
            reason = "test-only tuple for compact assertion"
        )]
        let viewport_bounds: Vec<(Option<u32>, Option<u32>, Option<u32>, Option<u32>)> = manifest
            .supported_viewports
            .iter()
            .map(|c| (c.min_width, c.max_width, c.min_height, c.max_height))
            .collect();
        assert_eq!(
            viewport_bounds,
            vec![
                (Some(317), Some(317), Some(238), Some(238)),
                (Some(638), Some(638), Some(238), Some(238)),
                (Some(638), Some(638), Some(480), Some(480)),
                (Some(1280), Some(1280), Some(480), Some(480)),
            ]
        );
        assert_eq!(manifest.params.len(), 2);

        let style_param = manifest
            .params
            .get("style")
            .expect("BUG: should have style param");
        assert_eq!(style_param.name, "Clock Style");
        match &style_param.kind {
            ParamKind::String(StringParam { default_value, .. }) => {
                assert_eq!(default_value.as_deref(), Some("digital"));
            }
            ParamKind::Double(_)
            | ParamKind::Integer(_)
            | ParamKind::Boolean(_)
            | ParamKind::Timezone(_)
            | ParamKind::File(_)
            | ParamKind::Array(_) => panic!("BUG: expected String variant"),
        }
    }

    #[test]
    fn reject_non_v4_uuid() {
        let json = r#"{
            "uid": "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}]
        }"#;
        let result = Manifest::from_str(json);
        assert!(matches!(result, Err(ManifestError::InvalidUuidVersion(1))));
    }

    #[test]
    fn reject_invalid_semver() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "not-a-version",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}]
        }"#;
        let result = Manifest::from_str(json);
        assert!(matches!(result, Err(ManifestError::InvalidVersion { .. })));
    }

    #[test]
    fn reject_name_too_long() {
        let long_name = "a".repeat(51);
        let json = format!(
            r#"{{
                "uid": "550e8400-e29b-41d4-a716-446655440000",
                "version": "1.0.0",
                "name": "{long_name}",
                "description": "Test",
                "binary": "bin/test",
                "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}]
            }}"#
        );
        let result = Manifest::from_str(&json);
        assert!(matches!(result, Err(ManifestError::NameTooLong { .. })));
    }

    #[test]
    fn reject_version_too_long() {
        let manifest = |version: &str| {
            Manifest::from_str(&format!(
                r#"{{
                    "uid": "550e8400-e29b-41d4-a716-446655440000",
                    "version": "{version}",
                    "name": "Test",
                    "description": "Test",
                    "binary": "bin/test",
                    "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}]
                }}"#
            ))
        };
        let at_cap = format!("1.0.0-{}", "a".repeat(MAX_VERSION_LENGTH - "1.0.0-".len()));

        assert!(manifest(&at_cap).is_ok());
        assert!(matches!(
            manifest(&format!("{at_cap}a")),
            Err(ManifestError::VersionTooLong { max: 64 })
        ));
    }

    #[test]
    fn reject_param_type_mismatch() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}],
            "params": {
                "flag": {
                    "name": "Flag",
                    "type": "boolean",
                    "default_value": "not a boolean"
                }
            }
        }"#;
        let result = Manifest::from_str(json);
        assert!(matches!(result, Err(ManifestError::ParseError(_))));
    }

    #[test]
    fn accept_number_param_with_constraints() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}],
            "params": {
                "brightness": {
                    "name": "Brightness",
                    "type": "integer",
                    "min": 0,
                    "max": 100,
                    "default_value": 50
                }
            }
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: should parse");
        let param = manifest
            .params
            .get("brightness")
            .expect("BUG: should have brightness");
        match &param.kind {
            ParamKind::Integer(IntegerParam {
                min,
                max,
                default_value,
                ..
            }) => {
                assert_eq!(*min, Some(0));
                assert_eq!(*max, Some(100));
                assert_eq!(*default_value, Some(50));
            }
            ParamKind::String(_)
            | ParamKind::Double(_)
            | ParamKind::Boolean(_)
            | ParamKind::Timezone(_)
            | ParamKind::File(_)
            | ParamKind::Array(_) => panic!("BUG: expected Integer variant"),
        }
    }

    #[test]
    fn param_key_accepts_valid_keys() {
        for key in ["foo", "Foo", "foo-bar", "foo_bar", "a1", "a1-b2_c3"] {
            let json = format!("\"{key}\"");
            let parsed: ParamKey = serde_json::from_str(&json).expect("BUG: valid key must parse");
            assert_eq!(parsed.as_str(), key);
        }
    }

    #[test]
    fn param_key_rejects_invalid_keys() {
        for bad in ["", "1abc", "_foo", "-foo", "123", "foo bar", "foo!", "föö"] {
            let json = format!("\"{bad}\"");
            let res: Result<ParamKey, _> = serde_json::from_str(&json);
            assert!(res.is_err(), "expected reject for {bad:?}");
        }
    }

    #[test]
    fn param_definition_round_trips_each_variant() {
        let cases = [
            serde_json::json!({ "name": "S", "type": "string", "default_value": "x" }),
            serde_json::json!({
                "name": "D",
                "type": "double",
                "default_value": 1.5,
                "min": 0.0,
                "max": 10.0,
            }),
            serde_json::json!({ "name": "I", "type": "integer", "default_value": 2, "min": 1, "max": 5 }),
            serde_json::json!({ "name": "B", "type": "boolean", "default_value": true }),
            serde_json::json!({ "name": "T", "type": "timezone", "default_value": "Europe/Prague" }),
            serde_json::json!({
                "name": "A",
                "type": "array",
                "items": { "type": "integer", "min": 0 },
                "min_items": 1,
                "max_items": 4,
                "default_value": [1, 2],
            }),
            serde_json::json!({
                "name": "L",
                "type": "array",
                "items": {
                    "type": "object",
                    "fields": {
                        "label": { "name": "Label", "type": "string" },
                        "url": { "name": "URL", "type": "string", "format": "uri", "optional": true },
                    },
                },
                "max_items": 4,
                "default_value": [{ "label": "Home", "url": null }],
            }),
        ];
        for case in cases {
            let p: ParamDefinition = serde_json::from_value(case.clone())
                .unwrap_or_else(|e| panic!("BUG: parse {case}: {e}"));
            let back = serde_json::to_value(&p).expect("BUG: serialize");
            let p2: ParamDefinition = serde_json::from_value(back).expect("BUG: re-parse");
            assert_eq!(p, p2);
        }
    }

    #[test]
    fn param_definition_rejects_unknown_type_tag() {
        let json = r#"{"name":"X","type":"color","default_value":"red"}"#;
        assert!(serde_json::from_str::<ParamDefinition>(json).is_err());
    }

    #[test]
    fn integer_default_with_fractional_value_fails_at_parse() {
        let json = r#"{"name":"X","type":"integer","default_value":3.14}"#;
        assert!(serde_json::from_str::<ParamDefinition>(json).is_err());
    }

    #[test]
    fn boolean_default_with_int_fails_at_parse() {
        let json = r#"{"name":"X","type":"boolean","default_value":0}"#;
        assert!(serde_json::from_str::<ParamDefinition>(json).is_err());
    }

    #[test]
    fn validate_required_without_default_fails() {
        let p: ParamDefinition =
            serde_json::from_str(r#"{"name":"X","type":"string"}"#).expect("BUG: parse");
        assert!(matches!(
            p.validate("x"),
            Err(FieldSchemaError::InvalidParam { .. })
        ));
    }

    #[test]
    fn validate_optional_without_default_passes() {
        let p: ParamDefinition =
            serde_json::from_str(r#"{"name":"X","type":"string","optional":true}"#)
                .expect("BUG: parse");
        p.validate("x")
            .expect("BUG: optional without default must validate");
    }

    fn array_param(json: serde_json::Value) -> ParamDefinition {
        serde_json::from_value(json).unwrap_or_else(|e| panic!("BUG: parse array param: {e}"))
    }

    fn array_rejection(json: serde_json::Value) -> String {
        match array_param(json).validate("x") {
            Err(FieldSchemaError::InvalidParam { reason, .. }) => reason,
            other => panic!("BUG: expected an InvalidParam rejection, got {other:?}"),
        }
    }

    fn array_parse_error(json: serde_json::Value) -> String {
        serde_json::from_value::<ParamDefinition>(json)
            .expect_err("BUG: expected the param to fail parsing")
            .to_string()
    }

    #[test]
    fn validate_array_within_its_bounds_passes() {
        array_param(serde_json::json!({
            "name": "S",
            "type": "array",
            "items": { "type": "string" },
            "min_items": 1,
            "max_items": 3,
            "default_value": ["NVDA"],
        }))
        .validate("x")
        .expect("BUG: a default inside min_items..=max_items must validate");
    }

    #[test]
    fn validate_optional_array_fails() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "array",
            "optional": true,
            "items": { "type": "string" },
            "max_items": 3,
        }));
        assert!(reason.contains("cannot be optional"), "{reason}");
    }

    #[test]
    fn validate_array_max_items_outside_its_range_fails() {
        for max_items in [0, MAX_ARRAY_ITEMS + 1] {
            let reason = array_rejection(serde_json::json!({
                "name": "S",
                "type": "array",
                "items": { "type": "string" },
                "max_items": max_items,
            }));
            assert!(
                reason.contains(&format!("max_items must be within 1..={MAX_ARRAY_ITEMS}")),
                "max_items {max_items}: {reason}"
            );
        }
    }

    #[test]
    fn validate_array_min_items_above_max_items_fails() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "array",
            "items": { "type": "string" },
            "min_items": 3,
            "max_items": 2,
            "default_value": ["a", "b", "c"],
        }));
        assert!(reason.contains("min_items (3) > max_items (2)"), "{reason}");
    }

    #[test]
    fn validate_array_default_longer_than_max_items_fails() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "array",
            "items": { "type": "string" },
            "max_items": 1,
            "default_value": ["a", "b"],
        }));
        assert_eq!(reason, "default_value: Must have at most 1 item");
    }

    #[test]
    fn validate_unique_array_default_with_a_repeat_fails() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "array",
            "items": { "type": "string" },
            "max_items": 3,
            "unique_items": true,
            "default_value": ["BTC", "ETH", "BTC"],
        }));
        assert_eq!(reason, "default_value[2]: Repeats item 1!");
    }

    #[test]
    fn validate_unique_object_default_differing_in_one_field_passes() {
        let mut def = links(serde_json::json!([
            { "label": "Home", "value": "https://braiins.com" },
            { "label": "Home", "value": "https://braiins.com/pool" },
        ]));
        def["unique_items"] = serde_json::json!(true);
        array_param(def)
            .validate("x")
            .expect("BUG: rows that differ in any field are distinct");
    }

    #[test]
    fn unique_keys_that_name_no_usable_field_fail_to_parse() {
        for (keys, expected) in [
            (
                serde_json::json!([]),
                "unique_items needs a field key; true compares whole rows",
            ),
            (
                serde_json::json!(["icon"]),
                r#"unique_items names "icon", which is not a field"#,
            ),
            (
                serde_json::json!(["label", "label"]),
                r#"unique_items names "label" twice"#,
            ),
        ] {
            let mut def = links(serde_json::json!([]));
            def["unique_items"] = keys;
            assert_eq!(array_parse_error(def), expected);
        }
    }

    #[test]
    fn validate_unique_key_default_with_a_repeat_fails() {
        let mut def = links(serde_json::json!([
            { "label": "Home", "value": "https://braiins.com" },
            { "label": "Home", "value": "https://braiins.com/pool" },
        ]));
        def["unique_items"] = serde_json::json!(["label"]);
        assert_eq!(
            array_rejection(def),
            r#"default_value[1]["label"]: Same as item 1!"#
        );
    }

    #[test]
    fn validate_unique_items_with_an_item_default_fail() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "array",
            "items": { "type": "string", "default_value": "BTC" },
            "max_items": 3,
            "unique_items": true,
        }));
        assert_eq!(
            reason,
            "an item default_value cannot go with unique_items: \
            every added item would start as a repeat"
        );
    }

    #[test]
    fn validate_unique_keys_with_a_defaulted_key_fail() {
        let mut def = links(serde_json::json!([]));
        def["items"]["fields"]["label"]["default_value"] = serde_json::json!("Home");
        def["unique_items"] = serde_json::json!(["label"]);
        assert_eq!(
            array_rejection(def),
            "key \"label\" cannot have a default_value under unique_items: \
            every added row would start as a repeat"
        );
    }

    #[test]
    fn validate_unique_keys_with_a_defaulted_other_field_pass() {
        let mut def = links(serde_json::json!([]));
        def["items"]["fields"]["value"]["default_value"] = serde_json::json!("https://braiins.com");
        def["unique_items"] = serde_json::json!(["label"]);
        array_param(def)
            .validate("x")
            .expect("BUG: a default on a field unique_items does not name is allowed");
    }

    #[test]
    fn validate_unique_rows_that_start_complete_fail() {
        let mut defaulted = links(serde_json::json!([]));
        defaulted["items"]["fields"]["label"]["default_value"] = serde_json::json!("Home");
        defaulted["unique_items"] = serde_json::json!(true);
        let all_optional = serde_json::json!({
            "name": "L", "type": "array", "max_items": 3, "unique_items": true,
            "items": { "type": "object", "fields": {
                "note": { "name": "Note", "type": "string", "optional": true },
            }},
        });
        let keyed_on_a_toggle = serde_json::json!({
            "name": "L", "type": "array", "max_items": 3, "unique_items": ["shown"],
            "items": { "type": "object", "fields": {
                "label": { "name": "Label", "type": "string", "optional": true },
                "shown": { "name": "Shown", "type": "boolean" },
            }},
        });
        for def in [defaulted, all_optional, keyed_on_a_toggle] {
            assert_eq!(
                array_rejection(def.clone()),
                "unique_items needs a required field a new row leaves blank: \
                otherwise every added row would start as a repeat",
                "{def}"
            );
        }
    }

    #[test]
    fn unique_keys_on_a_scalar_list_fail_to_parse() {
        for keys in [
            serde_json::json!([]),
            serde_json::json!(["label"]),
            serde_json::json!(["label", "label"]),
        ] {
            let reason = array_parse_error(serde_json::json!({
                "name": "S",
                "type": "array",
                "items": { "type": "string" },
                "max_items": 3,
                "unique_items": keys,
            }));
            assert_eq!(
                reason,
                "unique_items names fields, which scalar items lack; true compares whole items"
            );
        }
    }

    #[test]
    fn unique_items_round_trips_and_leaves_false_unwritten() {
        let written = |unique_items: serde_json::Value| {
            let mut def = links(serde_json::json!([]));
            def["unique_items"] = unique_items;
            serde_json::to_value(array_param(def)).expect("BUG: serialize")
        };
        for unique_items in [serde_json::json!(true), serde_json::json!(["label"])] {
            assert_eq!(written(unique_items.clone())["unique_items"], unique_items);
        }
        let json = written(serde_json::json!(false));
        assert!(json.get("unique_items").is_none(), "{json}");
    }

    #[test]
    fn a_malformed_unique_items_says_what_is_wrong() {
        for (unique_items, expected) in [
            (
                serde_json::json!("label"),
                "unique_items as true, false or a list of field keys",
            ),
            (
                serde_json::json!(["Bad Key"]),
                r#"unique_items names an invalid param key "Bad Key""#,
            ),
        ] {
            let mut def = links(serde_json::json!([]));
            def["unique_items"] = unique_items;
            let error = serde_json::from_value::<ParamDefinition>(def)
                .expect_err("BUG: a malformed unique_items must not parse")
                .to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn validate_array_default_item_outside_the_item_bounds_fails() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "array",
            "items": { "type": "integer", "max": 5 },
            "max_items": 2,
            "default_value": [7],
        }));
        assert_eq!(reason, "default_value[0]: Must be at most 5");
    }

    fn links(default_value: serde_json::Value) -> serde_json::Value {
        let mut def = serde_json::json!({
            "name": "L",
            "type": "array",
            "items": {
                "type": "object",
                "fields": {
                    "label": { "name": "Label", "type": "string" },
                    "value": { "name": "URL", "type": "string", "optional": true },
                },
            },
            "max_items": 3,
        });
        def["default_value"] = default_value;
        def
    }

    #[test]
    fn validate_object_items_pass() {
        array_param(links(
            serde_json::json!([{ "label": "Home", "value": "https://braiins.com" }]),
        ))
        .validate("x")
        .expect("BUG: a row with its required field set must validate");
    }

    #[test]
    fn validate_object_items_without_fields_fail() {
        let reason = array_rejection(serde_json::json!({
            "name": "L",
            "type": "array",
            "items": { "type": "object", "fields": {} },
            "max_items": 3,
        }));
        assert!(reason.contains("at least one field"), "{reason}");
    }

    #[test]
    fn validate_object_field_options_name_the_field() {
        let reason = array_rejection(serde_json::json!({
            "name": "L",
            "type": "array",
            "items": {
                "type": "object",
                "fields": {
                    "count": { "name": "Count", "type": "integer", "min": 5, "max": 1 },
                },
            },
            "max_items": 3,
        }));
        assert!(reason.starts_with(r#"items: field "count": "#), "{reason}");
    }

    #[test]
    fn validate_object_default_missing_a_required_field_fails() {
        let reason = array_rejection(links(
            serde_json::json!([{ "value": "https://braiins.com" }]),
        ));
        assert_eq!(reason, r#"default_value[0]["label"]: Missing value!"#);
    }

    #[test]
    fn validate_object_default_with_an_unknown_field_fails() {
        let reason = array_rejection(links(serde_json::json!([{ "label": "Home", "icon": "x" }])));
        assert_eq!(reason, r#"default_value[0]["icon"]: Unknown field!"#);
    }

    /// The list default a normalized param stores, as JSON: `1.0` and `1` compare unequal.
    fn stored_default(json: serde_json::Value) -> serde_json::Value {
        let mut param = array_param(json);
        param.normalize();
        param.validate("x").expect("BUG: the default must validate");
        let ParamKind::Array(array) = param.kind else {
            panic!("BUG: the param under test is a list");
        };
        array
            .default_value
            .iter()
            .map(ParamValue::to_json_value)
            .collect()
    }

    #[test]
    fn a_whole_number_default_for_double_items_is_stored_as_a_double() {
        let stored = stored_default(serde_json::json!({
            "name": "R",
            "type": "array",
            "items": { "type": "double" },
            "max_items": 3,
            "default_value": [1, 0.5],
        }));
        assert_eq!(stored, serde_json::json!([1.0, 0.5]));
    }

    #[test]
    fn a_whole_number_default_for_a_double_field_is_stored_as_a_double() {
        let stored = stored_default(serde_json::json!({
            "name": "R",
            "type": "array",
            "items": {
                "type": "object",
                "fields": { "ratio": { "name": "Ratio", "type": "double" } },
            },
            "max_items": 3,
            "default_value": [{ "ratio": 1 }],
        }));
        assert_eq!(stored, serde_json::json!([{ "ratio": 1.0 }]));
    }

    #[test]
    fn a_default_row_stores_an_omitted_optional_field_as_null() {
        let stored = stored_default(links(serde_json::json!([{ "label": "Home" }])));
        assert_eq!(
            stored,
            serde_json::json!([{ "label": "Home", "value": null }])
        );
    }

    #[test]
    fn validate_refuses_a_default_left_unnormalized() {
        let reason = array_rejection(serde_json::json!({
            "name": "R",
            "type": "array",
            "items": { "type": "double" },
            "max_items": 3,
            "default_value": [1],
        }));
        assert_eq!(
            reason,
            "default_value is not normalized; normalize the param first"
        );
    }

    #[test]
    fn an_empty_default_is_refused_where_a_list_requires_a_value() {
        let text = serde_json::json!({ "name": "S", "type": "string" });
        let mut item = text.clone();
        item["default_value"] = serde_json::json!("");
        let mut field = text.clone();
        field["default_value"] = serde_json::json!("");
        for (def, expected) in [
            (
                serde_json::json!({
                    "name": "L", "type": "array", "items": text, "max_items": 3, "default_value": [""],
                }),
                "default_value[0]: Missing value!",
            ),
            (
                serde_json::json!({ "name": "L", "type": "array", "items": item, "max_items": 3 }),
                "items: default_value: Missing value!",
            ),
            (
                serde_json::json!({
                    "name": "L",
                    "type": "array",
                    "items": { "type": "object", "fields": { "label": field } },
                    "max_items": 3,
                }),
                r#"items: field "label": default_value: Missing value!"#,
            ),
        ] {
            assert_eq!(array_rejection(def), expected);
        }
    }

    #[test]
    fn an_optional_string_may_default_to_empty() {
        array_param(serde_json::json!({
            "name": "S",
            "type": "string",
            "optional": true,
            "default_value": "",
        }))
        .validate("x")
        .expect("BUG: an optional string may default to empty");
    }

    /// The 26.09 image widget's `url`, which installed widget builds still carry.
    fn image_26_09_manifest() -> Result<Manifest, ManifestError> {
        let mut manifest: serde_json::Value =
            serde_json::from_str(minimal_manifest_json()).expect("BUG: the fixture parses");
        manifest["params"] = serde_json::json!({
            "url": {
                "name": "Image URL",
                "description": "URL of the image to display",
                "type": "string",
                "default_value": "",
            },
        });
        Manifest::from_str(&manifest.to_string())
    }

    #[test]
    fn a_required_param_defaulting_to_empty_loads_as_on_26_09() {
        image_26_09_manifest().expect("BUG: a 26.09 widget must stay loadable");
    }

    #[test]
    fn a_required_param_defaulting_to_empty_seeds_a_new_instance() {
        let manifest = image_26_09_manifest().expect("BUG: a 26.09 widget must stay loadable");
        let typed = validate_values(
            &manifest.params,
            &std::collections::BTreeMap::new(),
            MissingValues::Default,
        )
        .expect("BUG: the UI adds an instance from defaults, then asks for the value");
        assert_eq!(typed["url"], ParamValue::String(String::new()));
    }

    #[test]
    fn a_required_param_defaulting_to_empty_still_needs_a_value() {
        let manifest = image_26_09_manifest().expect("BUG: a 26.09 widget must stay loadable");
        let values = std::collections::BTreeMap::from([(
            "url".to_owned(),
            Ok(ParamValue::String(String::new())),
        )]);
        let violations = validate_values(&manifest.params, &values, MissingValues::Reject)
            .expect_err("BUG: the empty default must not become a valid value");
        assert_eq!(
            violations,
            [Violation {
                path: r#"["url"]"#.to_owned(),
                kind: bmc_field_schema::ViolationKind::Required,
            }],
        );
    }

    #[test]
    fn a_string_param_rejects_a_default_over_the_length_cap() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "string",
            "default_value": "x".repeat(MAX_PARAM_STRING_LENGTH + 1),
        }));
        assert_eq!(
            reason,
            format!("default_value: Must be at most {MAX_PARAM_STRING_LENGTH} bytes")
        );
    }

    #[test]
    fn a_string_param_rejects_length_bounds_no_value_can_meet() {
        let over_cap = MAX_PARAM_STRING_LENGTH + 1;
        for (def, expected) in [
            (
                serde_json::json!({ "min_length": 4, "max_length": 2 }),
                "min_length (4) > max_length (2)".to_owned(),
            ),
            (
                serde_json::json!({ "max_length": 0 }),
                format!("max_length must be within 1..={MAX_PARAM_STRING_LENGTH} (got 0)"),
            ),
            (
                serde_json::json!({ "max_length": over_cap }),
                format!("max_length must be within 1..={MAX_PARAM_STRING_LENGTH} (got {over_cap})"),
            ),
            (
                serde_json::json!({ "min_length": over_cap }),
                format!("min_length must be at most {MAX_PARAM_STRING_LENGTH} (got {over_cap})"),
            ),
        ] {
            let mut param = serde_json::json!({ "name": "S", "type": "string", "optional": true });
            param
                .as_object_mut()
                .expect("BUG: the param is an object")
                .extend(
                    def.as_object()
                        .expect("BUG: the bounds are an object")
                        .clone(),
                );
            assert_eq!(array_rejection(param), expected);
        }
    }

    #[test]
    fn a_number_param_rejects_a_blank_unit() {
        for (kind, unit) in [("integer", ""), ("double", "  ")] {
            let reason = array_rejection(serde_json::json!({
                "name": "N",
                "type": kind,
                "optional": true,
                "unit": unit,
            }));
            assert_eq!(
                reason, "unit must not be blank",
                "{kind} with unit {unit:?}"
            );
        }
    }

    #[test]
    fn a_string_param_rejects_a_default_outside_its_length_bounds() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "string",
            "max_length": 3,
            "default_value": "BTCUSD",
        }));
        assert_eq!(reason, "default_value: Must be at most 3 characters");
    }

    #[test]
    fn a_string_param_rejects_an_option_outside_its_length_bounds() {
        let reason = array_rejection(serde_json::json!({
            "name": "S",
            "type": "string",
            "max_length": 3,
            "default_value": "BTC",
            "enum_values": [
                { "value": "BTC", "label": "Bitcoin" },
                { "value": "BTCUSD", "label": "Bitcoin in dollars" },
            ],
        }));
        assert_eq!(
            reason,
            r#"enum_values "BTCUSD": Must be at most 3 characters"#
        );
    }

    #[test]
    fn an_integer_param_rejects_an_option_outside_its_bounds() {
        let reason = array_rejection(serde_json::json!({
            "name": "N",
            "type": "integer",
            "min": 1,
            "default_value": 1,
            "enum_values": [
                { "value": 0, "label": "Off" },
                { "value": 1, "label": "On" },
            ],
        }));
        assert_eq!(reason, "enum_values 0: Must be at least 1");
    }

    #[test]
    fn a_double_param_rejects_an_option_outside_its_bounds() {
        let reason = array_rejection(serde_json::json!({
            "name": "R",
            "type": "double",
            "max": 1.0,
            "default_value": 0.5,
            "enum_values": [
                { "value": 0.5, "label": "Half" },
                { "value": 2.5, "label": "Over" },
            ],
        }));
        assert_eq!(reason, "enum_values 2.5: Must be at most 1");
    }

    const UNKNOWN_TIMEZONE: &str = "default_value: Must be a valid timezone";

    #[test]
    fn a_timezone_param_rejects_an_unknown_default() {
        let reason = array_rejection(serde_json::json!({
            "name": "Z",
            "type": "timezone",
            "default_value": "Mars/Base",
        }));
        assert_eq!(reason, UNKNOWN_TIMEZONE);
    }

    #[test]
    fn a_timezone_item_rejects_an_unknown_default() {
        let reason = array_rejection(serde_json::json!({
            "name": "Z",
            "type": "array",
            "items": { "type": "timezone", "default_value": "Mars/Base" },
            "max_items": 3,
        }));
        assert_eq!(reason, format!("items: {UNKNOWN_TIMEZONE}"));
    }

    #[test]
    fn a_timezone_field_rejects_an_unknown_default() {
        let reason = array_rejection(serde_json::json!({
            "name": "Z",
            "type": "array",
            "items": {
                "type": "object",
                "fields": {
                    "zone": { "name": "Zone", "type": "timezone", "default_value": "Mars/Base" },
                },
            },
            "max_items": 3,
        }));
        assert_eq!(
            reason,
            format!(r#"items: field "zone": {UNKNOWN_TIMEZONE}"#)
        );
    }

    #[test]
    fn object_items_reject_a_duplicate_field_key() {
        // Raw text: a `json!` map cannot hold the repeated key under test.
        let json = r#"{"name":"L","type":"array","max_items":3,"items":{"type":"object","fields":{
            "label":{"name":"A","type":"string"},
            "label":{"name":"B","type":"string"}}}}"#;
        let err = serde_json::from_str::<ParamDefinition>(json)
            .expect_err("BUG: a repeated field key must not parse");
        assert!(
            err.to_string().contains(r#"duplicate field key "label""#),
            "{err}"
        );
    }

    #[test]
    fn array_default_rejects_a_repeated_row_key() {
        // Raw text: a `json!` map cannot hold the repeated key under test.
        let json = r#"{"name":"L","type":"array","max_items":3,
            "items":{"type":"object","fields":{"label":{"name":"A","type":"string"}}},
            "default_value":[{"label":"a","label":"b"}]}"#;
        let err = serde_json::from_str::<ParamDefinition>(json)
            .expect_err("BUG: a repeated key in a default row must not parse");
        assert!(
            err.to_string().contains(r#"duplicate object key "label""#),
            "{err}"
        );
    }

    #[test]
    fn array_default_names_an_invalid_row_key() {
        let json = r#"{"name":"L","type":"array","max_items":3,
            "items":{"type":"object","fields":{"label":{"name":"A","type":"string"}}},
            "default_value":[{"1bad":"x"}]}"#;
        let err = serde_json::from_str::<ParamDefinition>(json)
            .expect_err("BUG: a malformed key in a default row must not parse");
        assert!(
            err.to_string().contains(r#"invalid object key "1bad""#),
            "{err}"
        );
    }

    #[test]
    fn validate_double_min_greater_than_max_fails() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"double","default_value":0.0,"min":10.0,"max":5.0}"#,
        )
        .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_integer_default_outside_bounds_fails() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"integer","default_value":15,"min":0,"max":10}"#,
        )
        .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_double_step_zero_fails() {
        let p: ParamDefinition =
            serde_json::from_str(r#"{"name":"X","type":"double","default_value":1.0,"step":0.0}"#)
                .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_double_non_finite_default_fails() {
        let mut p: ParamDefinition =
            serde_json::from_str(r#"{"name":"X","type":"double","default_value":1.0}"#)
                .expect("BUG: parse");
        if let ParamKind::Double(DoubleParam { default_value, .. }) = &mut p.kind {
            *default_value = Some(f64::NAN);
        }
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_double_non_finite_bound_fails() {
        let mut p: ParamDefinition =
            serde_json::from_str(r#"{"name":"X","type":"double","default_value":1.0}"#)
                .expect("BUG: parse");
        if let ParamKind::Double(DoubleParam { max, .. }) = &mut p.kind {
            *max = Some(f64::INFINITY);
        }
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_enum_default_not_in_options_fails() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"string","default_value":"blue","enum_values":[
                  {"value":"red","label":"Red"},
                  {"value":"green","label":"Green"}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_enum_duplicate_values_fails() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"integer","default_value":1,"enum_values":[
                  {"value":1,"label":"One"},
                  {"value":1,"label":"Uno"}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_enum_empty_label_fails() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"string","default_value":"a","enum_values":[
                  {"value":"a","label":"   "}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn validate_string_enum_empty_value_rejects() {
        let p: Result<ParamDefinition, _> = serde_json::from_str(
            r#"{"name":"X","type":"string","default_value":"a","enum_values":[
                  {"value":"","label":"None"},
                  {"value":"a","label":"A"}
               ]}"#,
        );
        let err = match p {
            Err(e) => e.to_string(),
            Ok(def) => def
                .validate("x")
                .expect_err("BUG: empty value must be rejected")
                .to_string(),
        };
        assert!(err.contains("non-empty"), "{err}");
    }

    #[test]
    fn validate_string_enum_duplicate_values_rejects() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"string","default_value":"a","enum_values":[
                  {"value":"a","label":"A"},
                  {"value":"a","label":"B"}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(
            p.validate("x").is_err(),
            "expected error for duplicate enum values",
        );
    }

    #[test]
    fn an_enum_can_ask_for_a_radio_group() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"integer","default_value":1,"enum_control":"radio","enum_values":[
                  {"value":1,"label":"One"},
                  {"value":2,"label":"Two"}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(p.validate("x").is_ok());
        let json = serde_json::to_value(&p).expect("BUG: serialize");
        assert_eq!(json["enum_control"], "radio");
    }

    #[test]
    fn a_dropdown_is_the_default_and_goes_unwritten() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"string","default_value":"a","enum_values":[
                  {"value":"a","label":"A"}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(matches!(
            &p.kind,
            ParamKind::String(StringParam {
                enum_control: EnumControl::Dropdown,
                ..
            })
        ));
        let json = serde_json::to_value(&p).expect("BUG: serialize");
        assert!(json.get("enum_control").is_none(), "{json}");
    }

    #[test]
    fn a_radio_group_without_options_fails() {
        let p: ParamDefinition =
            serde_json::from_str(r#"{"name":"X","type":"double","enum_control":"radio"}"#)
                .expect("BUG: parse");
        assert!(p.validate("x").is_err());
    }

    #[test]
    fn manifest_rejects_invalid_param_key() {
        let manifest_json = r#"{
            "uid":"550e8400-e29b-41d4-a716-446655440000",
            "version":"1.0.0",
            "name":"Test",
            "description":"Test",
            "binary":"bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}],
            "params":{"123":{"name":"Bad","type":"string","default_value":"x"}}
        }"#;
        let res = Manifest::from_str(manifest_json);
        assert!(res.is_err(), "all-digit param key must reject");
    }

    fn key(name: &str) -> ParamKey {
        ParamKey::try_new(name.to_owned()).expect("BUG: test key must be a valid ParamKey")
    }

    #[test]
    fn param_value_round_trips_each_variant() {
        let cases = [
            ParamValue::Null,
            ParamValue::Boolean(true),
            ParamValue::Integer(-7),
            ParamValue::Double(3.5),
            ParamValue::String("x".into()),
            ParamValue::List(vec![
                ParamValue::String("NVDA".into()),
                ParamValue::Integer(2),
            ]),
            ParamValue::Object(std::collections::BTreeMap::from([
                (key("label"), ParamValue::String("Pool".into())),
                (key("enabled"), ParamValue::Boolean(false)),
            ])),
        ];
        for v in cases {
            let s = serde_json::to_string(&v).expect("BUG: serialize");
            let back: ParamValue = serde_json::from_str(&s).expect("BUG: deserialize");
            assert_eq!(v, back);
        }
    }

    #[test]
    fn param_value_distinguishes_integer_and_double_by_json_literal() {
        let cases: &[(&str, ParamValue)] = &[
            ("42", ParamValue::Integer(42)),
            ("-7", ParamValue::Integer(-7)),
            ("0", ParamValue::Integer(0)),
            ("42.0", ParamValue::Double(42.0)),
            ("-7.0", ParamValue::Double(-7.0)),
            ("0.0", ParamValue::Double(0.0)),
            ("42.5", ParamValue::Double(42.5)),
            ("2147483648", ParamValue::Double(2_147_483_648.0)),
        ];
        for (json, expected) in cases {
            let v: ParamValue =
                serde_json::from_str(json).expect("BUG: deserialize numeric literal");
            assert_eq!(
                &v, expected,
                "json {json} should deserialize to {expected:?}"
            );
        }
    }

    #[test]
    fn param_value_serializes_as_bare_json() {
        let cases: &[(ParamValue, &str)] = &[
            (ParamValue::Null, "null"),
            (ParamValue::Boolean(true), "true"),
            (ParamValue::Integer(42), "42"),
            (ParamValue::Double(2.5), "2.5"),
            (ParamValue::String("hi".into()), r#""hi""#),
            (
                ParamValue::List(vec![ParamValue::String("a".into()), ParamValue::Integer(1)]),
                r#"["a",1]"#,
            ),
            (
                ParamValue::Object(std::collections::BTreeMap::from([(
                    key("k"),
                    ParamValue::Boolean(true),
                )])),
                r#"{"k":true}"#,
            ),
        ];
        for (v, expected) in cases {
            let s = serde_json::to_string(v).expect("BUG: serialize ParamValue");
            assert_eq!(&s, expected, "{v:?} should serialize to {expected}");
        }
    }

    #[test]
    fn param_value_to_json_value_maps_each_variant() {
        assert!(ParamValue::Null.to_json_value().is_null());
        assert_eq!(
            ParamValue::Boolean(true).to_json_value(),
            serde_json::json!(true)
        );
        assert_eq!(
            ParamValue::Integer(42).to_json_value(),
            serde_json::json!(42)
        );
        assert_eq!(
            ParamValue::Double(2.5).to_json_value(),
            serde_json::json!(2.5)
        );
        assert_eq!(
            ParamValue::String("hi".into()).to_json_value(),
            serde_json::json!("hi")
        );
        assert_eq!(
            ParamValue::List(vec![ParamValue::Integer(1), ParamValue::Null]).to_json_value(),
            serde_json::json!([1, null])
        );
        assert_eq!(
            ParamValue::Object(std::collections::BTreeMap::from([(
                key("label"),
                ParamValue::String("x".into()),
            )]))
            .to_json_value(),
            serde_json::json!({"label": "x"})
        );
    }

    #[test]
    fn param_value_try_from_json_maps_each_scalar() {
        let cases: &[(serde_json::Value, ParamValue)] = &[
            (serde_json::Value::Null, ParamValue::Null),
            (serde_json::json!(true), ParamValue::Boolean(true)),
            (serde_json::json!(42), ParamValue::Integer(42)),
            (serde_json::json!(-7), ParamValue::Integer(-7)),
            (serde_json::json!(2.5), ParamValue::Double(2.5)),
            (serde_json::json!("hi"), ParamValue::String("hi".into())),
        ];
        for (json, expected) in cases {
            let got = ParamValue::try_from(json).expect("BUG: should convert");
            assert_eq!(&got, expected, "{json:?} should convert to {expected:?}");
        }
    }

    #[test]
    fn param_value_try_from_json_widens_out_of_i32_to_double() {
        let v = serde_json::json!(2_147_483_648_i64);
        let got = ParamValue::try_from(&v).expect("BUG: should convert");
        assert_eq!(got, ParamValue::Double(2_147_483_648.0));
    }

    #[test]
    fn param_value_try_from_json_converts_arrays_and_objects_recursively() {
        let json = serde_json::json!([{"label": "a", "value": 1}, [true]]);
        assert_eq!(
            ParamValue::try_from(&json),
            Ok(ParamValue::List(vec![
                ParamValue::Object(std::collections::BTreeMap::from([
                    (key("label"), ParamValue::String("a".into())),
                    (key("value"), ParamValue::Integer(1)),
                ])),
                ParamValue::List(vec![ParamValue::Boolean(true)]),
            ]))
        );
    }

    #[test]
    fn param_value_try_from_json_rejects_an_object_key_that_is_not_a_param_key() {
        let json = serde_json::json!({"not a key": 1});
        assert_eq!(
            ParamValue::try_from(&json),
            Err(ParamValueConversionError::InvalidObjectKey(
                "not a key".to_owned()
            ))
        );
    }

    #[test]
    fn param_value_from_param_kind_default_picks_default_or_null() {
        let with_default = ParamKind::Integer(IntegerParam {
            min: None,
            max: None,
            step: None,
            unit: None,
            enum_values: vec![],
            enum_control: EnumControl::Dropdown,
            default_value: Some(7),
            placeholder: None,
        });
        assert_eq!(
            ParamValue::from_param_kind_default(&with_default),
            ParamValue::Integer(7)
        );

        let without_default = ParamKind::String(StringParam {
            format: None,
            min_length: None,
            max_length: None,
            enum_values: vec![],
            enum_control: EnumControl::Dropdown,
            default_value: None,
            placeholder: None,
        });
        assert_eq!(
            ParamValue::from_param_kind_default(&without_default),
            ParamValue::Null
        );

        let list = array_param(serde_json::json!({
            "name": "A",
            "type": "array",
            "items": { "type": "integer" },
            "max_items": 3,
            "default_value": [1, 2],
        }));
        assert_eq!(
            ParamValue::from_param_kind_default(&list.kind),
            ParamValue::List(vec![ParamValue::Integer(1), ParamValue::Integer(2)])
        );
    }

    #[test]
    fn validate_double_enum_treats_plus_zero_and_minus_zero_as_duplicate() {
        let p: ParamDefinition = serde_json::from_str(
            r#"{"name":"X","type":"double","default_value":0.0,"enum_values":[
                  {"value":0.0,"label":"plus"},
                  {"value":-0.0,"label":"minus"}
               ]}"#,
        )
        .expect("BUG: parse");
        assert!(
            p.validate("x").is_err(),
            "+0.0 and -0.0 must be duplicates after canonicalisation",
        );
    }

    #[test]
    fn manifest_rejects_duplicate_param_keys() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}],
            "params": {
                "foo": {"name": "Foo", "type": "string", "default_value": "a"},
                "foo": {"name": "Foo2", "type": "string", "default_value": "b"}
            }
        }"#;
        let result = Manifest::from_str(json);
        let err = result.expect_err("duplicate param key must fail");
        assert!(
            err.to_string().contains("duplicate"),
            "error must mention duplicate: {err}"
        );
    }

    #[test]
    fn a_param_that_fails_to_parse_is_named() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}],
            "params": {
                "symbols": {
                    "name": "Symbols", "type": "array", "max_items": 3,
                    "items": {"type": "string"}, "unique_items": ["label"]
                }
            }
        }"#;
        let err = Manifest::from_str(json).expect_err("BUG: keys on a scalar list must not parse");
        assert!(
            err.to_string().contains(
                r#"param key "symbols": unique_items names fields, which scalar items lack"#
            ),
            "{err}"
        );
    }

    fn manifest_with_credentials(credentials: &str) -> String {
        format!(
            r#"{{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}}],
            "credentials": {credentials}
        }}"#
        )
    }

    #[test]
    fn manifest_without_credentials_declares_none() {
        let manifest = Manifest::from_str(minimal_manifest_json()).expect("BUG: should parse");
        assert!(manifest.credentials.is_empty());
    }

    #[test]
    fn manifest_rejects_unknown_credential_type() {
        let json =
            manifest_with_credentials(r#"{"pool": {"type": "braiins_pool", "label": "Pool"}}"#);
        let err = Manifest::from_str(&json).expect_err("unknown credential type must fail");
        let msg = err.to_string();

        assert!(msg.contains(r#""pool""#), "names the slot: {msg}");
        assert!(
            msg.contains(r#""braiins_pool""#),
            "quotes the bad id: {msg}"
        );
        for valid in ["braiins-pool", "generic-token", "generic-userpass"] {
            assert!(msg.contains(valid), "lists {valid}: {msg}");
        }
    }

    #[test]
    fn manifest_rejects_blank_credential_label() {
        let json =
            manifest_with_credentials(r#"{"pool": {"type": "braiins-pool", "label": "   "}}"#);
        let err = Manifest::from_str(&json).expect_err("blank credential label must fail");
        assert!(
            err.to_string().contains("label"),
            "error must mention the label: {err}"
        );
    }

    #[test]
    fn manifest_rejects_an_over_long_credential_label() {
        let label = "l".repeat(MAX_CREDENTIAL_LABEL_LENGTH + 1);
        let json = manifest_with_credentials(&format!(
            r#"{{"pool": {{"type": "braiins-pool", "label": "{label}"}}}}"#
        ));
        let err = Manifest::from_str(&json).expect_err("an over-long label must fail");
        assert!(
            err.to_string().contains("pool") && err.to_string().contains("label"),
            "error must name the slot and the field: {err}"
        );
    }

    #[test]
    fn manifest_rejects_an_over_long_credential_description() {
        let description = "d".repeat(MAX_DESCRIPTION_LENGTH + 1);
        let json = manifest_with_credentials(&format!(
            r#"{{"pool": {{"type": "braiins-pool", "label": "Pool", "description": "{description}"}}}}"#
        ));
        let err = Manifest::from_str(&json).expect_err("an over-long description must fail");
        assert!(
            err.to_string().contains("description"),
            "error must mention the description: {err}"
        );
    }

    #[test]
    fn a_slot_that_omits_required_is_required() {
        // The opposite default would drop the editor's unbound warning
        // for exactly the manifests whose author never considered the field.
        let json =
            manifest_with_credentials(r#"{"pool": {"type": "braiins-pool", "label": "Pool"}}"#);
        let manifest = Manifest::from_str(&json).expect("BUG: should parse");

        assert!(manifest.credentials["pool"].required);
    }

    #[test]
    fn manifest_rejects_duplicate_credential_slots() {
        let json = manifest_with_credentials(
            r#"{
                "pool": {"type": "braiins-pool", "label": "First"},
                "pool": {"type": "generic-token", "label": "Second"}
            }"#,
        );
        let err = Manifest::from_str(&json).expect_err("duplicate credential slot must fail");
        assert!(
            err.to_string().contains("duplicate credential slot"),
            "error must name the duplicate slot kind: {err}"
        );
    }

    #[test]
    fn manifest_preserves_param_order() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [{"type":"rectangular","min_width":317,"max_width":317,"min_height":238,"max_height":238}],
            "params": {
                "zebra": {"name": "Z", "type": "string", "default_value": "z"},
                "alpha": {"name": "A", "type": "string", "default_value": "a"},
                "mango": {"name": "M", "type": "string", "default_value": "m"}
            }
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: parse");
        let keys: Vec<&str> = manifest.params.keys().map(ParamKey::as_str).collect();
        assert_eq!(keys, vec!["zebra", "alpha", "mango"]);
    }

    fn minimal_viewports_manifest_json() -> &'static str {
        r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "supported_viewports": [
                {
                    "type": "rectangular",
                    "min_width": 317,
                    "max_width": 317,
                    "min_height": 238,
                    "max_height": 238,
                    "min_dpi": 1,
                    "max_dpi": 1
                }
            ]
        }"#
    }

    #[test]
    fn parse_supported_viewports_manifest() {
        let manifest =
            Manifest::from_str(minimal_viewports_manifest_json()).expect("BUG: should parse");
        assert_eq!(manifest.supported_viewports.len(), 1);
        let vp = &manifest.supported_viewports[0];
        assert_eq!(vp.viewport_shape, ViewportShape::Rectangular);
        assert_eq!(vp.min_width, Some(317));
        assert_eq!(vp.max_width, Some(317));
        assert_eq!(vp.min_height, Some(238));
        assert_eq!(vp.max_height, Some(238));
        assert_eq!(vp.min_dpi, Some(1));
        assert_eq!(vp.max_dpi, Some(1));
    }

    #[test]
    fn omitted_viewport_bounds_parse_as_unbounded() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test Widget",
            "description": "A test widget",
            "binary": "bin/test",
            "supported_viewports": [
                {
                    "type": "rectangular",
                    "min_height": 238,
                    "max_height": 480
                }
            ]
        }"#;
        let manifest = Manifest::from_str(json).expect("BUG: optional bounds must parse");
        let vp = &manifest.supported_viewports[0];
        assert_eq!(vp.min_width, None);
        assert_eq!(vp.max_width, None);
        assert_eq!(vp.min_height, Some(238));
        assert_eq!(vp.max_height, Some(480));
        assert_eq!(vp.min_dpi, None);
        assert_eq!(vp.max_dpi, None);
    }

    #[test]
    fn reject_empty_supported_viewports() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": []
        }"#;
        assert!(matches!(
            Manifest::from_str(json),
            Err(ManifestError::EmptyViewports)
        ));
    }

    #[test]
    fn reject_zero_dimension_constraint() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":0,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        assert!(matches!(
            Manifest::from_str(json),
            Err(ManifestError::InvalidViewport(_))
        ));
    }

    #[test]
    fn reject_min_greater_than_max_constraint() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":640,"max_width":320,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        assert!(matches!(
            Manifest::from_str(json),
            Err(ManifestError::InvalidViewport(_))
        ));
    }

    #[test]
    fn reject_unspecified_viewport_shape() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"unspecified","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        assert!(Manifest::from_str(json).is_err());
    }

    #[test]
    fn reject_duplicate_constraints() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test",
            "supported_viewports": [
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1},
                {"type":"rectangular","min_width":317,"max_width":317,
                 "min_height":238,"max_height":238,"min_dpi":1,"max_dpi":1}
            ]
        }"#;
        assert!(matches!(
            Manifest::from_str(json),
            Err(ManifestError::DuplicateViewport)
        ));
    }

    #[test]
    fn reject_missing_supported_viewports() {
        let json = r#"{
            "uid": "550e8400-e29b-41d4-a716-446655440000",
            "version": "1.0.0",
            "name": "Test",
            "description": "Test",
            "binary": "bin/test"
        }"#;
        assert!(matches!(
            Manifest::from_str(json),
            Err(ManifestError::EmptyViewports)
        ));
    }

    #[test]
    fn a_manifest_without_programs_has_none() {
        let manifest: Manifest = minimal_manifest_json()
            .parse()
            .expect("BUG: minimal manifest");
        assert!(manifest.programs.is_empty());
        assert!(manifest.programs.params_migrator.is_none());
    }

    fn parse_with_programs(programs: serde_json::Value) -> Result<Manifest, ManifestError> {
        let mut json: serde_json::Value =
            serde_json::from_str(minimal_manifest_json()).expect("BUG: minimal manifest");
        json["programs"] = programs;
        json.to_string().parse()
    }

    fn manifest_with_programs(programs: serde_json::Value) -> Manifest {
        parse_with_programs(programs).expect("BUG: manifest with a migrator")
    }

    #[test]
    fn a_params_migrator_parses_with_protocol_defaulting_to_zero() {
        let manifest = manifest_with_programs(
            serde_json::json!({"params_migrator": {"path": "bin/test-migrate-params"}}),
        );
        let migrator = manifest
            .programs
            .params_migrator
            .expect("BUG: migrator declared");
        assert_eq!(
            migrator.path,
            std::path::PathBuf::from("bin/test-migrate-params")
        );
        assert_eq!(migrator.protocol, 0);
    }

    #[test]
    fn a_params_migrator_keeps_an_explicit_protocol() {
        let manifest = manifest_with_programs(
            serde_json::json!({"params_migrator": {"path": "bin/m", "protocol": 3}}),
        );
        assert_eq!(
            manifest.programs.params_migrator.map(|m| m.protocol),
            Some(3)
        );
    }

    #[test]
    fn a_params_migrator_outside_the_package_is_refused() {
        for path in [
            "/bin/sh",
            "/nix/store/0000-coreutils/bin/rm",
            "../other-widget/bin/x",
            "bin/../../x",
            "./bin/x",
            "",
        ] {
            let parsed =
                parse_with_programs(serde_json::json!({"params_migrator": {"path": path}}));
            assert!(
                matches!(parsed, Err(ManifestError::ProgramOutsidePackage(_))),
                "{path:?} would run a program the package does not ship: {parsed:?}"
            );
        }
    }
}
