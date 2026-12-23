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

use crate::data::{Account, AccountId, SceneCycling};
use crate::i18n::Languages;
use crate::{
    alarm::{AlarmData, AlarmId},
    scene::{Scene, SceneId, SceneKind, WidgetPlacement, deserialize_scenes, serialize_scenes},
    utils::replace_file,
};
use anyhow::{Context, Result, bail};
use bmc_intl::Language;
use bmc_shared_time::time::{DateFormat, DateLayout, TimeSystem, WeekDay};
use bmc_shared_utils::number_format::NumberStyle;
use bmc_shared_utils::temperature::TemperatureUnit;
use bmc_shared_utils::unit_system::UnitSystem;
use bmc_upgrade::autoupgrade::AutoUpgradeConfig;
use bmc_widget_manifest::{ParamKey, ParamValue};
use chrono::NaiveTime;
use indexmap::IndexMap;
use itertools::Itertools;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::sync::broadcast;
use tracing::{info, warn};

mod defaults;
mod scene_edit;
pub(crate) mod widget_uuids;

pub use scene_edit::SceneEdit;

const CHANNEL_CAPACITY: usize = 8;

/// Maps a runtime widget instance id (stringified `WidgetId` UUID) to
/// the scene it belongs to. Built by walking every scene's widget list.
/// Re-published on every config save that touched scene structure.
pub type WidgetSceneMap = HashMap<String, SceneId>;

#[derive(Clone, Debug)]
struct ConfigNotify {
    localization: broadcast::Sender<LocalizationConfig>,
    night_mode_schedule: broadcast::Sender<()>,
    led_settings: broadcast::Sender<()>,
    brightness_settings: broadcast::Sender<()>,
    sound_settings: broadcast::Sender<()>,
    screen_off_timeout: broadcast::Sender<Option<u32>>,
    scenes_change: broadcast::Sender<WidgetSceneMap>,
}

impl ConfigNotify {
    fn new() -> Self {
        let (tx_localization, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_night_mode_schedule, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_led_settings, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_brightness_settings, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_sound_settings, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_screen_off_timeout, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        let (tx_scenes_change, _rx) = broadcast::channel(CHANNEL_CAPACITY);
        Self {
            localization: tx_localization,
            night_mode_schedule: tx_night_mode_schedule,
            led_settings: tx_led_settings,
            brightness_settings: tx_brightness_settings,
            sound_settings: tx_sound_settings,
            screen_off_timeout: tx_screen_off_timeout,
            scenes_change: tx_scenes_change,
        }
    }

    fn subscribe_localization_change(&self) -> broadcast::Receiver<LocalizationConfig> {
        self.localization.subscribe()
    }

    fn subscribe_screen_off_timeout_change(&self) -> broadcast::Receiver<Option<u32>> {
        self.screen_off_timeout.subscribe()
    }

    fn localization_changed(&self, config: LocalizationConfig) {
        if let Err(err) = self.localization.send(config) {
            warn!(error = %err, "Failed to send localization changed notification");
        }
    }

    fn subscribe_night_mode_schedule_change(&self) -> broadcast::Receiver<()> {
        self.night_mode_schedule.subscribe()
    }

    fn night_mode_schedule_changed(&self) {
        let _ = self.night_mode_schedule.send(());
    }

    fn subscribe_led_settings_change(&self) -> broadcast::Receiver<()> {
        self.led_settings.subscribe()
    }

    fn led_settings_changed(&self) {
        let _ = self.led_settings.send(());
    }

    fn subscribe_brightness_settings_change(&self) -> broadcast::Receiver<()> {
        self.brightness_settings.subscribe()
    }

    fn brightness_settings_changed(&self) {
        let _ = self.brightness_settings.send(());
    }

    fn subscribe_sound_settings_change(&self) -> broadcast::Receiver<()> {
        self.sound_settings.subscribe()
    }

    fn sound_settings_changed(&self) {
        let _ = self.sound_settings.send(());
    }

    fn screen_off_timeout_changed(&self, timeout: Option<u32>) {
        if let Err(err) = self.screen_off_timeout.send(timeout) {
            warn!(error = %err, "Failed to send screen off timeout changed notification");
        }
    }

    fn subscribe_scenes_change(&self) -> broadcast::Receiver<WidgetSceneMap> {
        self.scenes_change.subscribe()
    }

    fn scenes_changed(&self, snapshot: WidgetSceneMap) {
        let _ = self.scenes_change.send(snapshot);
    }
}

/// The scenes before an edit, as [`ConfigHandle::scene_checkpoint`] took them.
#[derive(Debug)]
pub struct ScenesCheckpoint {
    pub scenes: IndexMap<SceneId, Scene>,
    dirty: bool,
}

/// Current on-disk config schema version.
/// Bump on every breaking shape change and wire
/// a new migration arm in `crate::config_migration`.
///
/// - `0`: slint-monolith schema (`kind`-enum widgets).
/// - `1`: first manifest-driven widget schema.
/// - `2`: accounts become typed credential instances and move out of the config
///   into the secret store beside it (see [`crate::secret_store`]);
///   widget `placement` replaces legacy `size`.
pub const CONFIG_VERSION: u32 = 2;

/// Cap on concurrently running widgets, sized to the device's 256 MB RAM budget.
pub const MAX_RUNNING_WIDGETS: usize = 56;

pub(crate) fn fits_running_widgets(running: usize, additional: usize) -> bool {
    additional <= MAX_RUNNING_WIDGETS.saturating_sub(running)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    /// Schema version of the on-disk config; see [`CONFIG_VERSION`] for the version history. `0` or
    /// missing means a legacy config that needs migration. Unknown (future) values abort the load —
    /// see `crate::config_migration::LoadedConfig`.
    #[serde(default)]
    pub version: u32,
    #[serde(
        serialize_with = "serialize_scenes",
        deserialize_with = "deserialize_scenes",
        default
    )]
    scenes: IndexMap<SceneId, Scene>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scene_cycling: Option<SceneCycling>,
    /// Held by [`ConfigHandle`] while the device runs, and written back on each save.
    #[serde(skip_serializing_if = "Option::is_none")]
    localization: Option<LocalizationConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data_collection: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    brightness_pct: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    night_mode: Option<NightModeConfigData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sound_volume_pct: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    alarms: Option<Vec<AlarmData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    led_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    boot_sound_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    autoupgrade: Option<AutoUpgradeConfig>,
}

impl Config {
    pub fn scenes(&self) -> &IndexMap<SceneId, Scene> {
        &self.scenes
    }

    pub fn active_widget_count(&self) -> usize {
        self.scenes
            .values()
            .filter(|scene| scene.enabled)
            .map(|scene| scene.widgets.len())
            .sum()
    }

    pub fn scene_cycling(&self) -> SceneCycling {
        self.scene_cycling.clone().unwrap_or_default()
    }

    pub fn set_scene_cycling(&mut self, config: SceneCycling) {
        self.scene_cycling = Some(config);
    }

    /// The section as read from the file, absent where the file has none.
    #[cfg(test)]
    pub(crate) fn localization(&self) -> Option<&LocalizationConfig> {
        self.localization.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn localization_mut(&mut self) -> Option<&mut LocalizationConfig> {
        self.localization.as_mut()
    }

    pub fn data_collection(&self) -> bool {
        self.data_collection.unwrap_or_default()
    }

    pub fn set_data_collection(&mut self, data_collection: bool) {
        self.data_collection = Some(data_collection);
    }

    pub fn led_enabled(&self) -> bool {
        self.led_enabled.unwrap_or(true)
    }

    pub fn set_led_enabled(&mut self, led_enabled: bool) {
        self.led_enabled = Some(led_enabled);
    }

    pub fn boot_sound_enabled(&self) -> bool {
        self.boot_sound_enabled.unwrap_or(true)
    }

    pub fn set_boot_sound_enabled(&mut self, enabled: bool) {
        self.boot_sound_enabled = Some(enabled);
    }

    pub fn autoupgrade(&self) -> AutoUpgradeConfig {
        self.autoupgrade.clone().unwrap_or_default()
    }

    pub fn set_autoupgrade(&mut self, config: AutoUpgradeConfig) {
        self.autoupgrade = Some(config);
    }

    pub fn widget_scene_map(&self) -> WidgetSceneMap {
        let mut map = WidgetSceneMap::new();
        for (scene_id, scene) in &self.scenes {
            for widget_id in scene.widgets.keys() {
                map.insert(widget_id.as_uuid().to_string(), *scene_id);
            }
        }
        map
    }

    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_scenes()?;
        self.validate_scene_cycling()
    }

    fn validate_scene_cycling(&self) -> Result<()> {
        let duration = self.scene_cycling().automatic_cycling_default_duration;
        if duration < Scene::MIN_CYCLE_DURATION {
            bail!(
                "Automatic scene cycling default duration {duration:?} is shorter than the \
                 minimum {:?}",
                Scene::MIN_CYCLE_DURATION
            );
        }
        Ok(())
    }

    fn validate_scenes(&self) -> Result<()> {
        for scene in self.scenes.values() {
            if scene
                .cycle_duration
                .is_some_and(|duration| duration < Scene::MIN_CYCLE_DURATION)
            {
                bail!("Duration for scene `{}` is too short", scene.id);
            }

            match scene.kind {
                SceneKind::Fullscreen => {
                    if scene.widgets.len() != 1 {
                        bail!(
                            "Fullscreen scene `{}` does not have exactly one widget",
                            scene.id
                        );
                    }

                    let widget = &scene.widgets[0];
                    if widget.position.row != 0 || widget.position.col != 0 {
                        bail!(
                            "Fullscreen scene `{}` has widget `{}` with incorrect position (expected row=0, col=0)",
                            scene.id,
                            widget.id
                        );
                    }
                    if widget.placement != WidgetPlacement::Fullscreen {
                        bail!(
                            "Fullscreen scene `{}` has widget `{}` with incorrect placement (expected `fullscreen`)",
                            scene.id,
                            widget.id
                        );
                    }
                }
                SceneKind::Combined => {
                    for widget in scene.widgets.values() {
                        if widget.placement == WidgetPlacement::Fullscreen {
                            bail!(
                                "Combined scene `{}` has widget `{}` with incorrect placement (expected slot span, not fullscreen)",
                                scene.id,
                                widget.id
                            );
                        }

                        if !widget.in_bounds() {
                            bail!(
                                "Combined scene `{}` has widget `{}` which is out of bounds (position + size)",
                                scene.id,
                                widget.id
                            );
                        }
                    }

                    for (widget, other_widget) in scene.widgets.values().tuple_combinations() {
                        if widget.overlaps(other_widget) {
                            bail!(
                                "Combined scene `{}` has widget `{}` which overlaps with widget `{}`",
                                scene.id,
                                widget.id,
                                other_widget.id
                            );
                        }
                    }
                }
            }
        }

        Ok(())
    }

    async fn save(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();

        // Belt-and-braces: every on-disk config carries the current
        // schema version. Constructors already set it, but a caller
        // could mutate `self.version` directly — pin it here.
        self.version = CONFIG_VERSION;
        let config_data =
            serde_json::to_string_pretty(&self).context("Failed to serialize config")?;

        replace_file(path, config_data.as_bytes())
            .await
            .context("Failed to replace config file")?;

        Ok(())
    }
}

/// Top-level settings recovered from a v0 config. The shapes are
/// identical on both sides of the migration, so every field is
/// already the current type; `None` means the legacy file lacked
/// the field or its value failed the lenient re-parse (dropped
/// with a warning by the migration).
#[derive(Debug, Default)]
pub(crate) struct MigratedSettings {
    pub scene_cycling: Option<SceneCycling>,
    pub localization: Option<LocalizationConfig>,
    pub data_collection: Option<bool>,
    pub brightness_pct: Option<u8>,
    pub night_mode: Option<NightModeConfigData>,
    pub sound_volume_pct: Option<u8>,
    pub alarms: Option<Vec<AlarmData>>,
    pub led_enabled: Option<bool>,
    pub boot_sound_enabled: Option<bool>,
    pub autoupgrade: Option<AutoUpgradeConfig>,
}

impl Config {
    /// Assemble a current-schema config from what a v0 migration recovers:
    /// the scene layout, plus the top-level settings whose shape survived unchanged
    /// (a `None` falls back to the field-less default).
    /// `version` is pinned to [`CONFIG_VERSION`] so the result serialises as current.
    pub(crate) fn from_migrated_parts(
        scenes: IndexMap<SceneId, Scene>,
        settings: MigratedSettings,
    ) -> Self {
        // Destructure so a settings field added later cannot be
        // silently forgotten here.
        let MigratedSettings {
            scene_cycling,
            localization,
            data_collection,
            brightness_pct,
            night_mode,
            sound_volume_pct,
            alarms,
            led_enabled,
            boot_sound_enabled,
            autoupgrade,
        } = settings;
        Self {
            version: CONFIG_VERSION,
            scenes,
            scene_cycling,
            localization,
            data_collection,
            brightness_pct,
            night_mode,
            sound_volume_pct,
            alarms,
            led_enabled,
            boot_sound_enabled,
            autoupgrade,
        }
    }

    #[must_use]
    pub fn platform_default(product: bmc_platform::Product) -> Self {
        Self {
            version: CONFIG_VERSION,
            scenes: defaults::scenes_for(product),
            scene_cycling: Some(defaults::scene_cycling_for(product)),
            localization: None,
            data_collection: None,
            brightness_pct: None,
            night_mode: None,
            sound_volume_pct: None,
            alarms: None,
            led_enabled: None,
            boot_sound_enabled: None,
            autoupgrade: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(from = "StoredLocalizationConfig", into = "StoredLocalizationConfig")]
pub struct LocalizationConfig {
    pub time_system: TimeSystem,
    pub number_format: NumberStyle,
    pub date_format: DateLayout,
    pub first_day_of_week: WeekDay,
    pub show_seconds_in_status_bar: bool,
    pub temperature_unit: TemperatureUnit,
    pub unit_system: UnitSystem,
    language: Language,
}

/// [`LocalizationConfig`] as stored, before a section without a language is given one.
#[derive(Serialize, Deserialize)]
struct StoredLocalizationConfig {
    time_system: TimeSystem,
    number_format: NumberStyle,
    date_format: DateLayout,
    first_day_of_week: WeekDay,
    show_seconds_in_status_bar: bool,
    temperature_unit: TemperatureUnit,
    #[serde(default)]
    unit_system: UnitSystem,
    #[serde(default, deserialize_with = "deserialize_language")]
    language: Option<Language>,
}

impl From<StoredLocalizationConfig> for LocalizationConfig {
    /// A section from a BMC application without the setting speaks the English its dates imply,
    /// settled here so a later change of its date layout cannot move the language.
    fn from(stored: StoredLocalizationConfig) -> Self {
        Self {
            time_system: stored.time_system,
            number_format: stored.number_format,
            date_format: stored.date_format,
            first_day_of_week: stored.first_day_of_week,
            show_seconds_in_status_bar: stored.show_seconds_in_status_bar,
            temperature_unit: stored.temperature_unit,
            unit_system: stored.unit_system,
            language: stored
                .language
                .unwrap_or_else(|| english_for(stored.date_format)),
        }
    }
}

impl From<LocalizationConfig> for StoredLocalizationConfig {
    fn from(config: LocalizationConfig) -> Self {
        Self {
            time_system: config.time_system,
            number_format: config.number_format,
            date_format: config.date_format,
            first_day_of_week: config.first_day_of_week,
            show_seconds_in_status_bar: config.show_seconds_in_status_bar,
            temperature_unit: config.temperature_unit,
            unit_system: config.unit_system,
            language: Some(config.language),
        }
    }
}

impl LocalizationConfig {
    /// A device never configured writes dates and numbers
    /// as its language does once it offers languages.
    #[must_use]
    pub fn for_new_device(languages: Languages) -> Self {
        match languages {
            Languages::Offered => Self {
                date_format: DateLayout::FollowLanguage,
                number_format: NumberStyle::FollowLanguage,
                ..Self::default()
            },
            Languages::Off => Self::default(),
        }
    }

    #[must_use]
    pub fn language(&self) -> Language {
        self.language
    }

    #[cfg(test)]
    pub(crate) fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    /// The date layout and number format in effect.
    /// Without the languages there is none to follow,
    /// so Follow writes the defaults, as before the languages.
    #[must_use]
    pub fn formats(&self, languages: Languages) -> (DateLayout, NumberStyle) {
        if languages == Languages::Offered {
            return (self.date_format, self.number_format);
        }
        let date_format = match self.date_format {
            DateLayout::FollowLanguage => DateLayout::default(),
            fixed @ DateLayout::Fixed(_) => fixed,
        };
        let number_format = match self.number_format {
            NumberStyle::FollowLanguage => NumberStyle::default(),
            fixed @ NumberStyle::Fixed(_) => fixed,
        };
        (date_format, number_format)
    }

    /// The language the display speaks: the stored one while `offered` lists it,
    /// else the default, and [`Language::WITHOUT_LANGUAGES`] while none are offered.
    #[must_use]
    pub fn spoken_language(&self, offered: Option<&[Language]>) -> Language {
        match offered {
            Some(offered) => crate::i18n::listed(offered, self.language).unwrap_or_default(),
            None => Language::WITHOUT_LANGUAGES,
        }
    }
}

/// A stored language that does not parse is dropped with a warning instead of failing the load,
/// and settles as on a BMC application without the setting.
fn deserialize_language<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Language>, D::Error> {
    let raw = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(raw.and_then(|value| match Language::deserialize(&value) {
        Ok(language) => Some(language),
        Err(error) => {
            warn!(%value, %error, "dropping a stored language that does not parse");
            None
        }
    }))
}

/// The English a device upgraded from a BMC application without the setting speaks:
/// American where it wrote dates as M/D/YYYY, British for every other layout.
fn english_for(date_format: DateLayout) -> Language {
    if date_format == DateLayout::Fixed(DateFormat::MDYyyySlash) {
        Language::EN_US
    } else {
        Language::EN_GB
    }
}

/// What [`ConfigHandle::save_language`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageSave {
    /// Written, and announced by the save's notification.
    Saved,
    /// Nothing written or announced: the language was already the device's.
    AlreadyInEffect,
}

/// What a setting the config does not hold falls back to.
#[derive(Clone, Copy, Debug)]
pub struct ConfigDefaults {
    pub brightness_pct: u8,
    pub night_mode_brightness_pct: u8,
    pub sound_volume_pct: u8,
    pub night_mode_sound_volume_pct: u8,
    pub product: bmc_platform::Product,
    /// Decides a new device's localization.
    pub languages: Languages,
}

#[cfg(test)]
impl ConfigDefaults {
    pub(crate) fn for_tests(product: bmc_platform::Product) -> Self {
        Self {
            brightness_pct: 50,
            night_mode_brightness_pct: 50,
            sound_volume_pct: 50,
            night_mode_sound_volume_pct: 50,
            product,
            languages: Languages::Off,
        }
    }
}

#[derive(Clone, Debug)]
#[expect(clippy::struct_excessive_bools)]
pub struct ConfigHandle {
    path: PathBuf,
    config: Config,
    /// Taken from the file at init, or decided for a new device there.
    localization: LocalizationConfig,
    config_notify: ConfigNotify,
    /// Set when boot migrated a legacy config in memory but has not yet
    /// written it back. The migrated config is persisted only on the
    /// first genuine change, so the on-disk file keeps its original
    /// version until then (leaving it readable by an older BMC
    /// application). Cleared once that first save commits the upgrade.
    migrated: bool,
    localization_dirty: bool,
    night_mode_schedule_dirty: bool,
    led_settings_dirty: bool,
    brightness_settings_dirty: bool,
    sound_settings_dirty: bool,
    screen_off_timeout_dirty: bool,
    scenes_dirty: bool,
    default_brightness_pct: u8,
    default_night_mode_brightness_pct: u8,
    default_sound_volume_pct: u8,
    default_night_mode_sound_volume_pct: u8,
}

impl ConfigHandle {
    /// Load and validate the config, migrating a legacy schema *in memory* if needed.
    /// The on-disk file is **not** rewritten here —
    /// a migrated config is persisted only on the first genuine change (see [`Self::save`]).
    async fn load_and_validate(
        path: &Path,
    ) -> Result<(Config, bool, IndexMap<AccountId, Account>)> {
        let loaded = crate::config_migration::load_any_version(path).await?;
        if let Some(report) = loaded.report() {
            info!(
                scenes = report.scenes,
                dropped_scenes = report.dropped_scenes,
                deactivated_scenes = report.deactivated_scenes,
                translated_widgets = report.translated_widgets,
                dropped_widgets = report.dropped_widgets,
                "migrated legacy config in memory; will persist on next config change",
            );
        }
        let migrated = loaded.was_migrated();
        let (config, accounts) = loaded.into_parts();
        config
            .validate()
            .context("loaded config failed validation")?;
        Ok((config, migrated, accounts))
    }

    /// Fallback when [`Self::load_and_validate`] fails: the on-disk file
    /// is unreadable, corrupt, or declares a schema this BMC application
    /// cannot read (e.g. after an unsupported downgrade). Back it up next
    /// to the original and replace it with a platform default. Downgrades
    /// are not supported, so a config newer than this application
    /// understands is treated like any other unreadable file rather than
    /// preserved in place.
    async fn recover_from_failed_load(path: &Path, product: bmc_platform::Product) -> Config {
        warn!("Replacing unreadable config with default config");
        if path.exists() {
            let backup_path = path.with_extension("json.bcp");
            if let Err(err) = fs::copy(path, &backup_path).await {
                warn!(
                    "Failed to back up config to {}: {err:#}",
                    backup_path.display()
                );
            } else {
                warn!("Backed up broken config to {}", backup_path.display());
            }
        }

        let mut default_config = Config::platform_default(product);
        if let Err(err) = default_config.save(path).await {
            warn!(?err, "Failed to save default config");
        }
        default_config
    }

    pub async fn init(
        path: PathBuf,
        defaults: ConfigDefaults,
    ) -> (Self, IndexMap<AccountId, Account>) {
        let ConfigDefaults {
            brightness_pct: default_brightness_pct,
            night_mode_brightness_pct: default_night_mode_brightness_pct,
            sound_volume_pct: default_sound_volume_pct,
            night_mode_sound_volume_pct: default_night_mode_sound_volume_pct,
            product,
            languages,
        } = defaults;
        // On first boot after an upgrade this migrates a legacy config *in memory* (it is persisted
        // on the first genuine change, not here) and, for an already-current config, is a cheap no-op.
        // See `crate::config_migration`.
        let (mut config, migrated, extracted) = match Self::load_and_validate(&path).await {
            Ok(parts) => parts,
            Err(err) => {
                warn!(?err, "Failed to load or migrate config");
                (
                    Self::recover_from_failed_load(&path, product).await,
                    false,
                    IndexMap::new(),
                )
            }
        };
        let localization = config
            .localization
            .take()
            .unwrap_or_else(|| LocalizationConfig::for_new_device(languages));

        let handle = Self {
            path,
            config,
            localization,
            config_notify: ConfigNotify::new(),
            migrated,
            localization_dirty: false,
            night_mode_schedule_dirty: false,
            led_settings_dirty: false,
            brightness_settings_dirty: false,
            sound_settings_dirty: false,
            screen_off_timeout_dirty: false,
            scenes_dirty: false,
            default_brightness_pct,
            default_night_mode_brightness_pct,
            default_sound_volume_pct,
            default_night_mode_sound_volume_pct,
        };
        (handle, extracted)
    }

    pub fn subscribe_localization_change(&self) -> broadcast::Receiver<LocalizationConfig> {
        self.config_notify.subscribe_localization_change()
    }

    pub fn subscribe_night_mode_schedule_change(&self) -> broadcast::Receiver<()> {
        self.config_notify.subscribe_night_mode_schedule_change()
    }

    pub fn subscribe_led_settings_change(&self) -> broadcast::Receiver<()> {
        self.config_notify.subscribe_led_settings_change()
    }

    pub fn subscribe_brightness_settings_change(&self) -> broadcast::Receiver<()> {
        self.config_notify.subscribe_brightness_settings_change()
    }

    pub fn subscribe_sound_settings_change(&self) -> broadcast::Receiver<()> {
        self.config_notify.subscribe_sound_settings_change()
    }

    pub fn subscribe_screen_off_timeout_change(&self) -> broadcast::Receiver<Option<u32>> {
        self.config_notify.subscribe_screen_off_timeout_change()
    }

    pub fn subscribe_scenes_change(&self) -> broadcast::Receiver<WidgetSceneMap> {
        self.config_notify.subscribe_scenes_change()
    }

    pub fn scenes_mut(&mut self) -> &mut IndexMap<SceneId, Scene> {
        self.scenes_dirty = true;
        &mut self.config.scenes
    }

    pub fn edit_scene(&mut self, id: &SceneId) -> Option<SceneEdit<'_, Scene>> {
        let scene = self.config.scenes.get_mut(id)?;
        Some(SceneEdit::new(scene, &mut self.scenes_dirty))
    }

    pub fn widget_scene_map(&self) -> WidgetSceneMap {
        self.config.widget_scene_map()
    }

    /// The scenes as they are, for [`Self::discard_scene_edit`] to put back.
    #[must_use]
    pub fn scene_checkpoint(&self) -> ScenesCheckpoint {
        ScenesCheckpoint {
            scenes: self.config.scenes.clone(),
            dirty: self.scenes_dirty,
        }
    }

    /// Puts the scenes back as `checkpoint` found them, before any save told of the change.
    pub fn discard_scene_edit(&mut self, checkpoint: ScenesCheckpoint) {
        self.config.scenes = checkpoint.scenes;
        self.scenes_dirty = checkpoint.dirty;
    }

    /// Puts `scenes` back after a failed save, and tells the subscribers the save already notified.
    pub fn restore_scenes(&mut self, scenes: IndexMap<SceneId, Scene>) {
        self.config.scenes = scenes;
        self.config_notify
            .scenes_changed(self.config.widget_scene_map());
        self.scenes_dirty = false;
    }

    pub async fn save(&mut self) -> Result<()> {
        if self.scenes_dirty {
            self.config_notify
                .scenes_changed(self.config.widget_scene_map());
            self.scenes_dirty = false;
        }

        if self.localization_dirty {
            self.config_notify
                .localization_changed(self.localization.clone());
            self.localization_dirty = false;
        }

        if self.night_mode_schedule_dirty {
            self.config_notify.night_mode_schedule_changed();
            self.night_mode_schedule_dirty = false;
        }
        if self.led_settings_dirty {
            self.config_notify.led_settings_changed();
            self.led_settings_dirty = false;
        }
        if self.brightness_settings_dirty {
            self.config_notify.brightness_settings_changed();
            self.brightness_settings_dirty = false;
        }
        if self.sound_settings_dirty {
            self.config_notify.sound_settings_changed();
            self.sound_settings_dirty = false;
        }
        if self.screen_off_timeout_dirty {
            let timeout = self.night_mode().screen_off_timeout_secs;
            self.config_notify.screen_off_timeout_changed(timeout);
            self.screen_off_timeout_dirty = false;
        }

        // First persist after an in-memory migration commits the upgrade:
        // keep one timestamped backup of the pre-migration file, then fall
        // through to the normal write. Later saves take the plain path.
        if self.migrated {
            crate::config_migration::backup_existing(&self.path).await?;
            self.migrated = false;
        }

        self.config.localization = Some(self.localization.clone());
        self.config.save(&self.path).await?;

        Ok(())
    }

    #[must_use]
    pub fn localization_config(&self) -> &LocalizationConfig {
        &self.localization
    }

    pub fn set_time_system(&mut self, time_system: TimeSystem) {
        self.localization.time_system = time_system;
        self.localization_dirty = true;
    }

    pub fn set_number_format(&mut self, number_format: NumberStyle) {
        self.localization.number_format = number_format;
        self.localization_dirty = true;
    }

    pub fn set_date_format(&mut self, date_format: DateLayout) {
        self.localization.date_format = date_format;
        self.localization_dirty = true;
    }

    pub fn set_language(&mut self, language: Language) {
        self.localization.language = language;
        self.localization_dirty = true;
    }

    /// Save `language` as the device language, unless it already is.
    pub async fn save_language(&mut self, language: Language) -> Result<LanguageSave> {
        if self.localization_config().language() == language {
            return Ok(LanguageSave::AlreadyInEffect);
        }
        self.set_language(language);
        self.save().await?;
        Ok(LanguageSave::Saved)
    }

    pub fn set_first_day_of_week(&mut self, day: WeekDay) {
        self.localization.first_day_of_week = day;
        self.localization_dirty = true;
    }

    pub fn set_temperature_unit(&mut self, temperature_unit: TemperatureUnit) {
        self.localization.temperature_unit = temperature_unit;
        self.localization_dirty = true;
    }

    pub fn set_unit_system(&mut self, unit_system: UnitSystem) {
        self.localization.unit_system = unit_system;
        self.localization_dirty = true;
    }

    /// Announces no change: only the web settings read it back.
    pub fn show_seconds_in_status_bar(&mut self, show: bool) {
        self.localization.show_seconds_in_status_bar = show;
    }

    pub fn set_brightness(&mut self, brightness_pct: u8) {
        self.brightness_pct = Some(brightness_pct);
        self.brightness_settings_dirty = true;
    }

    pub fn brightness_pct(&self) -> u8 {
        self.brightness_pct.unwrap_or(self.default_brightness_pct)
    }

    pub fn night_mode(&self) -> NightModeConfig {
        self.night_mode
            .clone()
            .unwrap_or_default()
            .into_night_mode_config(
                self.default_night_mode_brightness_pct,
                self.default_night_mode_sound_volume_pct,
            )
    }

    pub fn set_night_mode_enabled(&mut self, enabled: bool) {
        self.night_mode.get_or_insert_default().enabled = enabled;
        self.night_mode_schedule_dirty = true;
    }

    pub fn set_night_mode_brightness(&mut self, brightness_pct: u8) {
        self.night_mode.get_or_insert_default().brightness_pct = Some(brightness_pct);
        self.brightness_settings_dirty = true;
    }

    pub fn set_night_mode_interval(&mut self, from: NaiveTime, to: NaiveTime) {
        let night_mode = self.night_mode.get_or_insert_default();
        night_mode.from = from;
        night_mode.to = to;
        self.night_mode_schedule_dirty = true;
    }

    pub fn set_night_mode_sound_volume(&mut self, sound_volume_pct: u8) {
        self.night_mode.get_or_insert_default().sound_volume_pct = Some(sound_volume_pct);
        self.sound_settings_dirty = true;
    }

    pub fn set_night_mode_led_enabled(&mut self, led_enabled: bool) {
        self.night_mode.get_or_insert_default().led_enabled = Some(led_enabled);
        self.led_settings_dirty = true;
    }

    pub fn set_led_enabled(&mut self, led_enabled: bool) {
        self.config.set_led_enabled(led_enabled);
        self.led_settings_dirty = true;
    }

    pub fn set_night_mode_screen_off_timeout(&mut self, timeout: Option<u32>) {
        self.night_mode
            .get_or_insert_default()
            .screen_off_timeout_secs = timeout;
        self.screen_off_timeout_dirty = true;
    }

    pub fn set_sound_volume(&mut self, sound_volume_pct: u8) {
        self.sound_volume_pct = Some(sound_volume_pct);
        self.sound_settings_dirty = true;
    }

    pub fn sound_volume_pct(&self) -> u8 {
        self.sound_volume_pct
            .unwrap_or(self.default_sound_volume_pct)
    }

    pub(crate) fn alarms(&self) -> Vec<AlarmData> {
        self.alarms.clone().unwrap_or_default()
    }

    pub(crate) fn add_alarm(&mut self, alarm: AlarmData) {
        self.alarms.get_or_insert_default().push(alarm);
    }

    pub fn remove_alarm(&mut self, id: &AlarmId) {
        if let Some(pos) = self
            .alarms
            .as_ref()
            .and_then(|alarms| alarms.iter().position(|x| x.id == *id))
            && let Some(alarms) = self.alarms.as_mut()
        {
            alarms.remove(pos);
        }
    }

    pub(crate) fn set_alarm(&mut self, alarm: AlarmData) {
        if let Some(item) = self
            .alarms
            .as_mut()
            .and_then(|alarms| alarms.iter_mut().find(|x| x.id == alarm.id))
        {
            *item = alarm;
        }
    }
}

impl Deref for ConfigHandle {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl DerefMut for ConfigHandle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.config
    }
}

impl AsRef<Config> for ConfigHandle {
    fn as_ref(&self) -> &Config {
        self
    }
}

impl AsMut<Config> for ConfigHandle {
    fn as_mut(&mut self) -> &mut Config {
        self
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub(crate) struct NightModeConfigData {
    enabled: bool,
    from: NaiveTime,
    to: NaiveTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    brightness_pct: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sound_volume_pct: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    led_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    screen_off_timeout_secs: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct NightModeConfig {
    pub enabled: bool,
    pub from: NaiveTime,
    pub to: NaiveTime,
    pub brightness_pct: u8,
    pub sound_volume_pct: u8,
    pub led_enabled: bool,
    pub screen_off_timeout_secs: Option<u32>,
}

impl NightModeConfigData {
    fn default_from() -> NaiveTime {
        NaiveTime::from_hms_opt(22, 30, 0).expect("BUG: Invalid default night mode interval")
    }

    fn default_to() -> NaiveTime {
        NaiveTime::from_hms_opt(6, 30, 0).expect("BUG: Invalid default night mode interval")
    }

    fn into_night_mode_config(
        self,
        default_brightness: u8,
        default_sound_volume: u8,
    ) -> NightModeConfig {
        NightModeConfig {
            enabled: self.enabled,
            from: self.from,
            to: self.to,
            brightness_pct: self.brightness_pct.unwrap_or(default_brightness),
            sound_volume_pct: self.sound_volume_pct.unwrap_or(default_sound_volume),
            led_enabled: self.led_enabled.unwrap_or(false),
            screen_off_timeout_secs: self.screen_off_timeout_secs,
        }
    }
}

impl Default for NightModeConfigData {
    fn default() -> Self {
        Self {
            enabled: false,
            from: NightModeConfigData::default_from(),
            to: NightModeConfigData::default_to(),
            brightness_pct: None,
            sound_volume_pct: None,
            led_enabled: None,
            screen_off_timeout_secs: None,
        }
    }
}

fn params_map(entries: &[(&str, ParamValue)]) -> Result<BTreeMap<ParamKey, ParamValue>, String> {
    entries
        .iter()
        .map(|(k, v)| ParamKey::try_new((*k).to_owned()).map(|key| (key, v.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bmc_shared_utils::number_format::NumberFormat;

    #[test]
    fn without_the_languages_follow_writes_todays_defaults_and_a_chosen_format_stands() {
        let follows = LocalizationConfig {
            date_format: DateLayout::FollowLanguage,
            number_format: NumberStyle::FollowLanguage,
            language: Language::EN_US,
            ..LocalizationConfig::default()
        };
        assert_eq!(
            follows.formats(Languages::Offered),
            (DateLayout::FollowLanguage, NumberStyle::FollowLanguage)
        );
        assert_eq!(
            follows.formats(Languages::Off),
            (
                DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal)
            )
        );

        let fixed = (
            DateLayout::Fixed(DateFormat::MDYyyySlash),
            NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal),
        );
        let chosen = LocalizationConfig {
            date_format: fixed.0,
            number_format: fixed.1,
            ..follows
        };
        assert_eq!(chosen.formats(Languages::Off), fixed);
    }

    #[test]
    fn bmc100_platform_default_constructs_without_panic() {
        let _ = Config::platform_default(bmc_platform::Product::Bmc100);
    }

    #[test]
    fn validate_accepts_default_scene_cycling() {
        let config = Config::platform_default(bmc_platform::Product::Bmc100);
        config
            .validate()
            .expect("BUG: default scene cycling must validate");
    }

    #[test]
    fn validate_rejects_too_short_automatic_cycling_default_duration() {
        let mut config = Config::platform_default(bmc_platform::Product::Bmc100);
        config.set_scene_cycling(SceneCycling {
            automatic_cycling_default_duration: std::time::Duration::ZERO,
            ..SceneCycling::default()
        });
        assert!(
            config.validate().is_err(),
            "a sub-minimum global cycle duration must be rejected on load"
        );
    }

    /// Tempfile-backed `ConfigHandle` for notification tests.
    async fn fresh_handle() -> (tempfile::TempDir, ConfigHandle) {
        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let path = tmp.path().join("bmc-config.json");
        let (handle, _) = ConfigHandle::init(
            path,
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;
        (tmp, handle)
    }

    #[tokio::test]
    async fn a_new_device_follows_the_language_only_once_it_offers_languages() {
        for (languages, formats) in [
            (
                Languages::Offered,
                (DateLayout::FollowLanguage, NumberStyle::FollowLanguage),
            ),
            (
                Languages::Off,
                (
                    DateLayout::Fixed(DateFormat::DdMmYyyyDot),
                    NumberStyle::Fixed(NumberFormat::SpaceGroupCommaDecimal),
                ),
            ),
        ] {
            let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
            let defaults = ConfigDefaults {
                languages,
                ..ConfigDefaults::for_tests(bmc_platform::Product::Bmc100)
            };
            let (handle, _) =
                ConfigHandle::init(tmp.path().join("bmc-config.json"), defaults).await;

            let localization = handle.localization_config();
            assert_eq!(
                (localization.date_format, localization.number_format),
                formats,
                "{languages:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_new_devices_first_save_stores_the_localization_init_decided() {
        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let path = tmp.path().join("bmc-config.json");
        let defaults = ConfigDefaults {
            languages: Languages::Offered,
            ..ConfigDefaults::for_tests(bmc_platform::Product::Bmc100)
        };
        let (mut handle, _) = ConfigHandle::init(path.clone(), defaults).await;
        handle.set_brightness(70);
        handle
            .save()
            .await
            .expect("BUG: a temp dir takes the config");

        let stored: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("BUG: the save wrote the file"),
        )
        .expect("BUG: the saved config is JSON");
        assert_eq!(
            (
                &stored["localization"]["date_format"],
                &stored["localization"]["number_format"]
            ),
            (
                &serde_json::json!("FollowLanguage"),
                &serde_json::json!("FollowLanguage")
            ),
            "the file holds the new device's Follow, not the fixed formats"
        );
    }

    #[tokio::test]
    async fn a_stored_localization_survives_a_boot_offering_languages() {
        let tmp = tempfile::tempdir().expect("BUG: tempdir creation must succeed in tests");
        let path = tmp.path().join("bmc-config.json");
        let (mut handle, _) = ConfigHandle::init(
            path.clone(),
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;
        handle.set_date_format(DateLayout::Fixed(DateFormat::MDYyyySlash));
        handle.set_number_format(NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal));
        handle.set_time_system(TimeSystem::Hour12);
        handle
            .save()
            .await
            .expect("BUG: a temp dir takes the config");

        let defaults = ConfigDefaults {
            languages: Languages::Offered,
            ..ConfigDefaults::for_tests(bmc_platform::Product::Bmc100)
        };
        let (booted, _) = ConfigHandle::init(path, defaults).await;

        let localization = booted.localization_config();
        assert_eq!(
            (
                localization.date_format,
                localization.number_format,
                localization.time_system
            ),
            (
                DateLayout::Fixed(DateFormat::MDYyyySlash),
                NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal),
                TimeSystem::Hour12
            ),
            "the owner's choices, not a new device's Follow"
        );
    }

    /// Regression guard for the `localization_dirty` cohort — every
    /// `ConfigHandle` setter that mutates a localization field must
    /// flip the dirty flag so `save()` fans the change to subscribers.
    #[tokio::test]
    async fn set_first_day_of_week_via_handle_notifies_subscribers() {
        let (_tmp, mut handle) = fresh_handle().await;
        let mut rx = handle.subscribe_localization_change();

        handle.set_first_day_of_week(WeekDay::Wednesday);
        handle.save().await.expect("BUG: save must succeed");

        let cfg = rx
            .recv()
            .await
            .expect("BUG: subscriber must receive change");
        assert_eq!(cfg.first_day_of_week, WeekDay::Wednesday);
    }

    #[tokio::test]
    async fn set_temperature_unit_via_handle_notifies_subscribers() {
        let (_tmp, mut handle) = fresh_handle().await;
        let mut rx = handle.subscribe_localization_change();

        handle.set_temperature_unit(TemperatureUnit::Fahrenheit);
        handle.save().await.expect("BUG: save must succeed");

        let cfg = rx
            .recv()
            .await
            .expect("BUG: subscriber must receive change");
        assert_eq!(cfg.temperature_unit, TemperatureUnit::Fahrenheit);
    }

    #[tokio::test]
    async fn set_unit_system_via_handle_notifies_subscribers() {
        let (_tmp, mut handle) = fresh_handle().await;
        let mut rx = handle.subscribe_localization_change();

        handle.set_unit_system(UnitSystem::Imperial);
        handle.save().await.expect("BUG: save must succeed");

        let cfg = rx
            .recv()
            .await
            .expect("BUG: subscriber must receive change");
        assert_eq!(cfg.unit_system, UnitSystem::Imperial);
    }

    #[tokio::test]
    async fn set_language_via_handle_notifies_subscribers() {
        let (_tmp, mut handle) = fresh_handle().await;
        let mut rx = handle.subscribe_localization_change();

        handle.set_language(Language::ZH);
        handle.save().await.expect("BUG: save must succeed");

        let cfg = rx
            .recv()
            .await
            .expect("BUG: subscriber must receive change");
        assert_eq!(cfg.language(), Language::ZH);
    }

    #[tokio::test]
    async fn save_emits_scenes_snapshot_when_dirty() {
        use tempfile::tempdir;

        let dir = tempdir().expect("BUG: tempdir");
        let path = dir.path().join("config.json");
        let (mut handle, _) = ConfigHandle::init(
            path,
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;

        let mut rx = handle.subscribe_scenes_change();

        handle.scenes_mut();
        let expected = handle.widget_scene_map();
        handle.save().await.expect("BUG: save must succeed");

        let snapshot = rx
            .recv()
            .await
            .expect("BUG: subscriber must receive snapshot");
        assert_eq!(snapshot, expected);
    }

    #[tokio::test]
    async fn restored_scenes_reach_the_subscribers_told_of_the_change() {
        let (_tmp, mut handle) = fresh_handle().await;
        let prior = handle.scenes().clone();
        let expected = handle.widget_scene_map();
        let mut rx = handle.subscribe_scenes_change();
        let scene = Scene::fullscreen(uuid::Uuid::new_v4(), std::collections::BTreeMap::new());
        handle.scenes_mut().insert(scene.id, scene);
        handle.save().await.expect("BUG: save must succeed");

        handle.restore_scenes(prior);

        let mut last = None;
        while let Ok(snapshot) = rx.try_recv() {
            last = Some(snapshot);
        }
        assert_eq!(last, Some(expected));
    }

    #[tokio::test]
    async fn save_does_not_emit_scenes_snapshot_when_clean() {
        use tempfile::tempdir;

        let dir = tempdir().expect("BUG: tempdir");
        let path = dir.path().join("config.json");
        let (mut handle, _) = ConfigHandle::init(
            path,
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;

        let mut rx = handle.subscribe_scenes_change();
        handle.save().await.expect("BUG: save must succeed");

        assert!(
            rx.try_recv().is_err(),
            "no snapshot must be sent when scenes_dirty is false"
        );
    }

    #[tokio::test]
    async fn save_notifies_sound_settings_when_volume_dirty() {
        let (_tmp, mut handle) = fresh_handle().await;
        let mut rx = handle.subscribe_sound_settings_change();

        handle.set_sound_volume(35);
        handle.save().await.expect("BUG: save must succeed");

        assert!(rx.try_recv().is_ok(), "day volume write must notify");

        handle.set_night_mode_sound_volume(15);
        handle.save().await.expect("BUG: save must succeed");

        assert!(rx.try_recv().is_ok(), "night volume write must notify");
    }

    #[tokio::test]
    async fn save_does_not_notify_sound_settings_when_clean() {
        let (_tmp, mut handle) = fresh_handle().await;
        let mut rx = handle.subscribe_sound_settings_change();

        handle.save().await.expect("BUG: save must succeed");

        assert!(
            rx.try_recv().is_err(),
            "no notification must be sent when sound settings are untouched"
        );
    }

    /// Count `config.json.backup.<ts>` siblings in `dir`.
    async fn backup_count(dir: &std::path::Path) -> usize {
        let mut count = 0;
        let mut entries = fs::read_dir(dir).await.expect("BUG: readdir");
        while let Ok(Some(entry)) = entries.next_entry().await {
            if entry
                .file_name()
                .to_string_lossy()
                .contains("config.json.backup.")
            {
                count += 1;
            }
        }
        count
    }

    /// A legacy (`version: 0`) config on disk is migrated *in memory*
    /// when `ConfigHandle::init` loads it — the on-disk file is left at
    /// its old version. The upgrade is committed to disk only on the
    /// first genuine change, which also leaves one timestamped backup of
    /// the pre-migration file.
    #[tokio::test]
    async fn init_migrates_legacy_config_in_memory_and_commits_on_save() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let path = dir.path().join("config.json");
        let legacy = r#"{
            "scenes": [
                {
                    "id": "a418d38d-a506-489d-9627-0c7909374ef1",
                    "enabled": true,
                    "kind": "fullscreen",
                    "widgets": [
                        {
                            "id": "3c32f8c7-e678-466d-a331-39b5c8f89153",
                            "row": 0, "col": 0, "size": "full", "kind": "clock",
                            "params": { "clock_style": "digital" }
                        }
                    ]
                }
            ],
            "accounts": [],
            "brightness_pct": 30,
            "alarms": [{
                "id": "wake-up",
                "enabled": true,
                "name": "Wake up",
                "time": "07:00:00",
                "repeat": []
            }]
        }"#;
        fs::write(&path, legacy)
            .await
            .expect("BUG: seed legacy file");

        let (mut handle, _) = ConfigHandle::init(
            path.clone(),
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;
        // Migrated in memory: the running config is the current schema.
        assert_eq!(handle.config.version, CONFIG_VERSION);
        assert_eq!(handle.config.scenes().len(), 1);

        // But the on-disk file is untouched — still the legacy shape with
        // no version field, and no backup written yet.
        let on_disk = fs::read_to_string(&path).await.expect("BUG: read");
        let v: serde_json::Value = serde_json::from_str(&on_disk).expect("BUG: valid JSON");
        assert!(
            v.get("version").is_none(),
            "boot must not rewrite the on-disk config"
        );
        assert_eq!(
            backup_count(dir.path()).await,
            0,
            "no backup before first save"
        );

        // A genuine change commits the upgrade: the file becomes the
        // current schema, settings survive, and exactly one timestamped
        // backup of the original is left.
        handle.set_brightness(80);
        handle.save().await.expect("BUG: save");
        let on_disk = fs::read_to_string(&path).await.expect("BUG: read migrated");
        let v: serde_json::Value = serde_json::from_str(&on_disk).expect("BUG: valid JSON");
        assert_eq!(v["version"], CONFIG_VERSION);
        assert_eq!(v["brightness_pct"], 80);
        assert_eq!(v["alarms"][0]["time"], "07:00:00");
        assert_eq!(
            backup_count(dir.path()).await,
            1,
            "first save leaves one backup"
        );

        // A later save must not create another backup.
        handle.set_brightness(70);
        handle.save().await.expect("BUG: save again");
        assert_eq!(
            backup_count(dir.path()).await,
            1,
            "later saves do not back up"
        );
    }

    /// Downgrades are not supported: a config whose version is newer
    /// than this BMC application understands is treated like any other
    /// unreadable file — backed up to `<name>.json.bcp` and replaced
    /// with a platform default, rather than preserved in place.
    #[tokio::test]
    async fn init_backs_up_and_replaces_unreadable_newer_config() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        let path = dir.path().join("config.json");
        let newer = format!(r#"{{"version":{},"scenes":[]}}"#, CONFIG_VERSION + 1);
        fs::write(&path, &newer)
            .await
            .expect("BUG: seed newer file");

        let (handle, _) = ConfigHandle::init(
            path.clone(),
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;
        assert_eq!(
            handle.config.version, CONFIG_VERSION,
            "runs on a current-schema default"
        );

        // Canonical path now holds a default; the unreadable newer config
        // survives only in the `.bcp` backup.
        let on_disk = fs::read_to_string(&path).await.expect("BUG: read file");
        let v: serde_json::Value = serde_json::from_str(&on_disk).expect("BUG: valid JSON");
        assert_eq!(v["version"], CONFIG_VERSION);
        let bcp = path.with_extension("json.bcp");
        assert_eq!(
            fs::read_to_string(&bcp).await.expect("BUG: read bcp"),
            newer,
            "the newer config is preserved in the .bcp backup"
        );
    }

    /// On a factory-fresh device the config directory (`/etc/bmc/`)
    /// does not exist yet and there is no file to migrate. Boot must
    /// still write a usable default config, creating the parent
    /// directory on the way — otherwise every later save fails with
    /// ENOENT and settings never persist across reboots.
    #[tokio::test]
    async fn init_on_fresh_install_creates_dir_and_persists_default() {
        let dir = tempfile::tempdir().expect("BUG: tempdir");
        // Parent directory intentionally absent, like `/etc/bmc/` on a
        // fresh flash.
        let path = dir.path().join("bmc").join("config.json");
        assert!(!path.exists(), "precondition: config must not exist yet");

        let (handle, _) = ConfigHandle::init(
            path.clone(),
            ConfigDefaults::for_tests(bmc_platform::Product::Bmc100),
        )
        .await;
        assert_eq!(handle.config.version, CONFIG_VERSION);

        let on_disk = fs::read_to_string(&path)
            .await
            .expect("BUG: default config must be written to a fresh path");
        let v: serde_json::Value = serde_json::from_str(&on_disk).expect("BUG: valid JSON");
        assert_eq!(v["version"], CONFIG_VERSION);
    }
}
