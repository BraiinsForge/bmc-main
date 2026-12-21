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

pub(crate) mod to_protocol {
    use bmc_widget_protocol::client::deck_widget_surface_v2 as p;
    use bmc_widget_protocol::{LedEffect, LedScope};

    pub fn led_effect(effect: LedEffect) -> p::LedEffect {
        match effect {
            LedEffect::Chase => p::LedEffect::Chase,
            LedEffect::KnightRider => p::LedEffect::KnightRider,
            LedEffect::Scan => p::LedEffect::Scan,
            LedEffect::Snake => p::LedEffect::Snake,
            LedEffect::Breathe => p::LedEffect::Breathe,
            LedEffect::Solid => p::LedEffect::Solid,
        }
    }

    pub fn led_scope(scope: LedScope) -> p::LedScope {
        match scope {
            LedScope::Local => p::LedScope::Local,
            LedScope::Global => p::LedScope::Global,
        }
    }
}

pub(crate) mod from_protocol {
    use bmc_widget_protocol::client::deck_widget_surface_v2 as p;
    use bmc_widget_protocol::wayland_client::WEnum;
    use bmc_widget_protocol::{
        DateFormat, DateLayout, NumberFormat, NumberStyle, TemperatureUnit, TimeSystem, UnitSystem,
        WeekDay,
    };

    pub fn night_mode(value: WEnum<p::NightModeState>) -> Option<bool> {
        match value.into_result().ok()? {
            p::NightModeState::Off => Some(false),
            p::NightModeState::On => Some(true),
            _ => None,
        }
    }

    pub fn date_format(value: WEnum<p::DateFormat>) -> Option<DateLayout> {
        let fixed = match value.into_result().ok()? {
            p::DateFormat::DdMmYyyyDot => DateFormat::DdMmYyyyDot,
            p::DateFormat::DdMmYyyySlash => DateFormat::DdMmYyyySlash,
            p::DateFormat::DMYyyySlash => DateFormat::DMYyyySlash,
            p::DateFormat::MDYyyySlash => DateFormat::MDYyyySlash,
            p::DateFormat::DdMmYyyyDash => DateFormat::DdMmYyyyDash,
            p::DateFormat::YyyyMDSlash => DateFormat::YyyyMDSlash,
            p::DateFormat::YyyyMmDdDot => DateFormat::YyyyMmDdDot,
            p::DateFormat::YyyyMmDdDash => DateFormat::YyyyMmDdDash,
            p::DateFormat::FollowLanguage => return Some(DateLayout::FollowLanguage),
            _ => return None,
        };
        Some(DateLayout::Fixed(fixed))
    }

    pub fn time_format(value: WEnum<p::TimeFormat>) -> Option<TimeSystem> {
        match value.into_result().ok()? {
            p::TimeFormat::Hour12 => Some(TimeSystem::Hour12),
            p::TimeFormat::Hour24 => Some(TimeSystem::Hour24),
            _ => None,
        }
    }

    pub fn number_format(value: WEnum<p::NumberFormat>) -> Option<NumberStyle> {
        let fixed = match value.into_result().ok()? {
            p::NumberFormat::SpaceGroupCommaDecimal => NumberFormat::SpaceGroupCommaDecimal,
            p::NumberFormat::CommaGroupDotDecimal => NumberFormat::CommaGroupDotDecimal,
            p::NumberFormat::DotGroupCommaDecimal => NumberFormat::DotGroupCommaDecimal,
            p::NumberFormat::SpaceGroupDotDecimal => NumberFormat::SpaceGroupDotDecimal,
            p::NumberFormat::FollowLanguage => return Some(NumberStyle::FollowLanguage),
            _ => return None,
        };
        Some(NumberStyle::Fixed(fixed))
    }

    pub fn temperature_unit(value: WEnum<p::TemperatureUnit>) -> Option<TemperatureUnit> {
        match value.into_result().ok()? {
            p::TemperatureUnit::Celsius => Some(TemperatureUnit::Celsius),
            p::TemperatureUnit::Fahrenheit => Some(TemperatureUnit::Fahrenheit),
            _ => None,
        }
    }

    pub fn weekday(value: WEnum<p::Weekday>) -> Option<WeekDay> {
        value.into_result().ok().map(WeekDay::from)
    }

    pub fn unit_system(value: WEnum<p::UnitSystem>) -> Option<UnitSystem> {
        match value.into_result().ok()? {
            p::UnitSystem::Metric => Some(UnitSystem::Metric),
            p::UnitSystem::Imperial => Some(UnitSystem::Imperial),
            _ => None,
        }
    }

    pub fn presence(value: WEnum<p::Presence>) -> Option<bool> {
        match value.into_result().ok()? {
            p::Presence::Absent => Some(false),
            p::Presence::Present => Some(true),
            _ => None,
        }
    }

    pub fn widget_install_status(
        value: WEnum<p::WidgetInstallStatus>,
    ) -> Option<bmc_widget_protocol::WidgetInstallStatus> {
        use bmc_widget_protocol::WidgetInstallStatus as S;
        match value.into_result().ok()? {
            p::WidgetInstallStatus::Accepted => Some(S::Accepted),
            p::WidgetInstallStatus::Succeeded => Some(S::Succeeded),
            p::WidgetInstallStatus::Failed => Some(S::Failed),
            p::WidgetInstallStatus::NeedsFirmware => Some(S::NeedsFirmware),
            p::WidgetInstallStatus::Busy => Some(S::Busy),
            p::WidgetInstallStatus::Unavailable => Some(S::Unavailable),
            p::WidgetInstallStatus::Declined => Some(S::Declined),
            p::WidgetInstallStatus::Blocked => Some(S::Blocked),
            _ => None,
        }
    }

    pub fn lifecycle_state(value: WEnum<p::LifecycleState>) -> Option<p::LifecycleState> {
        match value.into_result() {
            Ok(state) => Some(state),
            Err(raw) => {
                tracing::warn!("Unknown deck_widget lifecycle_state value: {raw}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::from_protocol;
    use bmc_widget_protocol::client::deck_widget_surface_v2 as protocol;
    use bmc_widget_protocol::wayland_client::WEnum;

    #[test]
    fn blocked_round_trips_through_the_wire() {
        assert_eq!(
            from_protocol::widget_install_status(WEnum::Value(
                protocol::WidgetInstallStatus::Blocked
            )),
            Some(bmc_widget_protocol::WidgetInstallStatus::Blocked),
        );
        assert_eq!(protocol::WidgetInstallStatus::Blocked as u32, 7);
    }

    #[test]
    fn known_lifecycle_state_is_preserved() {
        assert_eq!(
            from_protocol::lifecycle_state(WEnum::Value(protocol::LifecycleState::Visible)),
            Some(protocol::LifecycleState::Visible),
        );
    }

    #[test]
    fn a_date_format_reads_follow_apart_from_a_fixed_layout() {
        use bmc_widget_protocol::{DateFormat, DateLayout};
        assert_eq!(
            [
                protocol::DateFormat::FollowLanguage,
                protocol::DateFormat::MDYyyySlash
            ]
            .map(|format| from_protocol::date_format(WEnum::Value(format))),
            [
                Some(DateLayout::FollowLanguage),
                Some(DateLayout::Fixed(DateFormat::MDYyyySlash))
            ],
        );
    }

    #[test]
    fn a_number_format_reads_follow_apart_from_a_fixed_format() {
        use bmc_widget_protocol::{NumberFormat, NumberStyle};
        assert_eq!(
            [
                protocol::NumberFormat::FollowLanguage,
                protocol::NumberFormat::DotGroupCommaDecimal
            ]
            .map(|format| from_protocol::number_format(WEnum::Value(format))),
            [
                Some(NumberStyle::FollowLanguage),
                Some(NumberStyle::Fixed(NumberFormat::DotGroupCommaDecimal))
            ],
        );
    }
}
