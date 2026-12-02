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

//! Touch-to-commit latency of a hosted overlay's frames,
//! summarised per window as the compositor's flip statistics are.
//!
//! A press is answered by the first frame committed after it.
//!
//! A release is timed to the first two: a keyboard
//! draws its typed character on the second.
//!
//! A touch that arrives before its frames commit takes their place.

use std::fmt;
use std::time::{Duration, Instant};

use ii_stopwatch::{Samples, SamplesSummary};

use crate::surface::{TouchStamp, TouchStampKind};

/// How often a summary is logged while touches are answered.
/// No touches, no line.
pub const TOUCH_REPORT_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
pub(crate) struct TouchLatency {
    /// The latest touch still waiting on a frame,
    /// with how many have committed since.
    pending: Option<(TouchStamp, usize)>,
    window_start: Option<Instant>,
    press: Samples,
    release: Samples,
    release_second_frame: Samples,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchLatencyReport {
    pub press: Option<SamplesSummary>,
    pub release: Option<SamplesSummary>,
    pub release_second_frame: Option<SamplesSummary>,
    pub window: Duration,
}

impl TouchLatency {
    pub fn touched(&mut self, stamp: TouchStamp) {
        self.pending = Some((stamp, 0));
    }

    /// Records a frame committed at `now_ms`,
    /// on the clock the touches are stamped on,
    /// and returns the window's report once it is due.
    pub fn committed(&mut self, now_ms: u32, now: Instant) -> Option<TouchLatencyReport> {
        let window_start = *self.window_start.get_or_insert(now);
        if let Some((stamp, frame)) = self.pending.take() {
            let gap = Duration::from_millis(now_ms.wrapping_sub(stamp.time_ms).into());
            match (stamp.kind, frame) {
                (TouchStampKind::Down, _) => self.press.add(gap),
                (TouchStampKind::Up, 0) => {
                    self.release.add(gap);
                    self.pending = Some((stamp, 1));
                }
                (TouchStampKind::Up, _) => self.release_second_frame.add(gap),
            }
        }
        let window = now.duration_since(window_start);
        if window < TOUCH_REPORT_INTERVAL {
            return None;
        }
        self.window_start = Some(now);
        let report = TouchLatencyReport {
            press: self.press.take_summary(),
            release: self.release.take_summary(),
            release_second_frame: self.release_second_frame.take_summary(),
            window,
        };
        let answered = report.press.is_some()
            || report.release.is_some()
            || report.release_second_frame.is_some();
        answered.then_some(report)
    }
}

impl fmt::Display for TouchLatencyReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let series = [
            ("press", self.press),
            ("release", self.release),
            ("release_second_frame", self.release_second_frame),
        ];
        for (name, summary) in series {
            if let Some(summary) = summary {
                write!(f, "{name}={summary} ")?;
            }
        }
        write!(f, "window={:.1?}", self.window)
    }
}

#[cfg(test)]
mod tests {
    use super::{TOUCH_REPORT_INTERVAL, TouchLatency, TouchLatencyReport};
    use crate::surface::{TouchStamp, TouchStampKind};
    use std::time::{Duration, Instant};

    fn stamp(kind: TouchStampKind, time_ms: u32) -> TouchStamp {
        TouchStamp { kind, time_ms }
    }

    /// Commits a frame at each of `frames_ms`,
    /// then one past the window, and returns its report.
    fn report_after(latency: &mut TouchLatency, frames_ms: &[u32]) -> TouchLatencyReport {
        let t0 = Instant::now();
        for &ms in frames_ms {
            assert_eq!(latency.committed(ms, t0), None, "the window is still open");
        }
        latency
            .committed(0, t0 + TOUCH_REPORT_INTERVAL)
            .expect("BUG: the window has run past its interval with a touch in it")
    }

    #[test]
    fn a_press_is_answered_by_the_first_frame_only() {
        let mut latency = TouchLatency::default();
        latency.touched(stamp(TouchStampKind::Down, 1_000));

        let report = report_after(&mut latency, &[1_120, 1_240]);
        assert_eq!(
            report.press.map(|press| (press.n, press.max)),
            Some((1, Duration::from_millis(120))),
            "the second frame is not the press's answer"
        );
    }

    #[test]
    fn a_release_is_timed_to_its_first_two_frames() {
        let mut latency = TouchLatency::default();
        latency.touched(stamp(TouchStampKind::Up, 1_000));

        let report = report_after(&mut latency, &[1_100, 1_200, 1_300]);
        assert_eq!(
            (
                report.release.map(|release| release.max),
                report
                    .release_second_frame
                    .map(|second| (second.n, second.max)),
            ),
            (
                Some(Duration::from_millis(100)),
                Some((1, Duration::from_millis(200)))
            )
        );
    }

    #[test]
    fn a_touch_before_the_second_frame_takes_its_place() {
        let mut latency = TouchLatency::default();
        latency.touched(stamp(TouchStampKind::Up, 1_000));
        let t0 = Instant::now();
        assert_eq!(latency.committed(1_100, t0), None);
        latency.touched(stamp(TouchStampKind::Down, 1_150));

        let report = report_after(&mut latency, &[1_200]);
        assert_eq!(
            (
                report.release_second_frame,
                report.press.map(|press| press.max)
            ),
            (None, Some(Duration::from_millis(50))),
            "the second frame answers the newer press, not the release"
        );
    }

    #[test]
    fn a_window_without_touches_reports_nothing() {
        let mut latency = TouchLatency::default();
        let t0 = Instant::now();
        assert_eq!(latency.committed(0, t0), None);

        assert_eq!(latency.committed(0, t0 + TOUCH_REPORT_INTERVAL), None);
    }

    #[test]
    fn the_gap_survives_the_clock_wrapping() {
        let mut latency = TouchLatency::default();
        latency.touched(stamp(TouchStampKind::Down, u32::MAX - 49));

        let report = report_after(&mut latency, &[50]);
        assert_eq!(
            report.press.map(|press| press.max),
            Some(Duration::from_millis(100))
        );
    }
}
