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

use std::time::{Duration, Instant, SystemTime};

use bmc_intl::Intl;
use bmc_system_overlay::{
    FrameKind, OverlayViewport, SnapshotVersion, SystemOverlay, TouchEvent, VersionedSnapshot,
};

use crate::{Env, SettingsTrayOverlay};

/// One frame apart at the animation cadence, for spacing events in tests.
const FRAME: Duration =
    Duration::from_millis(bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS as u64);

/// No prober: `OsEnv` spawns the real one on first read, and a test ticking
/// against it folds the machine's own address in about a second later.
/// Its wall clock stands on a whole minute, so the countdowns' next redraw is a full minute away
/// wherever the real clock is: a test started late in a minute saw that redraw come first.
struct NoNetworkEnv;
impl Env for NoNetworkEnv {
    fn snapshot_if_changed(&self, _seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot> {
        None
    }

    fn wall_clock(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_hours(400_000)
    }
}

fn english() -> Intl {
    bmc_intl::formatter(bmc_intl::Language::default())
}

/// A BMM101-sized tray with every control, one frame drawn, and a finger just put down on Restart.
fn tray_pressing_restart() -> (SettingsTrayOverlay, OverlayViewport) {
    tray_pressing("Restart")
}

/// A BMM101-sized tray with every control, one frame drawn, and a finger just put down
/// on the button captioned `caption`.
fn tray_pressing(caption: &str) -> (SettingsTrayOverlay, OverlayViewport) {
    use bmc_render::renderer::test_support::ShapingRecorder;

    let mut overlay = SettingsTrayOverlay::new(None, Instant::now());
    overlay.env = Box::new(NoNetworkEnv);
    overlay.caps = Some(bmc_system_overlay::SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
    });
    let viewport = OverlayViewport::rectangular(480, 320);
    // Hit regions are the previous frame's, so a touch needs one frame drawn before it.
    let mut warm_up = ShapingRecorder::new(480.0, 320.0);
    let _ = overlay.render(&mut warm_up, viewport, &english(), FrameKind::Fresh);
    let label = warm_up
        .paragraphs
        .iter()
        .find(|paragraph| paragraph.text == caption)
        .unwrap_or_else(|| panic!("BUG: the BMM101 tray captions a button {caption:?}"));
    // The button sits right above its caption.
    let (x, y) = (label.x + label.max_width / 2.0, label.y - 16.0);
    overlay.on_touch(TouchEvent::Down {
        id: 0,
        x: f64::from(x),
        y: f64::from(y),
    });
    (overlay, viewport)
}

mod replay_tests;
mod settings_tests;
mod slide_tests;
mod slider_release_tests;
mod step_tests;
mod view_tests;
mod volume_echo_tests;
mod wake_tests;
