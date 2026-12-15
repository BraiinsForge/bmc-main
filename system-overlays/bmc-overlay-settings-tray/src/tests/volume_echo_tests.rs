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

use crate::slider_value::STEP_ECHO_SETTLE;
use crate::*;

fn overlay() -> SettingsTrayOverlay {
    SettingsTrayOverlay::new(None, Instant::now())
}

#[test]
fn echo_is_dropped_within_the_settle_window_and_honored_after() {
    let t0 = Instant::now();
    let mut o = overlay();
    o.volume.value = 40;
    o.apply_input(
        TrayInput {
            volume_step: Some(Step::Up),
            ..Default::default()
        },
        t0,
    );
    assert_eq!(o.volume.value, 50);
    o.on_volume_at(50, t0 + STEP_ECHO_SETTLE / 2);
    assert_eq!(
        o.volume.value, 50,
        "echo within the settle window must be dropped"
    );

    o.on_volume_at(70, t0 + STEP_ECHO_SETTLE);
    assert_eq!(
        o.volume.value, 70,
        "external changes resume after the window"
    );
}

#[test]
fn idle_event_moves_the_knob() {
    let mut o = overlay();
    o.on_volume(15);
    assert_eq!(o.volume.value, 15);
}
