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

//! Where the slideshow goes when the photos change.

use std::collections::HashSet;
use std::hash::Hash;
use std::num::NonZeroUsize;

use crate::slideshow::Slideshow;

/// Where the slideshow goes after the photos change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// The first photo the edit added, most likely the one just uploaded.
    Added(usize),
    /// The current photo is still in the list, now at this index.
    Moved(usize),
    /// The current photo is gone: the one after it, now at this index, takes its turn.
    Next(usize),
    /// There was no current photo, or no photo is left.
    Stay,
}

impl Landing {
    pub fn apply_to(self, slideshow: &mut Slideshow) {
        match self {
            Self::Added(index) | Self::Next(index) => slideshow.jump_to(index),
            Self::Moved(index) => slideshow.follow(index),
            Self::Stay => {}
        }
    }
}

/// `current` is the index in `before` of the photo the slideshow is on.
#[must_use]
pub fn landing<K: Eq>(before: &[K], current: Option<usize>, photos: &[K]) -> Landing {
    if let Some(index) = photos.iter().position(|photo| !before.contains(photo)) {
        return Landing::Added(index);
    }
    let Some(current) = current else {
        return Landing::Stay;
    };
    if let Some(index) = find(before, current, photos) {
        return Landing::Moved(index);
    }
    let count = before.len();
    (1..count)
        .find_map(|step| find(before, (current + step) % count, photos))
        .map_or(Landing::Stay, Landing::Next)
}

/// Where the photo at `at` in `before` is in `photos`.
/// Of a photo listed more than once, the copy nearest its old place:
/// copies look the same, so which one stands in matters little.
fn find<K: Eq>(before: &[K], at: usize, photos: &[K]) -> Option<usize> {
    let photo = before.get(at)?;
    photos
        .iter()
        .enumerate()
        .filter(|(_, other)| *other == photo)
        .map(|(index, _)| index)
        .min_by_key(|index| index.abs_diff(at))
}

/// Photos that failed to open or decode, left out until the photos change.
pub struct Failed<K>(HashSet<K>);

impl<K> Default for Failed<K> {
    fn default() -> Self {
        Self(HashSet::new())
    }
}

impl<K: Clone + Eq + Hash> Failed<K> {
    /// The photos the slideshow steps through; its index counts in this list.
    #[must_use]
    pub fn usable(&self, photos: &[K]) -> Vec<K> {
        photos
            .iter()
            .filter(|photo| !self.0.contains(*photo))
            .cloned()
            .collect()
    }

    /// Where the photo the slideshow is on sits in `photos`, failed ones included.
    fn current_in(&self, photos: &[K], slideshow: &Slideshow) -> Option<usize> {
        let usable: Vec<usize> = photos
            .iter()
            .enumerate()
            .filter(|(_, photo)| !self.0.contains(*photo))
            .map(|(at, _)| at)
            .collect();
        NonZeroUsize::new(usable.len())
            .and_then(|count| usable.get(slideshow.index(count)).copied())
    }

    /// Leave `photo` out of `photos`.
    pub fn add(&mut self, photo: K, photos: &[K], slideshow: &Slideshow) -> Landing {
        let before = self.usable(photos);
        let current = self.current_in(&before, slideshow);
        self.0.insert(photo);
        landing(&before, current, &self.usable(&before))
    }

    /// The photos changed from `before`: each is tried again.
    pub fn edited(&mut self, before: &[K], photos: &[K], slideshow: &Slideshow) -> Landing {
        let current = self.current_in(before, slideshow);
        self.0.clear();
        landing(before, current, photos)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use bmc_wasm_sdk::wasm_test;

    use super::{Failed, Landing, landing};
    use crate::slideshow::{Slideshow, Up};

    const INTERVAL_MS: u32 = 30_000;
    const COUNT: NonZeroUsize = NonZeroUsize::new(6).expect("BUG: six is not zero");

    fn on(index: usize) -> Slideshow {
        let mut slideshow = Slideshow::START;
        slideshow.jump_to(index);
        slideshow
    }

    /// Catches a failure left out without landing:
    /// the index would name the photo after the one shown.
    #[wasm_test]
    fn failure_of_an_earlier_photo_keeps_the_current_one() {
        let mut failed = Failed::default();

        assert_eq!(
            failed.add('b', &['a', 'b', 'c', 'd'], &on(2)),
            Landing::Moved(1)
        );
    }

    /// Catches the slideshow's index, which skips failed photos,
    /// read as an index into all of them.
    #[wasm_test]
    fn edit_follows_the_current_photo_past_a_failed_one() {
        let photos = ['a', 'b', 'c'];
        let mut failed = Failed::default();
        failed.add('b', &photos, &on(0));

        assert_eq!(
            failed.edited(&photos, &['b', 'c'], &on(1)),
            Landing::Moved(1)
        );
    }

    /// Catches an edit leaving a failed photo out: it is never tried again,
    /// and the landing, which counts in all the photos, names another one.
    #[wasm_test]
    fn edit_tries_a_failed_photo_again() {
        let photos = ['a', 'b', 'c'];
        let mut failed = Failed::default();
        failed.add('b', &photos, &on(0));
        let edited = ['a', 'b', 'c', 'd'];
        failed.edited(&photos, &edited, &on(1));

        assert_eq!(failed.usable(&edited), edited);
    }

    /// Catches the index staying put: the photo after it would show instead.
    #[wasm_test]
    fn removing_an_earlier_photo_keeps_the_current_one() {
        assert_eq!(
            landing(&['a', 'b', 'c'], Some(2), &['b', 'c']),
            Landing::Moved(1)
        );
    }

    /// Catches the jump going to the last photo added, or to none.
    #[wasm_test]
    fn adding_photos_lands_on_the_first_added() {
        assert_eq!(
            landing(&['a', 'b'], Some(0), &['a', 'b', 'c', 'd']),
            Landing::Added(2)
        );
    }

    /// Catches following the current photo before looking for an added one.
    #[wasm_test]
    fn an_added_photo_wins_over_the_current_one() {
        assert_eq!(
            landing(&['a', 'b'], Some(1), &['b', 'c']),
            Landing::Added(1)
        );
    }

    /// Catches telling added photos by the list growing instead of by what they are.
    #[wasm_test]
    fn a_copy_of_a_photo_already_there_is_not_added() {
        assert_eq!(
            landing(&['a', 'b'], Some(1), &['a', 'b', 'a']),
            Landing::Moved(1)
        );
    }

    /// Catches a removed photo's place going unclaimed, or to the photo before it.
    #[wasm_test]
    fn removing_the_current_photo_lands_on_the_one_after_it() {
        assert_eq!(
            landing(&['a', 'b', 'c'], Some(1), &['a', 'c']),
            Landing::Next(1)
        );
    }

    /// Catches the search for the next photo stopping at the end of the list.
    #[wasm_test]
    fn removing_the_last_photo_lands_on_the_first() {
        assert_eq!(
            landing(&['a', 'b', 'c'], Some(2), &['a', 'b']),
            Landing::Next(0)
        );
    }

    /// Catches looking no further than the photo right after the removed one.
    #[wasm_test]
    fn removing_the_current_photo_and_the_next_lands_past_both() {
        assert_eq!(
            landing(&['a', 'b', 'c', 'd'], Some(1), &['a', 'd']),
            Landing::Next(1)
        );
    }

    /// Catches following the first or the last copy of the photo shown:
    /// the slideshow would jump back, or skip the photos after it.
    #[wasm_test]
    fn the_copy_nearest_the_shown_one_is_followed() {
        assert_eq!(
            landing(
                &['a', 'b', 'a', 'c', 'a', 'd'],
                Some(2),
                &['a', 'b', 'a', 'c', 'a']
            ),
            Landing::Moved(2)
        );
    }

    /// A slideshow whose first photo is a second from the end of its interval.
    fn nearly_done() -> Slideshow {
        let mut slideshow = Slideshow::START;
        slideshow.seen(Up::Current);
        slideshow.frame(INTERVAL_MS - 1_000, INTERVAL_MS, COUNT);
        slideshow
    }

    /// Catches a moved photo jumped to: it would start its interval over.
    #[wasm_test]
    fn a_moved_photo_keeps_its_interval() {
        let mut slideshow = nearly_done();
        Landing::Moved(3).apply_to(&mut slideshow);

        assert_eq!(slideshow.frame(1_000, INTERVAL_MS, COUNT).index, 4);
    }

    /// Catches an added photo followed: the interval of the photo left would run on,
    /// and a slow decode or a sleep would move past the photo before it was ever up.
    #[wasm_test]
    fn an_added_photo_waits_for_its_picture() {
        let mut slideshow = nearly_done();
        Landing::Added(4).apply_to(&mut slideshow);

        assert_eq!(slideshow.frame(5_000, INTERVAL_MS, COUNT).index, 4);
    }

    /// Catches the photo after a removed one followed, as for an added photo.
    #[wasm_test]
    fn the_photo_after_a_removed_one_waits_for_its_picture() {
        let mut slideshow = nearly_done();
        Landing::Next(4).apply_to(&mut slideshow);

        assert_eq!(slideshow.frame(5_000, INTERVAL_MS, COUNT).index, 4);
    }
}
