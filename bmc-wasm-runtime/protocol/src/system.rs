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

//! Wire format, reader and builder for the system-wide `system` snapshot channel.
//!
//! The host encoder (`bmc-wasm-runtime::system`) and the [`Snapshot`] reader build
//! on the same enum tags and field-kind discriminator, so the two cannot drift on
//! the constants; the round-trip tests guard the layout.
//!
//! `bmc-wasm-sdk::system` re-exports the enums, the reader
//! and the builder, and adds the host-fed snapshot lifecycle.
//!
//! A [`Snapshot`] is an owned copy of the system-wide settings (timezone, formatting
//! preferences, next-alarm) the host delivered to a widget instance. Fields are read
//! through typed accessors that walk the byte buffer lazily — no upfront tree
//! allocation, no serde.
//!
//! The host side keeps using the rich domain types (`bmc_shared_time::TimeSystem`,
//! `bmc_shared_utils::unit_system::UnitSystem`, …) and converts to the wire enums at the encoder
//! boundary. The SDK side exposes the wire enums directly to widget authors.
//!
//! ## Wire format
//!
//! Snapshots are a kind-tagged byte buffer in little-endian order.
//! Each entry is prefixed by a [`SystemFieldKind`] byte; the payload is field-specific:
//!
//! ```text
//! u32  count
//! for each entry:
//!   u8   kind = SystemFieldKind::*
//!   variant payload:
//!     Timezone        → u16 len, utf-8 bytes
//!     TimeFormat      → u8 wire tag
//!     DateFormat      → u8 wire tag of a [`DateLayout`]
//!     NumberFormat    → u8 wire tag of a [`NumberStyle`]
//!     FirstDayOfWeek  → u8 wire tag
//!     TemperatureUnit → u8 wire tag
//!     UnitSystem      → u8 wire tag
//!     NextAlarm       → u8 present (0 = None, 1 = Some);
//!                       if present, i64 LE fire_at_utc_ms + u16 LE
//!                       name_len + utf-8 bytes
//!     NightMode       → u8 active (0 = inactive, 1 = active)
//!     Language        → u16 len, utf-8 BCP 47 tag
//!     InstallableWidgets → u32 len, utf-8 JSON array
//!     WidgetInstall   → u32 request_id, u8 WidgetInstallStatus wire tag
//! ```
//!
//! A widget built before Follow reads its tag as no value
//! at all, so the host gives such a widget the fixed layout
//! or format nearest the language instead.

/// Per-field discriminator tagging each entry in the `system` wire snapshot.
///
/// The encoder emits one entry per known field in declaration order,
/// each prefixed by its [`SystemFieldKind`] byte.
///
/// The decoder dispatches on the tag. Adding a new field to the snapshot
/// grows this enum (and both sides' field-by-field handling) without
/// renumbering existing tags — preserving forward compatibility
/// across widget / host version skew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SystemFieldKind {
    Timezone = 0,
    TimeFormat = 1,
    DateFormat = 2,
    NumberFormat = 3,
    FirstDayOfWeek = 4,
    TemperatureUnit = 5,
    UnitSystem = 6,
    NextAlarm = 7,
    NightMode = 8,
    Language = 9,
    InstallableWidgets = 10,
    WidgetInstall = 11,
}

impl TryFrom<u8> for SystemFieldKind {
    /// `Err(tag)` surfaces the unknown byte so the caller can include
    /// it in its own error variant.
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Timezone),
            1 => Ok(Self::TimeFormat),
            2 => Ok(Self::DateFormat),
            3 => Ok(Self::NumberFormat),
            4 => Ok(Self::FirstDayOfWeek),
            5 => Ok(Self::TemperatureUnit),
            6 => Ok(Self::UnitSystem),
            7 => Ok(Self::NextAlarm),
            8 => Ok(Self::NightMode),
            9 => Ok(Self::Language),
            10 => Ok(Self::InstallableWidgets),
            11 => Ok(Self::WidgetInstall),
            _ => Err(tag),
        }
    }
}

/// Progress of a widget install the widget asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum WidgetInstallStatus {
    /// The install waits for the user's answer, then runs.
    Accepted = 0,
    Succeeded = 1,
    Failed = 2,
    /// Refused: only a newer firmware's catalogue carries the package.
    NeedsFirmware = 3,
    /// Refused: another prompt, upgrade or install is running.
    Busy = 4,
    /// Refused: the catalogue offers no such widget, or the device cannot install.
    Unavailable = 5,
    /// The user refused the install, or did not answer in time.
    Declined = 6,
    /// Refused: the user blocked this widget from asking, for an hour.
    Blocked = 7,
}

impl TryFrom<u8> for WidgetInstallStatus {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Accepted),
            1 => Ok(Self::Succeeded),
            2 => Ok(Self::Failed),
            3 => Ok(Self::NeedsFirmware),
            4 => Ok(Self::Busy),
            5 => Ok(Self::Unavailable),
            6 => Ok(Self::Declined),
            7 => Ok(Self::Blocked),
            _ => Err(tag),
        }
    }
}

/// The latest status of a widget install, under the id the install returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WidgetInstallView {
    pub request_id: u32,
    pub status: WidgetInstallStatus,
}

/// 12-hour vs 24-hour clock display.
/// Wasmi-wire mirror of `bmc_shared_time::TimeSystem`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum TimeFormat {
    Hour12 = 0,
    #[default]
    Hour24 = 1,
}

impl TryFrom<u8> for TimeFormat {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Hour12),
            1 => Ok(Self::Hour24),
            _ => Err(tag),
        }
    }
}

/// Date layout / separator choice. Wasmi-wire mirror of `bmc_shared_time::DateFormat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum DateFormat {
    #[default]
    DdMmYyyyDot = 0,
    DdMmYyyySlash = 1,
    #[cfg_attr(feature = "serde", serde(rename = "d_m_yyyy_slash"))]
    DMYyyySlash = 2,
    #[cfg_attr(feature = "serde", serde(rename = "m_d_yyyy_slash"))]
    MDYyyySlash = 3,
    DdMmYyyyDash = 4,
    #[cfg_attr(feature = "serde", serde(rename = "yyyy_m_d_slash"))]
    YyyyMDSlash = 5,
    YyyyMmDdDot = 6,
    YyyyMmDdDash = 7,
}

impl TryFrom<u8> for DateFormat {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::DdMmYyyyDot),
            1 => Ok(Self::DdMmYyyySlash),
            2 => Ok(Self::DMYyyySlash),
            3 => Ok(Self::MDYyyySlash),
            4 => Ok(Self::DdMmYyyyDash),
            5 => Ok(Self::YyyyMDSlash),
            6 => Ok(Self::YyyyMmDdDot),
            7 => Ok(Self::YyyyMmDdDash),
            _ => Err(tag),
        }
    }
}

impl DateFormat {
    /// Whether a date this layout writes with names puts the month first: `Jul 14`.
    /// A year-first layout reads `14 Jul 2025`, as `2025 Jul 14` would scan as a log line.
    #[must_use]
    pub fn names_month_first(self) -> bool {
        self == Self::MDYyyySlash
    }
}

/// Group / decimal separator choice.
/// Wasmi-wire mirror of `bmc_shared_utils::NumberFormat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum NumberFormat {
    /// `1 234 567,89`
    #[default]
    SpaceGroupCommaDecimal = 0,
    /// `1,234,567.89`
    CommaGroupDotDecimal = 1,
    /// `1.234.567,89`
    DotGroupCommaDecimal = 2,
    /// `1 234 567.89`
    SpaceGroupDotDecimal = 3,
}

impl TryFrom<u8> for NumberFormat {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::SpaceGroupCommaDecimal),
            1 => Ok(Self::CommaGroupDotDecimal),
            2 => Ok(Self::DotGroupCommaDecimal),
            3 => Ok(Self::SpaceGroupDotDecimal),
            _ => Err(tag),
        }
    }
}

/// How the owner lays dates out: in one fixed layout,
/// or as the device language writes them.
///
/// Wasmi-wire mirror of `bmc_shared_time::DateLayout`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum DateLayout {
    FollowLanguage,
    #[cfg_attr(feature = "serde", serde(untagged))]
    Fixed(DateFormat),
}

impl Default for DateLayout {
    fn default() -> Self {
        Self::Fixed(DateFormat::default())
    }
}

impl DateLayout {
    /// Past every fixed layout's tag.
    const FOLLOW_LANGUAGE_TAG: u8 = 8;

    #[must_use]
    pub fn tag(self) -> u8 {
        match self {
            Self::FollowLanguage => Self::FOLLOW_LANGUAGE_TAG,
            Self::Fixed(format) => format as u8,
        }
    }
}

impl TryFrom<u8> for DateLayout {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            Self::FOLLOW_LANGUAGE_TAG => Ok(Self::FollowLanguage),
            fixed => DateFormat::try_from(fixed).map(Self::Fixed),
        }
    }
}

/// How the owner writes a number's digits: in one fixed format,
/// or as the device language does.
///
/// Wasmi-wire mirror of `bmc_shared_utils::NumberStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum NumberStyle {
    FollowLanguage,
    #[cfg_attr(feature = "serde", serde(untagged))]
    Fixed(NumberFormat),
}

impl Default for NumberStyle {
    fn default() -> Self {
        Self::Fixed(NumberFormat::default())
    }
}

impl NumberStyle {
    /// Past every fixed format's tag.
    const FOLLOW_LANGUAGE_TAG: u8 = 4;

    #[must_use]
    pub fn tag(self) -> u8 {
        match self {
            Self::FollowLanguage => Self::FOLLOW_LANGUAGE_TAG,
            Self::Fixed(format) => format as u8,
        }
    }
}

impl TryFrom<u8> for NumberStyle {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            Self::FOLLOW_LANGUAGE_TAG => Ok(Self::FollowLanguage),
            fixed => NumberFormat::try_from(fixed).map(Self::Fixed),
        }
    }
}

/// First day of the week for calendar widgets.
/// Wasmi-wire mirror of `bmc_shared_time::WeekDay`.
///
/// Wire form uses 1-indexed Monday-first ordering, matching
/// the host enum's numeric layout exactly — `host_value as u8`
/// is a zero-cost cast at the encoder and the SDK exposes
/// the same Monday=1..Sunday=7 semantics widget authors
/// will recognise from the host-side rustdoc.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum Weekday {
    #[default]
    Monday = 1,
    Tuesday = 2,
    Wednesday = 3,
    Thursday = 4,
    Friday = 5,
    Saturday = 6,
    Sunday = 7,
}

impl TryFrom<u8> for Weekday {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            1 => Ok(Self::Monday),
            2 => Ok(Self::Tuesday),
            3 => Ok(Self::Wednesday),
            4 => Ok(Self::Thursday),
            5 => Ok(Self::Friday),
            6 => Ok(Self::Saturday),
            7 => Ok(Self::Sunday),
            _ => Err(tag),
        }
    }
}

/// Operator-selected temperature unit.
/// Wasmi-wire mirror of `bmc_shared_utils::TemperatureUnit`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum TemperatureUnit {
    #[default]
    Celsius = 0,
    Fahrenheit = 1,
}

impl TryFrom<u8> for TemperatureUnit {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Celsius),
            1 => Ok(Self::Fahrenheit),
            _ => Err(tag),
        }
    }
}

/// Operator-selected measurement system for non-temperature units (km vs miles, kg vs lbs).
/// Wasmi-wire mirror of `bmc_shared_utils::unit_system::UnitSystem`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[repr(u8)]
pub enum UnitSystem {
    #[default]
    Metric = 0,
    Imperial = 1,
}

impl TryFrom<u8> for UnitSystem {
    type Error = u8;

    fn try_from(tag: u8) -> Result<Self, Self::Error> {
        match tag {
            0 => Ok(Self::Metric),
            1 => Ok(Self::Imperial),
            _ => Err(tag),
        }
    }
}

// Conversions to and from the domain types,
// feature-gated so the wasm SDK path stays formato-free.
#[cfg(feature = "host")]
impl From<bmc_shared_time::time::DateFormat> for DateFormat {
    fn from(value: bmc_shared_time::time::DateFormat) -> Self {
        use bmc_shared_time::time::DateFormat as Domain;
        match value {
            Domain::DdMmYyyyDot => Self::DdMmYyyyDot,
            Domain::DdMmYyyySlash => Self::DdMmYyyySlash,
            Domain::DMYyyySlash => Self::DMYyyySlash,
            Domain::MDYyyySlash => Self::MDYyyySlash,
            Domain::DdMmYyyyDash => Self::DdMmYyyyDash,
            Domain::YyyyMDSlash => Self::YyyyMDSlash,
            Domain::YyyyMmDdDot => Self::YyyyMmDdDot,
            Domain::YyyyMmDdDash => Self::YyyyMmDdDash,
        }
    }
}

#[cfg(feature = "host")]
impl From<DateFormat> for bmc_shared_time::time::DateFormat {
    fn from(value: DateFormat) -> Self {
        match value {
            DateFormat::DdMmYyyyDot => Self::DdMmYyyyDot,
            DateFormat::DdMmYyyySlash => Self::DdMmYyyySlash,
            DateFormat::DMYyyySlash => Self::DMYyyySlash,
            DateFormat::MDYyyySlash => Self::MDYyyySlash,
            DateFormat::DdMmYyyyDash => Self::DdMmYyyyDash,
            DateFormat::YyyyMDSlash => Self::YyyyMDSlash,
            DateFormat::YyyyMmDdDot => Self::YyyyMmDdDot,
            DateFormat::YyyyMmDdDash => Self::YyyyMmDdDash,
        }
    }
}

#[cfg(feature = "host")]
impl From<TimeFormat> for bmc_shared_time::time::TimeSystem {
    fn from(value: TimeFormat) -> Self {
        match value {
            TimeFormat::Hour12 => Self::Hour12,
            TimeFormat::Hour24 => Self::Hour24,
        }
    }
}

#[cfg(feature = "host")]
impl From<bmc_shared_utils::number_format::NumberFormat> for NumberFormat {
    fn from(value: bmc_shared_utils::number_format::NumberFormat) -> Self {
        use bmc_shared_utils::number_format::NumberFormat as Domain;
        match value {
            Domain::SpaceGroupCommaDecimal => Self::SpaceGroupCommaDecimal,
            Domain::CommaGroupDotDecimal => Self::CommaGroupDotDecimal,
            Domain::DotGroupCommaDecimal => Self::DotGroupCommaDecimal,
            Domain::SpaceGroupDotDecimal => Self::SpaceGroupDotDecimal,
        }
    }
}

#[cfg(feature = "host")]
impl From<NumberFormat> for bmc_shared_utils::number_format::NumberFormat {
    fn from(value: NumberFormat) -> Self {
        match value {
            NumberFormat::SpaceGroupCommaDecimal => Self::SpaceGroupCommaDecimal,
            NumberFormat::CommaGroupDotDecimal => Self::CommaGroupDotDecimal,
            NumberFormat::DotGroupCommaDecimal => Self::DotGroupCommaDecimal,
            NumberFormat::SpaceGroupDotDecimal => Self::SpaceGroupDotDecimal,
        }
    }
}

#[cfg(feature = "host")]
impl From<bmc_shared_time::time::DateLayout> for DateLayout {
    fn from(value: bmc_shared_time::time::DateLayout) -> Self {
        use bmc_shared_time::time::DateLayout as Domain;
        match value {
            Domain::FollowLanguage => Self::FollowLanguage,
            Domain::Fixed(format) => Self::Fixed(format.into()),
        }
    }
}

#[cfg(feature = "host")]
impl From<DateLayout> for bmc_shared_time::time::DateLayout {
    fn from(value: DateLayout) -> Self {
        match value {
            DateLayout::FollowLanguage => Self::FollowLanguage,
            DateLayout::Fixed(format) => Self::Fixed(format.into()),
        }
    }
}

#[cfg(feature = "host")]
impl From<bmc_shared_utils::number_format::NumberStyle> for NumberStyle {
    fn from(value: bmc_shared_utils::number_format::NumberStyle) -> Self {
        use bmc_shared_utils::number_format::NumberStyle as Domain;
        match value {
            Domain::FollowLanguage => Self::FollowLanguage,
            Domain::Fixed(format) => Self::Fixed(format.into()),
        }
    }
}

#[cfg(feature = "host")]
impl From<NumberStyle> for bmc_shared_utils::number_format::NumberStyle {
    fn from(value: NumberStyle) -> Self {
        match value {
            NumberStyle::FollowLanguage => Self::FollowLanguage,
            NumberStyle::Fixed(format) => Self::Fixed(format.into()),
        }
    }
}

#[cfg(feature = "host")]
impl From<TemperatureUnit> for bmc_shared_utils::temperature::TemperatureUnit {
    fn from(value: TemperatureUnit) -> Self {
        match value {
            TemperatureUnit::Celsius => Self::Celsius,
            TemperatureUnit::Fahrenheit => Self::Fahrenheit,
        }
    }
}

#[cfg(feature = "host")]
impl From<UnitSystem> for bmc_shared_utils::unit_system::UnitSystem {
    fn from(value: UnitSystem) -> Self {
        match value {
            UnitSystem::Metric => Self::Metric,
            UnitSystem::Imperial => Self::Imperial,
        }
    }
}

/// Owned snapshot of the host-delivered system-wide state.
///
/// Cheap to [`Clone`] — the underlying storage is a single `Vec<u8>`.
/// Accessors return borrowed views into the snapshot bytes,
/// so a `Snapshot` reference must outlive any view it produces.
#[derive(Clone, Default, Debug)]
pub struct Snapshot {
    bytes: Vec<u8>,
}

/// Borrowed view into a [`Snapshot`]'s next-alarm entry.
///
/// Lifetime tied to the parent `Snapshot` so the name slice
/// never outlives the buffer that backs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NextAlarmView<'a> {
    /// UTC milliseconds since the Unix epoch at which the alarm
    /// fires next. Timezone-invariant; pair with [`Snapshot::timezone`]
    /// for local-time rendering.
    pub fire_at_utc_ms: i64,
    /// Operator-typed display name.
    pub name: &'a str,
}

impl Snapshot {
    /// Build a `Snapshot` from an owned packed-byte buffer.
    ///
    /// The host owns the wire layout; a malformed buffer here
    /// means the host messed up, not the widget.
    /// Accessors return `None` for a missing or malformed entry
    /// — widgets pick the fallback that fits the rendering
    /// at each call site.
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// The packed bytes [`Self::from_bytes`] reads.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// A snapshot carrying nothing, in a `const` context.
    #[must_use]
    pub const fn empty() -> Self {
        Self { bytes: Vec::new() }
    }

    /// IANA timezone identifier (e.g. `Europe/Bratislava`).
    #[must_use]
    pub fn timezone(&self) -> Option<&str> {
        self.find(SystemFieldKind::Timezone)
            .and_then(|payload| read_str(payload))
    }

    #[must_use]
    pub fn time_format(&self) -> Option<TimeFormat> {
        self.find(SystemFieldKind::TimeFormat)
            .and_then(read_u8_tag)
            .and_then(|t| TimeFormat::try_from(t).ok())
    }

    #[must_use]
    pub fn date_layout(&self) -> Option<DateLayout> {
        self.find(SystemFieldKind::DateFormat)
            .and_then(read_u8_tag)
            .and_then(|t| DateLayout::try_from(t).ok())
    }

    /// `None` under Follow as well.
    #[must_use]
    #[deprecated(note = "use `date_layout`, which also says when dates follow the language")]
    pub fn date_format(&self) -> Option<DateFormat> {
        match self.date_layout()? {
            DateLayout::Fixed(format) => Some(format),
            DateLayout::FollowLanguage => None,
        }
    }

    #[must_use]
    pub fn number_style(&self) -> Option<NumberStyle> {
        self.find(SystemFieldKind::NumberFormat)
            .and_then(read_u8_tag)
            .and_then(|t| NumberStyle::try_from(t).ok())
    }

    /// `None` under Follow as well.
    #[must_use]
    #[deprecated(note = "use `number_style`, which also says when numbers follow the language")]
    pub fn number_format(&self) -> Option<NumberFormat> {
        match self.number_style()? {
            NumberStyle::Fixed(format) => Some(format),
            NumberStyle::FollowLanguage => None,
        }
    }

    /// The device language as a canonical BCP 47 tag: `zh`, `en-GB`.
    #[must_use]
    pub fn language(&self) -> Option<&str> {
        self.find(SystemFieldKind::Language)
            .and_then(|payload| read_str(payload))
    }

    #[must_use]
    pub fn first_day_of_week(&self) -> Option<Weekday> {
        self.find(SystemFieldKind::FirstDayOfWeek)
            .and_then(read_u8_tag)
            .and_then(|t| Weekday::try_from(t).ok())
    }

    #[must_use]
    pub fn temperature_unit(&self) -> Option<TemperatureUnit> {
        self.find(SystemFieldKind::TemperatureUnit)
            .and_then(read_u8_tag)
            .and_then(|t| TemperatureUnit::try_from(t).ok())
    }

    #[must_use]
    pub fn unit_system(&self) -> Option<UnitSystem> {
        self.find(SystemFieldKind::UnitSystem)
            .and_then(read_u8_tag)
            .and_then(|t| UnitSystem::try_from(t).ok())
    }

    /// Whether system-wide night mode is currently active.
    /// Derived host-side from the enable toggle, the operator
    /// configured time interval, and the wall-clock crossing
    /// the interval bounds — widgets only see the resolved bool.
    #[must_use]
    pub fn night_mode(&self) -> Option<bool> {
        self.find(SystemFieldKind::NightMode)
            .and_then(read_u8_tag)
            .map(|b| b != 0)
    }

    /// Resolved next-to-fire alarm, or `None` when no alarm is scheduled.
    ///
    /// The returned view borrows the alarm's display name out of `self.bytes`;
    /// the snapshot must outlive any view it produces.
    #[must_use]
    pub fn next_alarm(&self) -> Option<NextAlarmView<'_>> {
        let payload = self.find(SystemFieldKind::NextAlarm)?;
        // Wire spec: 0 = None, 1 = Some. Anything else is malformed —
        // reject it as None rather than fabricate an alarm from garbage.
        match *payload.first()? {
            1 => {}
            _ => return None,
        }
        // present == 1 → i64 (8) + u16 name_len + name bytes
        let after_flag = payload.get(1..)?;
        let fire = after_flag.first_chunk::<8>()?;
        let fire_at_utc_ms = i64::from_le_bytes(*fire);
        let after_fire = after_flag.get(8..)?;
        let name_len = u16::from_le_bytes(*after_fire.first_chunk::<2>()?) as usize;
        let name_bytes = after_fire.get(2..2 + name_len)?;
        let name = core::str::from_utf8(name_bytes).ok()?;
        Some(NextAlarmView {
            fire_at_utc_ms,
            name,
        })
    }

    /// The catalogue's widgets, once the widget has asked for them: a JSON array of
    /// `{"package", "name", "description", "category", "version", "installed"}`.
    #[must_use]
    pub fn installable_widgets(&self) -> Option<&str> {
        let payload = self.find(SystemFieldKind::InstallableWidgets)?;
        let len = u32::from_le_bytes(*payload.first_chunk::<4>()?) as usize;
        core::str::from_utf8(payload.get(4..4 + len)?).ok()
    }

    #[must_use]
    pub fn widget_install(&self) -> Option<WidgetInstallView> {
        let payload = self.find(SystemFieldKind::WidgetInstall)?;
        let request_id = u32::from_le_bytes(*payload.first_chunk::<4>()?);
        let status = WidgetInstallStatus::try_from(*payload.get(4)?).ok()?;
        Some(WidgetInstallView { request_id, status })
    }

    /// Walk the buffer looking for the entry tagged with `kind`.
    /// Returns the slice starting at the entry's payload
    /// (i.e. immediately after the kind byte).
    ///
    /// Stops at the first parse error and returns `None`.
    fn find(&self, kind: SystemFieldKind) -> Option<&[u8]> {
        let mut offset = 4_usize;
        let count = self
            .bytes
            .first_chunk::<4>()
            .map(|h| u32::from_le_bytes(*h))?;
        let mut remaining = count;
        while remaining > 0 {
            let entry_kind_byte = *self.bytes.get(offset)?;
            offset = offset.checked_add(1)?;
            let entry_kind = SystemFieldKind::try_from(entry_kind_byte).ok()?;
            let payload_start = offset;
            let payload_len = entry_payload_len(&self.bytes, payload_start, entry_kind)?;
            if entry_kind == kind {
                let end = payload_start.checked_add(payload_len)?;
                return self.bytes.get(payload_start..end);
            }
            offset = offset.checked_add(payload_len)?;
            remaining -= 1;
        }
        None
    }
}

/// Length in bytes of the payload following a given field's kind byte.
/// Reads from `bytes` starting at `offset`. Returns `None` on truncation.
fn entry_payload_len(bytes: &[u8], offset: usize, kind: SystemFieldKind) -> Option<usize> {
    match kind {
        SystemFieldKind::Timezone | SystemFieldKind::Language => {
            let len = u16::from_le_bytes(*bytes.get(offset..)?.first_chunk::<2>()?) as usize;
            Some(2 + len)
        }
        SystemFieldKind::TimeFormat
        | SystemFieldKind::DateFormat
        | SystemFieldKind::NumberFormat
        | SystemFieldKind::FirstDayOfWeek
        | SystemFieldKind::TemperatureUnit
        | SystemFieldKind::UnitSystem
        | SystemFieldKind::NightMode => Some(1),
        SystemFieldKind::NextAlarm => match *bytes.get(offset)? {
            0 => Some(1),
            1 => {
                // present(1) + fire_at_utc_ms(8) + name_len(2) + name bytes
                let name_len_off = offset.checked_add(9)?;
                let name_len =
                    u16::from_le_bytes(*bytes.get(name_len_off..)?.first_chunk::<2>()?) as usize;
                Some(1 + 8 + 2 + name_len)
            }
            _ => None,
        },
        SystemFieldKind::InstallableWidgets => {
            let len = u32::from_le_bytes(*bytes.get(offset..)?.first_chunk::<4>()?) as usize;
            4_usize.checked_add(len)
        }
        SystemFieldKind::WidgetInstall => Some(4 + 1),
    }
}

fn read_u8_tag(payload: &[u8]) -> Option<u8> {
    payload.first().copied()
}

fn read_str(payload: &[u8]) -> Option<&str> {
    let len = u16::from_le_bytes(*payload.first_chunk::<2>()?) as usize;
    let bytes = payload.get(2..2 + len)?;
    core::str::from_utf8(bytes).ok()
}

/// Build a snapshot in the wire format the host emits, for the callers
/// that have no host: the storybook and the tests.
///
/// Mirrors the host-side encoder in `bmc-wasm-runtime/src/system.rs`.
#[derive(Debug, Default)]
pub struct SnapshotBuilder {
    out: Vec<u8>,
    count: u32,
}

impl SnapshotBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self {
            out: vec![0; 4],
            count: 0,
        }
    }

    #[must_use]
    pub fn timezone(mut self, tz: &str) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::Timezone as u8);
        let len = u16::try_from(tz.len()).expect("BUG: timezone fits in u16");
        self.out.extend_from_slice(&len.to_le_bytes());
        self.out.extend_from_slice(tz.as_bytes());
        self
    }

    #[must_use]
    pub fn time_format(mut self, t: TimeFormat) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::TimeFormat as u8);
        self.out.push(t as u8);
        self
    }

    #[must_use]
    pub fn date_layout(mut self, layout: DateLayout) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::DateFormat as u8);
        self.out.push(layout.tag());
        self
    }

    #[must_use]
    pub fn date_format(self, d: DateFormat) -> Self {
        self.date_layout(DateLayout::Fixed(d))
    }

    #[must_use]
    pub fn number_style(mut self, style: NumberStyle) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::NumberFormat as u8);
        self.out.push(style.tag());
        self
    }

    #[must_use]
    pub fn number_format(self, n: NumberFormat) -> Self {
        self.number_style(NumberStyle::Fixed(n))
    }

    #[must_use]
    pub fn first_day_of_week(mut self, w: Weekday) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::FirstDayOfWeek as u8);
        self.out.push(w as u8);
        self
    }

    #[must_use]
    pub fn temperature_unit(mut self, u: TemperatureUnit) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::TemperatureUnit as u8);
        self.out.push(u as u8);
        self
    }

    #[must_use]
    pub fn unit_system(mut self, u: UnitSystem) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::UnitSystem as u8);
        self.out.push(u as u8);
        self
    }

    #[must_use]
    pub fn next_alarm_some(mut self, fire_at_utc_ms: i64, name: &str) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::NextAlarm as u8);
        self.out.push(1); // present
        self.out.extend_from_slice(&fire_at_utc_ms.to_le_bytes());
        let len = u16::try_from(name.len()).expect("BUG: alarm name fits in u16");
        self.out.extend_from_slice(&len.to_le_bytes());
        self.out.extend_from_slice(name.as_bytes());
        self
    }

    #[must_use]
    pub fn next_alarm_none(mut self) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::NextAlarm as u8);
        self.out.push(0);
        self
    }

    #[must_use]
    pub fn night_mode(mut self, active: bool) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::NightMode as u8);
        self.out.push(u8::from(active));
        self
    }

    /// Takes a canonical BCP 47 tag: `zh`, `en-GB`.
    #[must_use]
    pub fn language(mut self, tag: &str) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::Language as u8);
        let len = u16::try_from(tag.len()).expect("BUG: a language tag fits in u16");
        self.out.extend_from_slice(&len.to_le_bytes());
        self.out.extend_from_slice(tag.as_bytes());
        self
    }

    #[must_use]
    pub fn installable_widgets(mut self, json: &str) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::InstallableWidgets as u8);
        let len = u32::try_from(json.len()).expect("BUG: a widget list fits in u32");
        self.out.extend_from_slice(&len.to_le_bytes());
        self.out.extend_from_slice(json.as_bytes());
        self
    }

    #[must_use]
    pub fn widget_install(mut self, request_id: u32, status: WidgetInstallStatus) -> Self {
        self.count += 1;
        self.out.push(SystemFieldKind::WidgetInstall as u8);
        self.out.extend_from_slice(&request_id.to_le_bytes());
        self.out.push(status as u8);
        self
    }

    #[must_use]
    pub fn build(self) -> Snapshot {
        Snapshot::from_bytes(self.build_bytes())
    }

    /// The packed buffer itself, for tests that corrupt or truncate it.
    #[must_use]
    pub fn build_bytes(mut self) -> Vec<u8> {
        let head = self.count.to_le_bytes();
        self.out[0..4].copy_from_slice(&head);
        self.out
    }
}

#[cfg(test)]
mod tests;
