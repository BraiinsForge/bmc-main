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
    pending: Option<Pending>,
    window_start: Option<Instant>,
    delivery: Samples,
    queue: Samples,
    press: Samples,
    release: Samples,
    release_second_frame: Samples,
    held: HeldTally,
}

/// The render gate that held a touched frame back on a host pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hold {
    /// The overlay asked for no frame.
    Unwanted,
    /// The minimum gap since the last frame had not passed.
    InterFrame,
    /// The compositor had not released the next export buffer.
    Target,
    Other,
}

/// How the window's touches waited: how many passes each gate held back,
/// and which gate held each touch last before its frame started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeldTally {
    pub never: usize,
    pub last_unwanted: usize,
    pub last_inter_frame: usize,
    pub last_target: usize,
    pub last_other: usize,
    pub passes: usize,
}

impl HeldTally {
    fn finish(&mut self, last: Option<Hold>) {
        let count = match last {
            None => &mut self.never,
            Some(Hold::Unwanted) => &mut self.last_unwanted,
            Some(Hold::InterFrame) => &mut self.last_inter_frame,
            Some(Hold::Target) => &mut self.last_target,
            Some(Hold::Other) => &mut self.last_other,
        };
        *count += 1;
    }
}

/// The latest touch still waiting on its frames.
#[derive(Debug, Clone, Copy)]
struct Pending {
    stamp: TouchStamp,
    /// When this side of the socket took it
    /// in, on the touch's clock.
    received_ms: u32,
    /// How many frames have committed since.
    frames: usize,
    /// Whether a frame has started since,
    /// which ends its wait in the queue.
    started: bool,
    last_hold: Option<Hold>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchLatencyReport {
    /// From the touch to the host taking it in:
    /// the kernel, libinput and the compositor.
    pub delivery: Option<SamplesSummary>,
    /// From the host taking it in to the start
    /// of the frame that answers it.
    pub queue: Option<SamplesSummary>,
    pub press: Option<SamplesSummary>,
    pub release: Option<SamplesSummary>,
    pub release_second_frame: Option<SamplesSummary>,
    pub held: HeldTally,
    pub window: Duration,
}

impl TouchLatency {
    /// A touch stamped `stamp` taken in
    /// at `received_ms`, on the same clock.
    pub fn touched(&mut self, stamp: TouchStamp, received_ms: u32) {
        self.delivery.add(gap(stamp.time_ms, received_ms));
        self.pending = Some(Pending {
            stamp,
            received_ms,
            frames: 0,
            started: false,
            last_hold: None,
        });
    }

    /// A host pass declined to render while
    /// a touch waited for its frame.
    pub fn held(&mut self, hold: Hold) {
        if let Some(pending) = &mut self.pending
            && !pending.started
        {
            pending.last_hold = Some(hold);
            self.held.passes += 1;
        }
    }

    /// A frame started at `now_ms`: the first one
    /// after a touch ends that touch's wait.
    pub fn render_started(&mut self, now_ms: u32) {
        if let Some(pending) = &mut self.pending
            && !pending.started
        {
            pending.started = true;
            self.queue.add(gap(pending.received_ms, now_ms));
            self.held.finish(pending.last_hold);
        }
    }

    /// Records a frame committed at `now_ms`,
    /// on the clock the touches are stamped on,
    /// and returns the window's report once it is due.
    pub fn committed(&mut self, now_ms: u32, now: Instant) -> Option<TouchLatencyReport> {
        let window_start = *self.window_start.get_or_insert(now);
        if let Some(pending) = self.pending.take() {
            let since_touch = gap(pending.stamp.time_ms, now_ms);
            match (pending.stamp.kind, pending.frames) {
                (TouchStampKind::Down, _) => self.press.add(since_touch),
                (TouchStampKind::Up, 0) => {
                    self.release.add(since_touch);
                    self.pending = Some(Pending {
                        frames: 1,
                        ..pending
                    });
                }
                (TouchStampKind::Up, _) => self.release_second_frame.add(since_touch),
            }
        }
        let window = now.duration_since(window_start);
        if window < TOUCH_REPORT_INTERVAL {
            return None;
        }
        self.window_start = Some(now);
        let report = TouchLatencyReport {
            delivery: self.delivery.take_summary(),
            queue: self.queue.take_summary(),
            press: self.press.take_summary(),
            release: self.release.take_summary(),
            release_second_frame: self.release_second_frame.take_summary(),
            held: std::mem::take(&mut self.held),
            window,
        };
        let answered = report.delivery.is_some()
            || report.press.is_some()
            || report.release.is_some()
            || report.release_second_frame.is_some();
        answered.then_some(report)
    }
}

fn gap(from_ms: u32, to_ms: u32) -> Duration {
    Duration::from_millis(to_ms.wrapping_sub(from_ms).into())
}

/// Now on the clock a `wl_touch` event's time is read on,
/// wrapped to `u32` milliseconds the same way libinput wraps it.
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "touch times wrap to u32 milliseconds, and gaps are taken with wrapping_sub"
)]
pub fn monotonic_ms() -> u32 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a live, writable timespec for the duration of the call.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
    assert_eq!(status, 0, "BUG: Linux always has CLOCK_MONOTONIC");
    let secs = u64::try_from(now.tv_sec).expect("BUG: CLOCK_MONOTONIC never reads negative");
    let nanos = u32::try_from(now.tv_nsec).expect("BUG: tv_nsec is always within 0..1e9");
    Duration::new(secs, nanos).as_millis() as u32
}

impl fmt::Display for TouchLatencyReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let series = [
            ("delivery", self.delivery),
            ("queue", self.queue),
            ("press", self.press),
            ("release", self.release),
            ("release_second_frame", self.release_second_frame),
        ];
        for (name, summary) in series {
            if let Some(summary) = summary {
                write!(f, "{name}={summary} ")?;
            }
        }
        let HeldTally {
            never,
            last_unwanted,
            last_inter_frame,
            last_target,
            last_other,
            passes,
        } = self.held;
        write!(
            f,
            "held_last=never:{never},unwanted:{last_unwanted},inter_frame:{last_inter_frame},\
             target:{last_target},other:{last_other} held_passes={passes} "
        )?;
        write!(f, "window={:.1?}", self.window)
    }
}

#[cfg(test)]
mod tests {
    use super::{HeldTally, Hold, TOUCH_REPORT_INTERVAL, TouchLatency, TouchLatencyReport};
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
        latency.touched(stamp(TouchStampKind::Down, 1_000), 1_000);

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
        latency.touched(stamp(TouchStampKind::Up, 1_000), 1_000);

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
        latency.touched(stamp(TouchStampKind::Up, 1_000), 1_000);
        let t0 = Instant::now();
        assert_eq!(latency.committed(1_100, t0), None);
        latency.touched(stamp(TouchStampKind::Down, 1_150), 1_150);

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
        latency.touched(stamp(TouchStampKind::Down, u32::MAX - 49), u32::MAX - 49);

        let report = report_after(&mut latency, &[50]);
        assert_eq!(
            report.press.map(|press| press.max),
            Some(Duration::from_millis(100))
        );
    }

    #[test]
    fn a_touch_splits_into_its_delivery_and_its_wait_for_the_first_frame_to_start() {
        let mut latency = TouchLatency::default();
        latency.touched(stamp(TouchStampKind::Down, 1_000), 1_008);
        latency.render_started(1_030);
        latency.render_started(1_060);

        let report = report_after(&mut latency, &[1_050]);
        assert_eq!(
            (
                report.delivery.map(|delivery| delivery.max),
                report.queue.map(|queue| (queue.n, queue.max)),
            ),
            (
                Some(Duration::from_millis(8)),
                Some((1, Duration::from_millis(22)))
            ),
            "only the first frame to start ends the wait"
        );
    }

    #[test]
    fn a_touch_counts_the_gate_that_held_it_last_and_every_pass_held() {
        let mut latency = TouchLatency::default();
        latency.touched(stamp(TouchStampKind::Down, 1_000), 1_000);
        latency.held(Hold::InterFrame);
        latency.held(Hold::Target);
        latency.render_started(1_020);
        latency.held(Hold::Unwanted);
        assert_eq!(latency.committed(1_030, Instant::now()), None);
        latency.touched(stamp(TouchStampKind::Up, 1_100), 1_100);
        latency.render_started(1_110);

        let report = report_after(&mut latency, &[1_120]);
        assert_eq!(
            report.held,
            HeldTally {
                never: 1,
                last_target: 1,
                passes: 2,
                ..HeldTally::default()
            },
            "a pass after the frame started no longer holds the touch"
        );
    }
}
