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

//! The slideshow's frame rules: when the photo changes, what a tap does,
//! when the overlay shows, and when to draw next.

use std::num::NonZeroUsize;

use crate::cycle::Cycle;

/// How long the overlay stays after the last tap.
pub const SHOWN_MS: u32 = 5_000;

/// The half of the widget a tap landed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// What a frame's tree reported back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Click(Side),
    /// A finger is held on a photo region.
    Drag,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextFrame {
    Now,
    /// In milliseconds.
    After(u32),
    /// Nothing is due: a touch, a params update or a landed picture asks for the next frame.
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    Hidden,
    Shown,
}

/// How the slideshow reached the photo it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// No tap reached it: the interval ran out,
    /// the slideshow started or woke, or the photos changed.
    Timed,
    /// A tap on the shown overlay stepped to it.
    Tapped,
}

/// Whether the current photo is on screen, at either size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Up {
    Current,
    /// The photo left, or nothing, is still up while the current one decodes.
    Waiting,
}

/// What to draw this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub overlay: Overlay,
    pub step: Step,
}

/// Whether a finger may be on the widget. Set by `on_touch`, which fires
/// before a press can show up in a frame's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reveal {
    Hidden,
    Shown { since_ms: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// The current photo is up and its interval counts.
    Counting,
    /// The current photo is not up yet; its interval starts in full when it is.
    Held,
    /// Back from off-scene: the next frame counts the gap,
    /// so a long one still moves on by one photo.
    Resuming,
    /// The photo shown before a short sleep is not up again yet;
    /// its interval goes on from where it was once it is.
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slideshow {
    cycle: Cycle,
    press: Press,
    reveal: Reveal,
    step: Step,
    clock: Clock,
}

impl Slideshow {
    pub const START: Self = Self {
        cycle: Cycle::START,
        press: Press::Up,
        reveal: Reveal::Hidden,
        step: Step::Timed,
        clock: Clock::Held,
    };

    pub fn press(&mut self) {
        self.press = Press::Down;
    }

    /// Report the next frames as timed,
    /// so the current photo decodes at full size first.
    pub fn forget_tap(&mut self) {
        self.step = Step::Timed;
    }

    /// The photo the slideshow is on, among `count` photos.
    #[must_use]
    pub fn index(&self, count: NonZeroUsize) -> usize {
        self.cycle.index(count)
    }

    /// The current photo moved; its interval goes on.
    pub fn follow(&mut self, index: usize) {
        self.cycle = self.cycle.moved_to(index);
    }

    /// Go to a photo no step reached: one an edit added, or the one after a photo that left.
    /// Its interval starts once it is up, so neither its decode nor a sleep skips it.
    pub fn jump_to(&mut self, index: usize) {
        self.cycle = self.cycle.moved_to(index);
        self.clock = Clock::Held;
        self.step = Step::Timed;
    }

    /// A photo that never showed before the sleep keeps its turn.
    pub fn wake(&mut self) {
        self.forget_tap();
        if matches!(self.clock, Clock::Counting | Clock::Paused) {
            self.clock = Clock::Resuming;
        }
    }

    /// What to draw this frame.
    /// Time counts once the photo is up; while pressed, the photo and the overlay
    /// are held even past their time,
    /// so the tap on release acts on what the finger went down on.
    /// A single photo never shows the overlay: it never wakes to hide it.
    pub fn frame(&mut self, elapsed_ms: u32, interval_ms: u32, count: NonZeroUsize) -> Frame {
        let cycle = match (self.clock, self.press) {
            (Clock::Held | Clock::Paused, Press::Up | Press::Down) => self.cycle,
            (Clock::Counting | Clock::Resuming, Press::Down) => self.cycle.elapse(elapsed_ms),
            (Clock::Counting | Clock::Resuming, Press::Up) => {
                self.cycle.tick(elapsed_ms, interval_ms, count)
            }
        };
        let moved = cycle.index(count) != self.cycle.index(count);
        if moved {
            self.step = Step::Timed;
        }
        self.cycle = cycle;
        self.clock = match (self.clock, moved) {
            (Clock::Counting, _) => Clock::Counting,
            (Clock::Held, _) | (Clock::Resuming, true) => Clock::Held,
            (Clock::Resuming, false) | (Clock::Paused, _) => Clock::Paused,
        };
        self.reveal = match self.reveal {
            Reveal::Hidden => Reveal::Hidden,
            Reveal::Shown { since_ms } => {
                let since_ms = since_ms.saturating_add(elapsed_ms);
                if count == NonZeroUsize::MIN || (self.press == Press::Up && since_ms >= SHOWN_MS) {
                    Reveal::Hidden
                } else {
                    Reveal::Shown { since_ms }
                }
            }
        };
        Frame {
            index: self.cycle.index(count),
            overlay: match self.reveal {
                Reveal::Hidden => Overlay::Hidden,
                Reveal::Shown { .. } => Overlay::Shown,
            },
            step: self.step,
        }
    }

    /// Whether the photo `frame` picked is up, read once the loader knows it is wanted:
    /// the frame that moves to a photo must already find it waiting.
    pub fn seen(&mut self, up: Up) {
        match (self.clock, up) {
            (Clock::Counting, Up::Waiting) => self.clock = Clock::Held,
            (Clock::Held, Up::Current) => {
                self.cycle = self.cycle.restart();
                self.clock = Clock::Counting;
            }
            (Clock::Paused, Up::Current) => self.clock = Clock::Counting,
            (Clock::Counting, Up::Current)
            | (Clock::Held | Clock::Paused, Up::Waiting)
            | (Clock::Resuming, Up::Current | Up::Waiting) => {}
        }
    }

    pub fn after(&mut self, touch: Touch, interval_ms: u32, count: NonZeroUsize) -> NextFrame {
        match touch {
            Touch::Click(side) => {
                match (self.reveal, side) {
                    (Reveal::Hidden, Side::Left | Side::Right) => {
                        self.cycle = self.cycle.restart();
                    }
                    (Reveal::Shown { .. }, Side::Left) => {
                        self.cycle = self.cycle.previous(count);
                        self.step = Step::Tapped;
                        self.clock = Clock::Held;
                    }
                    (Reveal::Shown { .. }, Side::Right) => {
                        self.cycle = self.cycle.next(count);
                        self.step = Step::Tapped;
                        self.clock = Clock::Held;
                    }
                }
                self.reveal = Reveal::Shown { since_ms: 0 };
                self.press = Press::Up;
                NextFrame::Now
            }
            Touch::Drag => {
                self.press = Press::Down;
                NextFrame::Now
            }
            Touch::Nothing => {
                self.press = Press::Up;
                if count == NonZeroUsize::MIN {
                    return NextFrame::Idle;
                }
                // A held photo needs no timer: its picture landing requests the frame.
                let photo_due_in = match self.clock {
                    Clock::Counting | Clock::Resuming => Some(self.cycle.remaining_ms(interval_ms)),
                    Clock::Held | Clock::Paused => None,
                };
                let overlay_due_in = match self.reveal {
                    Reveal::Hidden => None,
                    Reveal::Shown { since_ms } => Some(SHOWN_MS.saturating_sub(since_ms)),
                };
                match photo_due_in.into_iter().chain(overlay_due_in).min() {
                    None => NextFrame::Idle,
                    Some(0) => NextFrame::Now,
                    Some(wake_in) => NextFrame::After(wake_in),
                }
            }
        }
    }
}

/// The interval in milliseconds, at least one second,
/// saturating where `request_frame_after`'s `u32` ends.
#[must_use]
pub fn interval_ms(seconds: i32) -> u32 {
    u32::try_from(seconds.max(1))
        .expect("BUG: a value of at least one is positive")
        .saturating_mul(1_000)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use bmc_wasm_sdk::wasm_test;

    use super::{
        Frame, NextFrame, Overlay, SHOWN_MS, Side, Slideshow, Step, Touch, Up, interval_ms,
    };

    const INTERVAL_MS: u32 = 30_000;
    const FRAME_MS: u32 = 16;
    const COUNT: NonZeroUsize = NonZeroUsize::new(6).expect("BUG: six is not zero");

    /// A slideshow whose first photo is up, so its interval counts.
    fn started() -> Slideshow {
        let mut show = Slideshow::START;
        show.seen(Up::Current);
        show
    }

    /// A finger going down, as `on_touch` and the frame after it see it.
    fn down_frame(show: &mut Slideshow, elapsed_ms: u32) -> (Frame, NextFrame) {
        show.press();
        held_frame(show, elapsed_ms)
    }

    /// A frame while the finger stays down.
    /// No `press()`: `on_touch` does not fire for a still finger,
    /// so only the last `after(Touch::Drag)` holds it.
    fn held_frame(show: &mut Slideshow, elapsed_ms: u32) -> (Frame, NextFrame) {
        let frame = show.frame(elapsed_ms, INTERVAL_MS, COUNT);
        (frame, show.after(Touch::Drag, INTERVAL_MS, COUNT))
    }

    /// A finger lifting over the half it went down on.
    fn up_frame(show: &mut Slideshow, side: Side) -> (Frame, NextFrame) {
        show.press();
        let frame = show.frame(FRAME_MS, INTERVAL_MS, COUNT);
        (frame, show.after(Touch::Click(side), INTERVAL_MS, COUNT))
    }

    fn tap(show: &mut Slideshow, side: Side) -> NextFrame {
        down_frame(show, FRAME_MS);
        up_frame(show, side).1
    }

    fn untouched_frame(show: &mut Slideshow, elapsed_ms: u32) -> Frame {
        show.frame(elapsed_ms, INTERVAL_MS, COUNT)
    }

    /// An untouched render, in the widget's order: the frame,
    /// whether its photo is up, then when to draw next.
    fn untouched_render(show: &mut Slideshow, elapsed_ms: u32, up: Up) -> (Frame, NextFrame) {
        let frame = show.frame(elapsed_ms, INTERVAL_MS, COUNT);
        show.seen(up);
        (frame, show.after(Touch::Nothing, INTERVAL_MS, COUNT))
    }

    /// A slideshow whose overlay a first tap has just shown.
    fn revealed() -> Slideshow {
        let mut show = started();
        tap(&mut show, Side::Right);
        show
    }

    #[wasm_test]
    fn untouched_slideshow_shows_no_overlay() {
        let mut show = started();

        assert_eq!(
            untouched_frame(&mut show, FRAME_MS).overlay,
            Overlay::Hidden
        );
    }

    #[wasm_test]
    fn first_tap_shows_the_overlay_and_keeps_the_photo() {
        let mut show = started();
        let next = tap(&mut show, Side::Right);

        assert_eq!(
            (next, untouched_frame(&mut show, FRAME_MS)),
            (
                NextFrame::Now,
                Frame {
                    index: 0,
                    overlay: Overlay::Shown,
                    step: Step::Timed
                }
            )
        );
    }

    // The photo must not change under a finger about to tap again.
    #[wasm_test]
    fn first_tap_restarts_the_interval() {
        let mut show = started();
        untouched_frame(&mut show, 20_000);
        show.after(Touch::Nothing, INTERVAL_MS, COUNT);
        tap(&mut show, Side::Right);

        assert_eq!(untouched_frame(&mut show, 20_000).index, 0);
    }

    #[wasm_test]
    fn right_half_while_shown_goes_to_the_next_photo_at_once() {
        let mut show = revealed();
        let next = tap(&mut show, Side::Right);

        assert_eq!(
            (next, untouched_frame(&mut show, FRAME_MS).index),
            (NextFrame::Now, 1)
        );
    }

    #[wasm_test]
    fn left_half_while_shown_goes_to_the_previous_photo() {
        let mut show = revealed();
        tap(&mut show, Side::Left);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).index, 5);
    }

    #[wasm_test]
    fn overlay_stays_up_for_five_seconds() {
        let mut show = revealed();

        assert_eq!(
            untouched_frame(&mut show, SHOWN_MS - 1).overlay,
            Overlay::Shown
        );
    }

    #[wasm_test]
    fn overlay_hides_five_seconds_after_the_last_tap() {
        let mut show = revealed();

        assert_eq!(
            untouched_frame(&mut show, SHOWN_MS).overlay,
            Overlay::Hidden
        );
    }

    #[wasm_test]
    fn tap_while_shown_restarts_the_five_seconds() {
        let mut show = revealed();
        untouched_frame(&mut show, 4_000);
        tap(&mut show, Side::Right);

        assert_eq!(untouched_frame(&mut show, 4_000).overlay, Overlay::Shown);
    }

    #[wasm_test]
    fn shown_overlay_wakes_the_widget_to_hide_it() {
        let mut show = revealed();
        untouched_frame(&mut show, 1_000);

        assert_eq!(
            show.after(Touch::Nothing, INTERVAL_MS, COUNT),
            NextFrame::After(SHOWN_MS - 1_000)
        );
    }

    // A long hold must not turn the release into a second "show the overlay" tap:
    // the finger came down while it showed, so the release steps.
    #[wasm_test]
    fn held_finger_keeps_the_overlay_and_the_release_steps() {
        let mut show = revealed();
        down_frame(&mut show, FRAME_MS);
        let (held, _) = held_frame(&mut show, SHOWN_MS * 2);
        up_frame(&mut show, Side::Right);

        assert_eq!(
            (held.overlay, untouched_frame(&mut show, FRAME_MS).index),
            (Overlay::Shown, 1)
        );
    }

    #[wasm_test]
    fn release_without_a_click_after_five_seconds_hides_on_the_next_frame() {
        let mut show = revealed();
        down_frame(&mut show, SHOWN_MS);
        show.press();
        show.frame(FRAME_MS, INTERVAL_MS, COUNT);
        let next = show.after(Touch::Nothing, INTERVAL_MS, COUNT);

        assert_eq!(
            (next, untouched_frame(&mut show, FRAME_MS).overlay),
            (NextFrame::Now, Overlay::Hidden)
        );
    }

    #[wasm_test]
    fn held_press_asks_for_a_frame_at_once() {
        let mut show = started();

        assert_eq!(down_frame(&mut show, FRAME_MS).1, NextFrame::Now);
    }

    #[wasm_test]
    fn held_press_past_the_interval_keeps_the_photo() {
        let mut show = started();
        down_frame(&mut show, FRAME_MS);

        assert_eq!(held_frame(&mut show, INTERVAL_MS).0.index, 0);
    }

    // A release and the next finger-down can land in one input drain:
    // the click lifts the press, and only the drag puts it down again.
    #[wasm_test]
    fn drag_after_a_tap_holds_the_photo_and_the_overlay() {
        let mut show = revealed();
        held_frame(&mut show, FRAME_MS);
        let (frame, _) = held_frame(&mut show, INTERVAL_MS);

        assert_eq!((frame.index, frame.overlay), (0, Overlay::Shown));
    }

    #[wasm_test]
    fn untouched_frame_within_the_interval_waits_for_the_rest() {
        let mut show = started();
        untouched_frame(&mut show, 10_000);

        assert_eq!(
            show.after(Touch::Nothing, INTERVAL_MS, COUNT),
            NextFrame::After(20_000)
        );
    }

    #[wasm_test]
    fn untouched_frame_after_up_advances_by_time() {
        let mut show = started();
        down_frame(&mut show, FRAME_MS);
        untouched_frame(&mut show, FRAME_MS);
        show.after(Touch::Nothing, INTERVAL_MS, COUNT);

        assert_eq!(untouched_frame(&mut show, INTERVAL_MS).index, 1);
    }

    #[wasm_test]
    fn time_held_counts_toward_the_interval() {
        let mut show = started();
        down_frame(&mut show, 20_000);
        untouched_frame(&mut show, FRAME_MS);

        assert_eq!(
            show.after(Touch::Nothing, INTERVAL_MS, COUNT),
            NextFrame::After(INTERVAL_MS - 20_000 - FRAME_MS)
        );
    }

    // A release that is no tap (finger slid off, touch cancelled)
    // after holding across the expiry
    // must not leave the overdue change waiting a whole interval.
    #[wasm_test]
    fn release_without_a_click_after_the_expiry_changes_on_the_next_frame() {
        let mut show = started();
        down_frame(&mut show, INTERVAL_MS);
        let frame = untouched_frame(&mut show, FRAME_MS);
        let next = show.after(Touch::Nothing, INTERVAL_MS, COUNT);

        assert_eq!(
            (
                frame.index,
                next,
                untouched_frame(&mut show, FRAME_MS).index
            ),
            (0, NextFrame::Now, 1)
        );
    }

    // The tap the user sees is from the photo the finger went down on;
    // the expiry under the finger must not add a second step.
    #[wasm_test]
    fn tap_across_the_expiry_moves_one_photo_forward() {
        let mut show = revealed();
        down_frame(&mut show, INTERVAL_MS - FRAME_MS);
        held_frame(&mut show, 10_000);
        up_frame(&mut show, Side::Right);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).index, 1);
    }

    #[wasm_test]
    fn tap_across_the_expiry_moves_one_photo_back() {
        let mut show = revealed();
        down_frame(&mut show, INTERVAL_MS - FRAME_MS);
        held_frame(&mut show, 10_000);
        up_frame(&mut show, Side::Left);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).index, 5);
    }

    #[wasm_test]
    fn automatic_photo_change_keeps_the_overlay_and_its_time() {
        const SHORT_INTERVAL_MS: u32 = 3_000;
        let mut show = revealed();
        let frame = show.frame(SHORT_INTERVAL_MS, SHORT_INTERVAL_MS, COUNT);
        let next = show.after(Touch::Nothing, SHORT_INTERVAL_MS, COUNT);

        assert_eq!(
            (frame, next),
            (
                Frame {
                    index: 1,
                    overlay: Overlay::Shown,
                    step: Step::Timed
                },
                NextFrame::After(SHOWN_MS - SHORT_INTERVAL_MS)
            )
        );
    }

    // The list shrinking to one photo under a shown overlay must not leave it up:
    // a single photo never wakes to hide it.
    #[wasm_test]
    fn shrinking_to_one_photo_hides_the_overlay() {
        let mut show = revealed();

        assert_eq!(
            show.frame(FRAME_MS, INTERVAL_MS, NonZeroUsize::MIN).overlay,
            Overlay::Hidden
        );
    }

    #[wasm_test]
    fn one_photo_never_schedules_a_frame() {
        let mut show = started();
        show.frame(INTERVAL_MS, INTERVAL_MS, NonZeroUsize::MIN);

        assert_eq!(
            show.after(Touch::Nothing, INTERVAL_MS, NonZeroUsize::MIN),
            NextFrame::Idle
        );
    }

    /// Catches `frame` reporting a change the interval made as a tap.
    #[wasm_test]
    fn timer_step_reports_timed() {
        let mut show = started();
        let frame = untouched_frame(&mut show, INTERVAL_MS);

        assert_eq!((frame.index, frame.step), (1, Step::Timed));
    }

    /// Catches `after` not marking a step on the shown overlay as a tap.
    #[wasm_test]
    fn tap_on_the_shown_overlay_reports_tapped() {
        let mut show = revealed();
        tap(&mut show, Side::Right);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Tapped);
    }

    /// Catches `after` not marking a step back on the shown overlay as a tap.
    #[wasm_test]
    fn tap_back_on_the_shown_overlay_reports_tapped() {
        let mut show = revealed();
        tap(&mut show, Side::Left);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Tapped);
    }

    /// Catches a click on the hidden overlay counting as a tap, though the photo stays.
    #[wasm_test]
    fn tap_on_the_hidden_overlay_keeps_the_step() {
        let mut show = started();
        tap(&mut show, Side::Right);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Timed);
    }

    /// Catches `frame` keeping the tap's step once the interval moves on.
    #[wasm_test]
    fn timer_after_a_tap_reports_timed() {
        let mut show = revealed();
        tap(&mut show, Side::Right);
        untouched_render(&mut show, FRAME_MS, Up::Current);

        assert_eq!(untouched_frame(&mut show, INTERVAL_MS).step, Step::Timed);
    }

    /// Catches `forget_tap` leaving the step as it was.
    #[wasm_test]
    fn forgotten_tap_reports_timed() {
        let mut show = revealed();
        tap(&mut show, Side::Right);
        show.forget_tap();

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Timed);
    }

    /// Catches `follow` missing the new index: another photo would show.
    #[wasm_test]
    fn followed_photo_shows_at_its_new_index() {
        let mut show = started();
        show.follow(3);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).index, 3);
    }

    /// Catches `follow` restarting the interval of a photo that did not change.
    #[wasm_test]
    fn followed_photo_keeps_its_interval() {
        let mut show = started();
        untouched_frame(&mut show, INTERVAL_MS - 1_000);
        show.follow(3);

        assert_eq!(untouched_frame(&mut show, 1_000).index, 4);
    }

    /// Catches `follow` forgetting a tap: the neighbours' previews
    /// would wait behind the full picture of the photo the tap stepped to.
    #[wasm_test]
    fn followed_photo_keeps_the_tap() {
        let mut show = revealed();
        tap(&mut show, Side::Right);
        show.follow(3);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Tapped);
    }

    /// Catches `jump_to` missing the photo it goes to.
    #[wasm_test]
    fn jumped_photo_shows_at_once() {
        let mut show = started();
        show.jump_to(4);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).index, 4);
    }

    /// Catches `jump_to` not holding the clock: the photo left keeps counting,
    /// and the decode eats the new photo's turn.
    #[wasm_test]
    fn jumped_photo_waits_for_its_picture() {
        let mut show = started();
        untouched_render(&mut show, INTERVAL_MS - 1_000, Up::Current);
        show.jump_to(4);

        assert_eq!(untouched_render(&mut show, 5_000, Up::Waiting).0.index, 4);
    }

    /// Catches `jump_to` restarting the clock instead of holding it:
    /// a long sleep would move on before the photo ever showed.
    #[wasm_test]
    fn long_sleep_keeps_a_jumped_photo() {
        let mut show = started();
        untouched_render(&mut show, FRAME_MS, Up::Current);
        show.jump_to(4);
        show.wake();

        assert_eq!(
            untouched_render(&mut show, INTERVAL_MS * 100, Up::Waiting)
                .0
                .index,
            4
        );
    }

    /// Catches `jump_to` keeping a tap: the neighbours' previews
    /// would decode before the full picture of the photo it goes to.
    #[wasm_test]
    fn jumped_photo_reports_timed() {
        let mut show = revealed();
        tap(&mut show, Side::Right);
        show.jump_to(4);

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Timed);
    }

    /// Catches `wake` not forgetting the tap.
    #[wasm_test]
    fn wake_reports_timed() {
        let mut show = revealed();
        tap(&mut show, Side::Right);
        show.wake();

        assert_eq!(untouched_frame(&mut show, FRAME_MS).step, Step::Timed);
    }

    /// Catches the interval restarting after a short sleep, which keeps one photo up
    /// on a Deck cycling scenes, and the decode after the wake counting toward it.
    #[wasm_test]
    fn short_sleep_keeps_the_time_already_counted() {
        let mut show = started();
        untouched_render(&mut show, 20_000, Up::Current);
        show.wake();
        untouched_render(&mut show, 5_000, Up::Waiting);

        assert_eq!(
            untouched_render(&mut show, 1_000, Up::Current).1,
            NextFrame::After(5_000)
        );
    }

    /// Catches `wake` leaving a paused clock paused:
    /// the time away before the picture came back would not count.
    #[wasm_test]
    fn second_sleep_before_the_picture_is_back_counts_its_gap() {
        let mut show = started();
        untouched_render(&mut show, 20_000, Up::Current);
        show.wake();
        untouched_render(&mut show, 5_000, Up::Waiting);
        show.wake();

        assert_eq!(untouched_render(&mut show, 6_000, Up::Waiting).0.index, 1);
    }

    /// Catches `wake` holding the clock, so the gap off-scene would not count.
    #[wasm_test]
    fn long_sleep_moves_on_by_one_photo() {
        let mut show = started();
        untouched_render(&mut show, FRAME_MS, Up::Current);
        show.wake();

        assert_eq!(
            untouched_render(&mut show, INTERVAL_MS * 100, Up::Waiting)
                .0
                .index,
            1
        );
    }

    /// Catches `wake` resuming a held clock, so a long sleep skips a photo that never showed.
    #[wasm_test]
    fn long_sleep_before_the_photo_showed_keeps_it() {
        let mut show = started();
        untouched_render(&mut show, INTERVAL_MS, Up::Waiting);
        show.wake();

        assert_eq!(
            untouched_render(&mut show, INTERVAL_MS * 100, Up::Waiting)
                .0
                .index,
            1
        );
    }

    /// Catches a tapped step leaving the clock counting, so a sleep before its frame skips the photo.
    #[wasm_test]
    fn long_sleep_right_after_a_tap_keeps_the_photo_it_stepped_to() {
        let mut show = revealed();
        tap(&mut show, Side::Right);
        show.wake();

        assert_eq!(
            untouched_render(&mut show, INTERVAL_MS * 100, Up::Waiting)
                .0
                .index,
            1
        );
    }

    /// Catches `frame` counting time while the clock is held.
    #[wasm_test]
    fn slow_decode_cannot_skip_the_waiting_photo() {
        let mut show = started();
        untouched_render(&mut show, INTERVAL_MS, Up::Waiting);

        assert_eq!(
            untouched_render(&mut show, INTERVAL_MS * 2, Up::Waiting)
                .0
                .index,
            1
        );
    }

    /// Catches `seen(Up::Waiting)` not holding the clock: the decode eats the photo's interval.
    #[wasm_test]
    fn tick_seen_waiting_holds_on_that_frame() {
        let mut show = started();
        untouched_render(&mut show, INTERVAL_MS, Up::Waiting);

        assert_eq!(
            untouched_render(&mut show, 1_250, Up::Current).1,
            NextFrame::After(INTERVAL_MS)
        );
    }

    /// Catches a waiting photo dropping the overlay's timeout:
    /// the overlay would stay up until the photo's picture lands.
    #[wasm_test]
    fn overlay_hides_while_the_photo_is_waiting() {
        let mut show = revealed();
        tap(&mut show, Side::Right);

        assert_eq!(
            untouched_render(&mut show, FRAME_MS, Up::Waiting).1,
            NextFrame::After(SHOWN_MS - FRAME_MS)
        );
    }

    /// Catches `after` scheduling the interval while the photo it times is not up.
    #[wasm_test]
    fn interval_holds_while_the_photo_is_waiting() {
        let mut show = started();

        assert_eq!(
            untouched_render(&mut show, INTERVAL_MS, Up::Waiting).1,
            NextFrame::Idle
        );
    }

    /// Catches `seen(Up::Current)` not restarting the clock:
    /// a jumped-to photo would get only the rest of the interval
    /// of the photo it replaced.
    #[wasm_test]
    fn interval_starts_when_the_photo_is_up() {
        let mut show = started();
        untouched_render(&mut show, 20_000, Up::Current);
        show.jump_to(4);
        untouched_render(&mut show, FRAME_MS, Up::Waiting);

        assert_eq!(
            untouched_render(&mut show, FRAME_MS, Up::Current).1,
            NextFrame::After(INTERVAL_MS)
        );
    }

    #[wasm_test]
    fn interval_converts_seconds_to_milliseconds() {
        assert_eq!(interval_ms(30), 30_000);
    }

    #[wasm_test]
    fn interval_of_a_day_fits() {
        assert_eq!(interval_ms(86_400), 86_400_000);
    }

    #[wasm_test]
    fn interval_past_u32_milliseconds_saturates() {
        assert_eq!(interval_ms(i32::MAX), u32::MAX);
    }

    #[wasm_test]
    fn interval_below_one_second_is_one_second() {
        assert_eq!(interval_ms(-5), 1_000);
    }
}
