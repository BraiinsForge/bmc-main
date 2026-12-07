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

//! Settings › Alarms: what the compositor says about the alarms and the clock.

use std::time::SystemTime;

use bmc_system_overlay::SettingsAlarm;

use super::clock::{HourFormat, Weekday};

/// What the compositor said about the alarms and the clock they ring by.
#[derive(Debug, Clone, PartialEq)]
pub struct AlarmData {
    /// `None` until the first list arrives.
    pub alarms: Option<Vec<SettingsAlarm>>,
    pub clock: HourFormat,
    pub first_day: Weekday,
    /// The device clock's offset from UTC in seconds, `None` until reported.
    pub utc_offset: Option<i32>,
    /// The moment the screen is drawn for, fixed in a gallery card.
    pub now: SystemTime,
}

impl Default for AlarmData {
    fn default() -> Self {
        Self {
            alarms: None,
            clock: HourFormat::H24,
            first_day: Weekday::Monday,
            utc_offset: None,
            now: SystemTime::UNIX_EPOCH,
        }
    }
}
