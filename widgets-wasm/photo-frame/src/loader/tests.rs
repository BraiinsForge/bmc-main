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

use std::cell::RefCell;
use std::rc::Rc;

use bmc_wasm_sdk::wasm_test;

use super::{Loader, Scale, Wanted};
use crate::slideshow::{Step, Up};

type Key = usize;
type Log = Rc<RefCell<Vec<(Key, Scale)>>>;

const PORTRAIT: f32 = 0.75;
const LANDSCAPE: f32 = 1.5;

/// Odd photos are landscape, so a photo drawn with a neighbour's shape shows.
fn aspect(key: Key) -> f32 {
    if key.is_multiple_of(2) {
        PORTRAIT
    } else {
        LANDSCAPE
    }
}

/// A decoded picture that logs its key and size when dropped.
struct Picture {
    key: Key,
    scale: Scale,
    drops: Log,
}

impl Drop for Picture {
    fn drop(&mut self) {
        self.drops.borrow_mut().push((self.key, self.scale));
    }
}

/// An open's handle that logs its key and size when dropped, as dropping cancels the open.
struct Cancel {
    key: Key,
    scale: Scale,
    cancels: Log,
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.cancels.borrow_mut().push((self.key, self.scale));
    }
}

/// The loader driven as the widget drives it:
/// every open it asks for starts, and every decode succeeds.
/// Asking to open a photo while an open or a decode is in flight fails the test.
struct Host {
    loader: Loader<Key, Picture, Cancel, usize>,
    opens: Vec<(Key, Scale)>,
    made: Log,
    dropped: Log,
    cancelled: Log,
    open: Option<(Key, Scale)>,
    decode: Option<(usize, Key, Scale)>,
    decodes: usize,
}

impl Host {
    fn new() -> Self {
        Self {
            loader: Loader::EMPTY,
            opens: Vec::new(),
            made: Log::default(),
            dropped: Log::default(),
            cancelled: Log::default(),
            open: None,
            decode: None,
            decodes: 0,
        }
    }

    fn want(&mut self, wanted: Option<Wanted<Key>>) -> Option<(Key, Scale)> {
        let cancels = self.cancelled.borrow().len();
        let job = self.loader.want(wanted);
        self.forget_cancelled(cancels);
        if let Some((key, scale)) = job {
            assert!(
                self.open.is_none() && self.decode.is_none(),
                "asked to open {key} {scale:?} with the open of {:?} and the decode of {:?} in flight",
                self.open,
                self.decode
            );
            self.opens.push((key, scale));
            self.open = Some((key, scale));
            self.loader.opening(
                key,
                scale,
                Cancel {
                    key,
                    scale,
                    cancels: Rc::clone(&self.cancelled),
                },
            );
        }
        job
    }

    fn sleep(&mut self) {
        let cancels = self.cancelled.borrow().len();
        self.loader.sleep();
        self.forget_cancelled(cancels);
    }

    fn refit(&mut self) {
        let cancels = self.cancelled.borrow().len();
        self.loader.refit();
        self.forget_cancelled(cancels);
    }

    fn forget_cancelled(&mut self, cancels_before: usize) {
        if self.cancelled.borrow().len() > cancels_before {
            self.open = None;
        }
    }

    /// The open in flight answers, and its body goes to the decoder.
    fn answer(&mut self) -> Option<(Key, Scale)> {
        let job = self.loader.answered();
        assert_eq!(job, self.open.take(), "the answer is the open in flight");
        let (key, scale) = job?;
        let id = self.decodes;
        self.decodes += 1;
        self.loader.decoding(key, scale, id, aspect(key));
        self.decode = Some((id, key, scale));
        job
    }

    /// The decode in flight lands with its picture.
    fn land(&mut self) {
        let (id, key, scale) = self
            .decode
            .take()
            .expect("BUG: a test lands only a decode it started");
        let picture = self.picture(key, scale);
        self.loader.landed(id, picture);
    }

    fn fail(&mut self) -> Option<(Key, Scale)> {
        let (id, _, _) = self
            .decode
            .take()
            .expect("BUG: a test fails only a decode it started");
        self.loader.failed(id)
    }

    /// The preview decoding fails, and the widget reports it.
    fn fail_preview(&mut self) {
        let (key, scale) = self
            .fail()
            .expect("BUG: the loader names the decode a test started");
        assert_eq!(scale, Scale::Preview, "the decode that fails is a preview");
        self.loader.preview_failed(key);
    }

    fn picture(&self, key: Key, scale: Scale) -> Picture {
        self.made.borrow_mut().push((key, scale));
        Picture {
            key,
            scale,
            drops: Rc::clone(&self.dropped),
        }
    }

    /// Answer and land whatever `wanted` asks for until it asks for nothing more.
    fn settle(&mut self, wanted: &Wanted<Key>) {
        const MOST_STEPS: usize = 6;
        for _ in 0..MOST_STEPS {
            self.answer();
            if self.decode.is_some() {
                self.land();
            }
            if self.want(Some(wanted.clone())).is_none() {
                return;
            }
        }
        panic!("{wanted:?} still asks for opens after {MOST_STEPS} rounds");
    }

    fn shown(&self) -> Option<(Key, Scale)> {
        self.loader
            .shown()
            .map(|decoded| (decoded.picture.key, decoded.picture.scale))
    }

    fn shown_aspect(&self) -> Option<f32> {
        self.loader.shown().map(|decoded| decoded.aspect)
    }

    fn previews(&self) -> Vec<Key> {
        let mut keys: Vec<Key> = self.loader.previews.iter().map(|(key, _)| *key).collect();
        keys.sort_unstable();
        keys
    }

    fn dropped(&self) -> Vec<(Key, Scale)> {
        self.dropped.borrow().clone()
    }

    fn cancelled(&self) -> Vec<(Key, Scale)> {
        self.cancelled.borrow().clone()
    }

    /// How many pictures of `scale` are made and not yet dropped.
    fn held(&self, scale: Scale) -> usize {
        let count = |log: &Log| {
            log.borrow()
                .iter()
                .filter(|(_, made)| *made == scale)
                .count()
        };
        count(&self.made) - count(&self.dropped)
    }

    /// Four previews: the three photos wanted and the one left on screen.
    fn bounded(&self) -> bool {
        self.held(Scale::Full) <= 1 && self.held(Scale::Preview) <= 4
    }
}

fn timed(previous: Key, current: Key, next: Key) -> Wanted<Key> {
    Wanted {
        previous,
        current,
        next,
        step: Step::Timed,
    }
}

fn tapped(previous: Key, current: Key, next: Key) -> Wanted<Key> {
    Wanted {
        step: Step::Tapped,
        ..timed(previous, current, next)
    }
}

/// Photo 0 shown at full size, the previews of 2, 0 and 1 held, nothing in flight.
fn resting() -> Host {
    let mut host = Host::new();
    host.settle(&timed(2, 0, 1));
    host
}

/// Photo 0 shown at full size, the decode of photo 1's preview in flight.
fn decoding_next() -> Host {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.land();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host
}

/// Catches `Wanted::at` swapping the previous and next photos.
#[wasm_test]
fn neighbours_are_the_photos_either_side_of_the_current() {
    assert_eq!(Wanted::at(&[7, 8, 9], 1, Step::Timed), timed(7, 8, 9));
}

#[wasm_test]
fn next_after_the_last_photo_is_the_first() {
    assert_eq!(Wanted::at(&[7, 8, 9], 2, Step::Timed), timed(8, 9, 7));
}

/// Catches a timed step opening a preview before the full picture it waits on.
#[wasm_test]
fn first_want_opens_the_current_photo_at_full_size() {
    assert_eq!(
        Host::new().want(Some(timed(2, 0, 1))),
        Some((0, Scale::Full))
    );
}

/// Catches a second open starting while one is in flight: the host decodes one at a time.
#[wasm_test]
fn next_preview_opens_only_once_the_current_photo_is_shown() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    let while_opening = host.want(Some(timed(2, 0, 1)));
    host.answer();
    let while_decoding = host.want(Some(timed(2, 0, 1)));
    host.land();

    assert_eq!(
        (
            while_opening,
            while_decoding,
            host.want(Some(timed(2, 0, 1)))
        ),
        (None, None, Some((1, Scale::Preview)))
    );
}

/// Catches a preview of the previous, current or next photo left undecoded, or dropped.
#[wasm_test]
fn resting_slideshow_holds_the_current_photo_and_the_three_previews() {
    let host = resting();

    assert_eq!(
        (host.shown(), host.previews()),
        (Some((0, Scale::Full)), vec![0, 1, 2])
    );
}

/// Catches the full picture of the photo left kept beside the new one.
#[wasm_test]
fn timed_change_drops_the_photo_it_left_once_the_new_one_lands() {
    let mut host = resting();
    host.want(Some(timed(0, 1, 2)));
    host.answer();
    host.land();

    assert_eq!(host.dropped(), [(0, Scale::Full)]);
}

/// Catches a timed change opening a preview first, which delays the photo it waits on.
#[wasm_test]
fn timed_change_opens_the_new_photo_at_full_size() {
    let mut host = resting();

    assert_eq!(host.want(Some(timed(0, 1, 2))), Some((1, Scale::Full)));
}

#[wasm_test]
fn stepping_to_an_undecoded_photo_keeps_the_old_one_up_meanwhile() {
    let mut host = resting();
    let opened = host.want(Some(timed(0, 5, 0)));
    host.answer();

    assert_eq!(
        (opened, host.shown()),
        (Some((5, Scale::Full)), Some((0, Scale::Full)))
    );
}

#[wasm_test]
fn stepped_to_photo_goes_up_once_decoded() {
    let mut host = resting();
    host.want(Some(timed(0, 5, 0)));
    host.answer();
    host.land();

    assert_eq!(host.shown(), Some((5, Scale::Full)));
}

/// Catches the shape of the photo still decoding reaching the one kept up meanwhile.
#[wasm_test]
fn photo_kept_up_keeps_its_own_shape() {
    let mut host = resting();
    host.want(Some(timed(0, 5, 0)));
    host.answer();

    assert_eq!(host.shown_aspect(), Some(PORTRAIT));
}

/// Catches a picture going up with the shape of the photo it replaced.
#[wasm_test]
fn stepped_to_photo_goes_up_with_its_own_shape() {
    let mut host = resting();
    host.want(Some(timed(0, 5, 0)));
    host.answer();
    host.land();

    assert_eq!(host.shown_aspect(), Some(LANDSCAPE));
}

/// Catches previews piling up past the photos either side and the one on screen.
#[wasm_test]
fn previews_of_photos_no_longer_neighbours_are_dropped() {
    let mut host = resting();
    host.want(Some(timed(3, 0, 4)));

    assert_eq!(
        (host.previews(), host.dropped()),
        (vec![0], vec![(1, Scale::Preview), (2, Scale::Preview)])
    );
}

// The host cannot cancel a decode, and runs one at a time.
#[wasm_test]
fn decode_of_a_photo_no_longer_wanted_is_waited_out() {
    let mut host = decoding_next();

    assert_eq!(host.want(Some(timed(3, 4, 5))), None);
}

#[wasm_test]
fn decode_of_a_photo_no_longer_wanted_is_dropped_when_it_lands() {
    let mut host = decoding_next();
    host.want(Some(timed(3, 4, 5)));
    host.land();

    assert_eq!(
        (host.shown(), host.dropped()),
        (Some((0, Scale::Full)), vec![(1, Scale::Preview)])
    );
}

#[wasm_test]
fn wanted_photo_opens_once_the_unwanted_decode_lands() {
    let mut host = decoding_next();
    host.want(Some(timed(3, 4, 5)));
    host.land();

    assert_eq!(host.want(Some(timed(3, 4, 5))), Some((4, Scale::Full)));
}

#[wasm_test]
fn open_of_a_photo_no_longer_wanted_is_cancelled_for_the_wanted_one() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    let opened = host.want(Some(timed(2, 3, 4)));

    assert_eq!(
        (opened, host.cancelled()),
        (Some((3, Scale::Full)), vec![(0, Scale::Full)])
    );
}

/// Whether `key` opened at full size, and nothing opened twice or for another photo.
fn opens_itself_at_full_and_nothing_twice(opens: &[(Key, Scale)], key: Key) -> bool {
    opens.contains(&(key, Scale::Full))
        && opens.iter().enumerate().all(|(at, open)| {
            open.0 == key && !opens.iter().take(at).any(|earlier| earlier == open)
        })
}

/// Catches a lone photo decoded again as a preview nothing draws.
#[wasm_test]
fn single_photo_opens_only_its_full_picture() {
    let mut host = Host::new();
    host.settle(&Wanted::at(&[0], 0, Step::Timed));

    assert_eq!(host.opens, [(0, Scale::Full)]);
}

/// Catches each copy of a photo opened as if it were another photo.
#[wasm_test]
fn photo_listed_twice_opens_only_itself() {
    let mut host = Host::new();
    host.settle(&Wanted::at(&[0, 0], 0, Step::Timed));

    assert!(
        opens_itself_at_full_and_nothing_twice(&host.opens, 0),
        "{:?}",
        host.opens
    );
}

/// Catches a picture kept with no photos left to show.
#[wasm_test]
fn no_photos_drop_every_picture() {
    let mut host = resting();
    host.want(None);

    assert_eq!(host.dropped().len(), 4);
}

#[wasm_test]
fn no_photos_cancel_an_open() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.want(None);

    assert_eq!(host.cancelled(), [(0, Scale::Full)]);
}

#[wasm_test]
fn decode_landing_after_the_photos_went_is_dropped() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.want(None);
    host.land();

    assert_eq!(
        (host.shown(), host.dropped()),
        (None, vec![(0, Scale::Full)])
    );
}

/// Catches a picture kept through a sleep, holding memory off-scene.
#[wasm_test]
fn sleep_drops_every_picture() {
    let mut host = resting();
    host.sleep();

    assert_eq!(host.dropped().len(), 4);
}

#[wasm_test]
fn sleep_cancels_an_open() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.sleep();

    assert_eq!(host.cancelled(), [(0, Scale::Full)]);
}

#[wasm_test]
fn sleep_waits_out_a_decode_in_flight() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.sleep();

    assert_eq!(host.want(Some(timed(2, 0, 1))), None);
}

#[wasm_test]
fn picture_landing_while_asleep_is_dropped() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.sleep();
    host.land();

    assert_eq!(
        (host.shown(), host.dropped()),
        (None, vec![(0, Scale::Full)])
    );
}

#[wasm_test]
fn picture_landing_after_the_wake_is_shown() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.sleep();
    host.want(Some(timed(2, 0, 1)));
    host.land();

    assert_eq!(host.shown(), Some((0, Scale::Full)));
}

#[wasm_test]
fn refit_drops_every_picture() {
    let mut host = resting();
    host.refit();

    assert_eq!((host.shown(), host.dropped().len()), (None, 4));
}

#[wasm_test]
fn refit_cancels_an_open() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.refit();

    assert_eq!(host.cancelled(), [(0, Scale::Full)]);
}

#[wasm_test]
fn refit_waits_out_a_decode_in_flight() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.refit();

    assert_eq!(host.want(Some(timed(2, 0, 1))), None);
}

/// Catches a picture decoded at the old fit shown after the change.
#[wasm_test]
fn picture_landing_after_a_refit_is_dropped() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.refit();
    host.land();

    assert_eq!(
        (host.shown(), host.dropped()),
        (None, vec![(0, Scale::Full)])
    );
}

#[wasm_test]
fn after_a_refit_the_current_photo_opens_again_once_the_decode_lands() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.refit();
    host.land();

    assert_eq!(host.want(Some(timed(2, 0, 1))), Some((0, Scale::Full)));
}

/// Catches a preview kept only in the place it was opened for: it was next, now previous.
#[wasm_test]
fn preview_landing_as_a_new_neighbour_is_kept() {
    let mut host = decoding_next();
    host.want(Some(timed(1, 0, 4)));
    host.land();

    assert_eq!(host.previews(), [1]);
}

#[wasm_test]
fn landing_of_another_decode_leaves_the_one_in_flight() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    let stray = host.picture(7, Scale::Full);
    host.loader.landed(99, stray);
    host.land();

    assert_eq!(
        (host.shown(), host.dropped()),
        (Some((0, Scale::Full)), vec![(7, Scale::Full)])
    );
}

#[wasm_test]
fn failure_of_another_decode_leaves_the_one_in_flight() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    let stray = host.loader.failed(99);
    host.land();

    assert_eq!((stray, host.shown()), (None, Some((0, Scale::Full))));
}

#[wasm_test]
fn answer_without_an_open_leaves_the_decode_in_flight() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    let stray = host.loader.answered();
    host.land();

    assert_eq!((stray, host.shown()), (None, Some((0, Scale::Full))));
}

/// Catches a full-size failure reported as a preview's, or under another photo:
/// the photo that failed would never be left out.
#[wasm_test]
fn failed_decode_reports_its_photo_and_size() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();

    assert_eq!(host.fail(), Some((0, Scale::Full)));
}

#[wasm_test]
fn failed_decode_frees_the_slot() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    let _ = host.fail();

    assert_eq!(host.want(Some(timed(0, 1, 2))), Some((1, Scale::Full)));
}

/// Catches `previous` not wrapping from the first photo to the last.
#[wasm_test]
fn previous_before_the_first_photo_is_the_last() {
    assert_eq!(Wanted::at(&[7, 8, 9], 0, Step::Timed), timed(9, 7, 8));
}

/// Catches a tap waiting for the full picture instead of showing the cached preview.
#[wasm_test]
fn tap_shows_the_neighbours_preview_at_once() {
    let mut host = resting();
    host.want(Some(tapped(0, 1, 2)));

    assert_eq!(host.shown(), Some((1, Scale::Preview)));
}

/// Catches the photo left keeping its full picture once a preview replaced it.
#[wasm_test]
fn tap_drops_the_full_picture_it_left() {
    let mut host = resting();
    host.want(Some(tapped(0, 1, 2)));

    assert_eq!(host.dropped(), [(0, Scale::Full)]);
}

/// Catches a tapped-to photo staying soft once its full picture landed.
#[wasm_test]
fn full_decode_replaces_the_preview_after_a_tap() {
    let mut host = resting();
    host.settle(&tapped(0, 1, 2));

    assert_eq!(host.shown(), Some((1, Scale::Full)));
}

/// Catches a timed change showing the next photo's cached preview, a soft frame.
#[wasm_test]
fn timed_change_keeps_the_old_photo_until_the_full_one_lands() {
    let mut host = resting();
    host.want(Some(timed(0, 1, 2)));

    assert_eq!(host.shown(), Some((0, Scale::Full)));
}

/// Catches previews decoding first when the interval moved on, which stretches it further.
#[wasm_test]
fn timed_change_decodes_full_before_previews() {
    let mut host = Host::new();
    host.settle(&timed(2, 0, 1));

    assert_eq!(
        host.opens,
        [
            (0, Scale::Full),
            (1, Scale::Preview),
            (2, Scale::Preview),
            (0, Scale::Preview)
        ]
    );
}

/// Catches the full picture decoding before the previews a next tap needs.
#[wasm_test]
fn tap_decodes_previews_before_full() {
    let mut host = Host::new();
    host.settle(&tapped(2, 0, 1));

    assert_eq!(
        host.opens,
        [
            (0, Scale::Preview),
            (1, Scale::Preview),
            (2, Scale::Preview),
            (0, Scale::Full)
        ]
    );
}

/// Catches the current photo's preview being dropped or never decoded.
#[wasm_test]
fn tap_back_finds_the_left_photo_previewed() {
    let mut host = resting();
    host.want(Some(tapped(0, 1, 2)));
    host.want(Some(tapped(2, 0, 1)));

    assert_eq!(host.shown(), Some((0, Scale::Preview)));
}

/// Catches a second full picture held for a photo the slideshow left.
#[wasm_test]
fn full_landing_for_a_photo_no_longer_current_is_dropped() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.want(Some(tapped(0, 1, 2)));
    host.land();

    assert_eq!(
        (host.shown(), host.dropped()),
        (None, vec![(0, Scale::Full)])
    );
}

/// Catches the same photo previewed twice when it is both before and after the current one.
#[wasm_test]
fn two_photos_want_one_preview() {
    let mut host = Host::new();
    host.settle(&Wanted::at(&[0, 1], 0, Step::Timed));

    assert_eq!(
        host.opens,
        [(0, Scale::Full), (1, Scale::Preview), (0, Scale::Preview)]
    );
}

/// Catches a landing preview kept for the photo on screen alone, a fifth preview.
#[wasm_test]
fn preview_landing_for_a_photo_no_longer_a_neighbour_is_dropped() {
    let mut host = Host::new();
    let wanted = timed(2, 0, 1);
    while host.want(Some(wanted.clone())) != Some((0, Scale::Preview)) {
        host.answer();
        host.land();
    }
    host.answer();
    host.want(Some(timed(3, 4, 5)));
    host.land();

    assert_eq!(host.previews(), Vec::<Key>::new());
}

/// Catches a cached preview counting as up on a timed change, starting the interval early.
#[wasm_test]
fn waiting_for_the_full_picture_reports_waiting() {
    let mut host = resting();
    host.want(Some(timed(0, 1, 2)));

    assert_eq!(host.loader.up(), Up::Waiting);
}

/// Catches a preview not counting as the photo being up, which holds the interval after a tap.
#[wasm_test]
fn previewed_current_photo_reports_up() {
    let mut host = resting();
    host.want(Some(tapped(0, 1, 2)));

    assert_eq!(host.loader.up(), Up::Current);
}

/// Catches a tap to a photo without a preview dropping the picture on screen.
#[wasm_test]
fn failed_preview_keeps_the_full_picture_up() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.land();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.fail_preview();
    host.want(Some(tapped(0, 1, 2)));

    assert_eq!(host.shown(), Some((0, Scale::Full)));
}

/// Catches a timed change swapping a tapped-to photo's preview for the next photo's.
#[wasm_test]
fn timed_change_during_a_tapped_preview_keeps_that_preview() {
    let mut host = resting();
    host.want(Some(tapped(0, 1, 2)));
    host.want(Some(timed(1, 2, 0)));

    assert_eq!(host.shown(), Some((1, Scale::Preview)));
}

/// Catches a failing preview asked for on every frame.
#[wasm_test]
fn failed_preview_is_not_asked_for_again() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.land();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.fail_preview();

    assert_eq!(host.want(Some(timed(2, 0, 1))), Some((2, Scale::Preview)));
}

/// Catches a failed preview remembered for good, as the photos may have changed meanwhile.
#[wasm_test]
fn failed_preview_is_asked_for_again_once_its_photo_left_and_came_back() {
    let mut host = Host::new();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.land();
    host.want(Some(timed(2, 0, 1)));
    host.answer();
    host.fail_preview();
    host.want(Some(timed(3, 4, 5)));

    assert_eq!(host.want(Some(timed(2, 0, 1))), Some((1, Scale::Preview)));
}

/// Catches any picture on screen counting as up, which counts the decode as the photo's time.
#[wasm_test]
fn timed_step_to_an_undecoded_photo_reports_waiting_right_after_want() {
    let mut host = resting();
    host.want(Some(timed(0, 5, 0)));

    assert_eq!(host.loader.up(), Up::Waiting);
}

#[derive(Clone, Debug)]
enum Event {
    Want(Option<Wanted<Key>>),
    Answer,
    Land,
    FailPreview,
    Sleep,
}

/// Where a slideshow can stand among three photos, two and one, reached by either step:
/// with fewer than three, the neighbours are the same photo.
fn every_wanted() -> impl Iterator<Item = Wanted<Key>> {
    let lists: [&[Key]; 3] = [&[0, 1, 2], &[0, 1], &[0]];
    [Step::Timed, Step::Tapped]
        .into_iter()
        .flat_map(move |step| {
            lists.into_iter().flat_map(move |photos| {
                (0..photos.len()).map(move |index| Wanted::at(photos, index, step))
            })
        })
}

fn every_event() -> Vec<Event> {
    std::iter::once(Event::Want(None))
        .chain(every_wanted().map(|wanted| Event::Want(Some(wanted))))
        .chain([Event::Answer, Event::Land, Event::FailPreview, Event::Sleep])
        .collect()
}

/// Catches the loader asking for an open while a job is in flight,
/// holding more than one full picture or four previews,
/// or never settling on the wanted photo at full size.
#[wasm_test(fuel = 5e9, reason = "drives 4,913 event sequences to 12 ends each")]
fn any_step_sequence_runs_one_job_at_a_time_and_settles() {
    let events = every_event();
    for first in &events {
        for second in &events {
            for third in &events {
                for settled in every_wanted() {
                    let mut host = Host::new();
                    for event in [first, second, third] {
                        match event {
                            Event::Want(wanted) => {
                                host.want(wanted.clone());
                            }
                            Event::Answer => {
                                host.answer();
                            }
                            Event::Land if host.decode.is_some() => host.land(),
                            Event::FailPreview
                                if matches!(host.decode, Some((_, _, Scale::Preview))) =>
                            {
                                host.fail_preview();
                            }
                            Event::Land | Event::FailPreview => {}
                            Event::Sleep => host.sleep(),
                        }
                        assert!(host.bounded(), "{first:?}, {second:?}, {third:?}");
                    }
                    host.settle(&settled);
                    assert!(
                        host.bounded(),
                        "{first:?}, {second:?}, {third:?}, then {settled:?}"
                    );

                    assert_eq!(
                        host.shown(),
                        Some((settled.current, Scale::Full)),
                        "{first:?}, {second:?}, {third:?}, then {settled:?}"
                    );
                }
            }
        }
    }
}
