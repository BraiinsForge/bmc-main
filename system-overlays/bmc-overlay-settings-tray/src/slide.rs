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

use std::time::Instant;

use crate::dismiss::Pt;

/// The active touch's start point and latest position, for the dismiss
/// classifier (`start`→`end` on finger-up).
#[derive(Debug, Clone, Copy)]
pub(crate) struct TouchTrack {
    pub(crate) start: Pt,
    pub(crate) latest: Pt,
}

/// Duration of the reveal/dismiss slide ramp.
pub(crate) const SLIDE_MS: u64 = 180;

/// State of the panel's slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SlidePhase {
    /// No ramp active; the panel is settled (or was never revealed).
    #[default]
    Idle,
    /// Reveal armed; the panel holds off-screen until the first frame of the
    /// reveal is presented, which anchors the ramp clock. Anchoring at the
    /// trigger instead would let the first frame's paint cost consume the
    /// front of the ease-out ramp.
    RevealPending,
    Revealing {
        since: Instant,
    },
    /// The reveal ramp has elapsed but the settled frame (offset `0`) has not
    /// been presented yet. The ramp only presents frames while a tick observes
    /// it mid-flight, so a loop stall spanning the ramp end would otherwise
    /// freeze the panel at the last presented offset.
    RevealSettling,
    /// Dismiss armed; the panel holds the settled position until the first
    /// frame of the dismiss is presented, which anchors the ramp clock.
    DismissPending,
    Dismissing {
        since: Instant,
    },
}

/// Pure eased vertical slide for the panel band: the panel translates from
/// off-screen (`-height`) to settled (`0`) on reveal and back on dismiss.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Slide {
    pub(crate) phase: SlidePhase,
}

impl Slide {
    pub(crate) fn start_reveal(&mut self) {
        self.phase = SlidePhase::RevealPending;
    }

    pub(crate) fn start_dismiss(&mut self) {
        self.phase = SlidePhase::DismissPending;
    }

    /// Whether a dismiss has been started (pending, mid-ramp, or completed).
    pub(crate) fn is_dismissing(&self) -> bool {
        matches!(
            self.phase,
            SlidePhase::DismissPending | SlidePhase::Dismissing { .. }
        )
    }

    /// Input is accepted only while the panel is fully settled.
    pub(crate) fn accepts_input(&self) -> bool {
        matches!(self.phase, SlidePhase::Idle)
    }

    /// Anchor a pending ramp at the moment its first frame was presented.
    /// No-op in every other phase, so late or duplicate present notifications
    /// cannot restart a running ramp.
    pub(crate) fn anchor(&mut self, now: Instant) {
        match self.phase {
            SlidePhase::RevealPending => self.phase = SlidePhase::Revealing { since: now },
            SlidePhase::DismissPending => self.phase = SlidePhase::Dismissing { since: now },
            SlidePhase::Idle
            | SlidePhase::Revealing { .. }
            | SlidePhase::RevealSettling
            | SlidePhase::Dismissing { .. } => {}
        }
    }

    /// Advance the time-driven transition: a reveal ramp that has elapsed moves
    /// to `RevealSettling` until the settled frame is presented.
    pub(crate) fn advance(&mut self, now: Instant) {
        if let SlidePhase::Revealing { since } = self.phase
            && Self::progress(since, now) >= 1.0
        {
            self.phase = SlidePhase::RevealSettling;
        }
    }

    /// Whether the reveal ramp elapsed without the settled frame having been
    /// presented; keeps the tray requesting a render for that one final frame.
    pub(crate) fn needs_settle_frame(&self) -> bool {
        matches!(self.phase, SlidePhase::RevealSettling)
    }

    /// The settled frame was presented; the reveal is done.
    pub(crate) fn mark_settled(&mut self) {
        if matches!(self.phase, SlidePhase::RevealSettling) {
            self.phase = SlidePhase::Idle;
        }
    }

    /// Whether this is a clean slide or settle frame that can reuse attached content.
    pub(crate) fn reuses_content(&self, now: Instant, content_dirty: bool) -> bool {
        (self.animating(now) || self.needs_settle_frame()) && !content_dirty
    }

    /// Eased progress (0→1) of the active ramp at `now`. `ease-out` cubic so the
    /// panel decelerates as it settles.
    pub(crate) fn progress(start: Instant, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(start).as_millis();
        #[expect(
            clippy::cast_precision_loss,
            reason = "slide elapsed/duration are small millisecond counts"
        )]
        let linear = (elapsed as f32 / SLIDE_MS as f32).clamp(0.0, 1.0);
        let inv = 1.0 - linear;
        1.0 - inv * inv * inv
    }

    /// Vertical offset (px) of the panel band at `now`, given the panel
    /// `height`. `0` once settled (or when no slide is active).
    pub(crate) fn offset(&self, now: Instant, height: f32) -> f32 {
        match self.phase {
            SlidePhase::RevealPending => -height,
            SlidePhase::Revealing { since } => -height * (1.0 - Self::progress(since, now)),
            SlidePhase::Dismissing { since } => -height * Self::progress(since, now),
            SlidePhase::DismissPending | SlidePhase::RevealSettling | SlidePhase::Idle => 0.0,
        }
    }

    /// Whether a ramp is still in progress at `now`.
    pub(crate) fn animating(&self, now: Instant) -> bool {
        match self.phase {
            SlidePhase::Revealing { since } | SlidePhase::Dismissing { since } => {
                Self::progress(since, now) < 1.0
            }
            SlidePhase::RevealPending | SlidePhase::DismissPending => true,
            SlidePhase::RevealSettling | SlidePhase::Idle => false,
        }
    }

    /// Whether a dismiss ramp has fully completed at `now`.
    pub(crate) fn dismiss_done(&self, now: Instant) -> bool {
        match self.phase {
            SlidePhase::Dismissing { since } => Self::progress(since, now) >= 1.0,
            SlidePhase::Revealing { .. }
            | SlidePhase::RevealPending
            | SlidePhase::RevealSettling
            | SlidePhase::DismissPending
            | SlidePhase::Idle => false,
        }
    }
}
