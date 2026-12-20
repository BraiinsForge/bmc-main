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

//! Protocol type conversions.

use bmc_widget_protocol::server::deck_widget_surface_v2;
use bmc_widget_protocol::{
    DateFormat, DateLayout, FOLLOW_LANGUAGE_SINCE, Language, NumberFormat, NumberStyle,
    TemperatureUnit, TimeSystem, UnitSystem, WeekDay,
};

/// `layout` as a surface bound at `version` reads it:
/// one bound before Follow gets the fixed layout nearest `spoken`.
pub fn date_layout_to_protocol(
    layout: DateLayout,
    version: u32,
    spoken: Language,
) -> deck_widget_surface_v2::DateFormat {
    match layout {
        DateLayout::Fixed(format) => date_format_to_protocol(format),
        DateLayout::FollowLanguage if version >= FOLLOW_LANGUAGE_SINCE => {
            deck_widget_surface_v2::DateFormat::FollowLanguage
        }
        DateLayout::FollowLanguage => {
            date_format_to_protocol(bmc_intl::shared_formatter(spoken).fixed_date_format(layout))
        }
    }
}

/// `style` as a surface bound at `version` reads it:
/// one bound before Follow gets the fixed format nearest `spoken`.
pub fn number_style_to_protocol(
    style: NumberStyle,
    version: u32,
    spoken: Language,
) -> deck_widget_surface_v2::NumberFormat {
    match style {
        NumberStyle::Fixed(format) => number_format_to_protocol(format),
        NumberStyle::FollowLanguage if version >= FOLLOW_LANGUAGE_SINCE => {
            deck_widget_surface_v2::NumberFormat::FollowLanguage
        }
        NumberStyle::FollowLanguage => {
            number_format_to_protocol(bmc_intl::shared_formatter(spoken).fixed_number_format(style))
        }
    }
}

fn date_format_to_protocol(d: DateFormat) -> deck_widget_surface_v2::DateFormat {
    use deck_widget_surface_v2::DateFormat as P;
    match d {
        DateFormat::DdMmYyyyDot => P::DdMmYyyyDot,
        DateFormat::DdMmYyyySlash => P::DdMmYyyySlash,
        DateFormat::DMYyyySlash => P::DMYyyySlash,
        DateFormat::MDYyyySlash => P::MDYyyySlash,
        DateFormat::DdMmYyyyDash => P::DdMmYyyyDash,
        DateFormat::YyyyMDSlash => P::YyyyMDSlash,
        DateFormat::YyyyMmDdDot => P::YyyyMmDdDot,
        DateFormat::YyyyMmDdDash => P::YyyyMmDdDash,
    }
}

pub fn time_format_to_protocol(t: TimeSystem) -> deck_widget_surface_v2::TimeFormat {
    use deck_widget_surface_v2::TimeFormat as P;
    match t {
        TimeSystem::Hour12 => P::Hour12,
        TimeSystem::Hour24 => P::Hour24,
    }
}

fn number_format_to_protocol(n: NumberFormat) -> deck_widget_surface_v2::NumberFormat {
    use deck_widget_surface_v2::NumberFormat as P;
    match n {
        NumberFormat::SpaceGroupCommaDecimal => P::SpaceGroupCommaDecimal,
        NumberFormat::CommaGroupDotDecimal => P::CommaGroupDotDecimal,
        NumberFormat::DotGroupCommaDecimal => P::DotGroupCommaDecimal,
        NumberFormat::SpaceGroupDotDecimal => P::SpaceGroupDotDecimal,
    }
}

pub fn temperature_unit_to_protocol(u: TemperatureUnit) -> deck_widget_surface_v2::TemperatureUnit {
    use deck_widget_surface_v2::TemperatureUnit as P;
    match u {
        TemperatureUnit::Celsius => P::Celsius,
        TemperatureUnit::Fahrenheit => P::Fahrenheit,
    }
}

pub fn weekday_to_protocol(w: WeekDay) -> deck_widget_surface_v2::Weekday {
    use deck_widget_surface_v2::Weekday as P;
    match w {
        WeekDay::Monday => P::Monday,
        WeekDay::Tuesday => P::Tuesday,
        WeekDay::Wednesday => P::Wednesday,
        WeekDay::Thursday => P::Thursday,
        WeekDay::Friday => P::Friday,
        WeekDay::Saturday => P::Saturday,
        WeekDay::Sunday => P::Sunday,
    }
}

pub fn night_mode_to_protocol(enabled: bool) -> deck_widget_surface_v2::NightModeState {
    use deck_widget_surface_v2::NightModeState as P;
    if enabled { P::On } else { P::Off }
}

pub fn unit_system_to_protocol(u: UnitSystem) -> deck_widget_surface_v2::UnitSystem {
    use deck_widget_surface_v2::UnitSystem as P;
    match u {
        UnitSystem::Metric => P::Metric,
        UnitSystem::Imperial => P::Imperial,
    }
}

pub fn presence_to_protocol(present: bool) -> deck_widget_surface_v2::Presence {
    use deck_widget_surface_v2::Presence as P;
    if present { P::Present } else { P::Absent }
}

pub fn led_effect_from_protocol(
    e: deck_widget_surface_v2::LedEffect,
) -> bmc_widget_protocol::LedEffect {
    use bmc_widget_protocol::LedEffect as L;
    use deck_widget_surface_v2::LedEffect as P;
    match e {
        P::Chase => L::Chase,
        P::KnightRider => L::KnightRider,
        P::Scan => L::Scan,
        P::Snake => L::Snake,
        P::Breathe => L::Breathe,
        // Forward-compat: unknown values from a future protocol version
        // fall back to a benign Solid effect rather than panicking.
        P::Solid | _ => L::Solid,
    }
}

pub fn led_scope_from_protocol(
    s: deck_widget_surface_v2::LedScope,
) -> bmc_widget_protocol::LedScope {
    use bmc_widget_protocol::LedScope as L;
    use deck_widget_surface_v2::LedScope as P;
    match s {
        P::Global => L::Global,
        // `_` covers `Local` plus any future `#[non_exhaustive]` variant of the
        // generated enum, defaulting to the safe scene-scoped scope. (Unknown
        // wire values are already rejected upstream by `into_result`.)
        P::Local | _ => L::Local,
    }
}
