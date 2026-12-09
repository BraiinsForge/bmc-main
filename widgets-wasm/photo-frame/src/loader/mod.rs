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

//! Which photo to open next, at which size, and which decoded pictures to keep.
//!
//! The host decodes one picture at a time and cannot cancel a decode,
//! so the loader runs one open or decode at a time.
//! It keeps one full-size picture and up to four small previews:
//! the current photo's, the photos either side and the one on screen,
//! so that a tap shows the photo it steps to at once.
//!
//! Generic over the host's types so its rules run without a host:
//! `K` names a photo, `P` is a decoded picture, `F` cancels an open when dropped,
//! and `J` names a decode.

use crate::slideshow::{Step, Up};

/// The size a photo is decoded at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Full,
    /// The widget's sides over [`PREVIEW_DIVISOR`]: a JPEG decodes at a fraction of the full cost.
    Preview,
}

pub const PREVIEW_DIVISOR: u32 = 8;

/// The photos the slideshow wants decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted<K> {
    pub previous: K,
    pub current: K,
    pub next: K,
    pub step: Step,
}

impl<K: Clone + Eq> Wanted<K> {
    /// The photo at `index` and the ones either side,
    /// wrapping from the first photo to the last and back.
    #[must_use]
    pub fn at(photos: &[K], index: usize, step: Step) -> Self {
        let count = photos.len();
        Self {
            previous: photos[(index + count - 1) % count].clone(),
            current: photos[index].clone(),
            next: photos[(index + 1) % count].clone(),
            step,
        }
    }

    fn names(&self, key: &K) -> bool {
        [&self.previous, &self.current, &self.next].contains(&key)
    }
}

/// A decoded picture and its photo's width over its height:
/// the picture carries only a bitmap, and Fit needs the shape to centre it.
pub struct Decoded<P> {
    pub picture: P,
    pub aspect: f32,
}

enum Job<K, F, J> {
    Opening {
        key: K,
        scale: Scale,
        _cancel: F,
    },
    Decoding {
        key: K,
        scale: Scale,
        id: J,
        aspect: f32,
    },
    /// A decode made at a fit since dropped: what it lands is dropped too.
    Discarding {
        id: J,
    },
}

pub struct Loader<K, P, F, J> {
    /// The one full-size picture: the current photo's,
    /// or the photo left, kept up until the current one replaces it.
    full: Option<(K, Decoded<P>)>,
    /// At most one per photo in `previous`, `current`, `next` and the one on screen.
    previews: Vec<(K, Decoded<P>)>,
    job: Option<Job<K, F, J>>,
    /// None while the slideshow has no photo, or sleeps: a picture landing then is dropped.
    wanted: Option<Wanted<K>>,
    on_screen: Option<(K, Scale)>,
    /// Photos whose preview failed,
    /// forgotten once they leave `previous`, `current` and `next`.
    no_preview: Vec<K>,
}

impl<K: Clone + Eq, P, F, J: Copy + Eq> Loader<K, P, F, J> {
    pub const EMPTY: Self = Self {
        full: None,
        previews: Vec::new(),
        job: None,
        wanted: None,
        on_screen: None,
        no_preview: Vec::new(),
    };

    /// Set what the slideshow wants (None: no photos) and drop what it no longer needs.
    /// Returns the photo to open now and the size to decode it at:
    /// the caller opens it and reports [`Self::opening`],
    /// or reports the failure when the host refuses the open.
    pub fn want(&mut self, wanted: Option<Wanted<K>>) -> Option<(K, Scale)> {
        self.wanted = wanted;
        let Some(wanted) = self.wanted.clone() else {
            self.full = None;
            self.previews.clear();
            self.no_preview.clear();
            self.on_screen = None;
            self.cancel_open();
            return None;
        };
        self.no_preview.retain(|key| wanted.names(key));
        self.on_screen = self.pick_on_screen();
        let on_screen = self.on_screen.clone();
        if self.full.as_ref().is_some_and(
            |(key, _)| !matches!(&on_screen, Some((shown, Scale::Full)) if shown == key),
        ) {
            self.full = None;
        }
        self.previews.retain(|(key, _)| {
            wanted.names(key) || on_screen.as_ref().is_some_and(|(shown, _)| shown == key)
        });
        let Some((key, scale)) = self.missing(&wanted) else {
            self.cancel_open();
            return None;
        };
        self.open(key, scale)
    }

    pub fn opening(&mut self, key: K, scale: Scale, cancel: F) {
        self.job = Some(Job::Opening {
            key,
            scale,
            _cancel: cancel,
        });
    }

    /// The open answered: its key and the size to decode it at, or None for no open in flight.
    /// The caller decodes the answer and reports [`Self::decoding`],
    /// or reports the failure.
    pub fn answered(&mut self) -> Option<(K, Scale)> {
        match self.job.take() {
            Some(Job::Opening { key, scale, .. }) => Some((key, scale)),
            other => {
                self.job = other;
                None
            }
        }
    }

    pub fn decoding(&mut self, key: K, scale: Scale, id: J, aspect: f32) {
        self.job = Some(Job::Decoding {
            key,
            scale,
            id,
            aspect,
        });
    }

    /// Keep a decoded picture the slideshow still wants, or drop it.
    /// A picture from another decode is dropped.
    pub fn landed(&mut self, id: J, picture: P) {
        let Some((key, scale, aspect)) = self.take_decode(id) else {
            return;
        };
        let Some(wanted) = &self.wanted else {
            return;
        };
        let kept = match scale {
            Scale::Full => key == wanted.current,
            Scale::Preview => wanted.names(&key) && self.preview(&key).is_none(),
        };
        if !kept {
            return;
        }
        let decoded = Decoded { picture, aspect };
        match scale {
            Scale::Full => self.full = Some((key, decoded)),
            Scale::Preview => self.previews.push((key, decoded)),
        }
        self.on_screen = self.pick_on_screen();
    }

    /// The decode `id` ended without a picture: its photo and size, or None for another decode.
    pub fn failed(&mut self, id: J) -> Option<(K, Scale)> {
        self.take_decode(id).map(|(key, scale, _)| (key, scale))
    }

    /// The preview of `key` cannot be made: stop asking for it
    /// while the photo stays in `previous`, `current` or `next`.
    pub fn preview_failed(&mut self, key: K) {
        if !self.no_preview.contains(&key) {
            self.no_preview.push(key);
        }
    }

    fn take_decode(&mut self, id: J) -> Option<(K, Scale, f32)> {
        match self.job.take() {
            Some(Job::Decoding {
                key,
                scale,
                id: job,
                aspect,
            }) if job == id => Some((key, scale, aspect)),
            Some(Job::Discarding { id: job }) if job == id => None,
            other => {
                self.job = other;
                None
            }
        }
    }

    /// Drop every picture and an open.
    /// A decode stays: it holds the host's slot until it lands.
    pub fn sleep(&mut self) {
        self.want(None);
    }

    /// Drop every picture and an open, to decode the photos again at another fit.
    /// A decode stays until it lands, but its picture is dropped.
    pub fn refit(&mut self) {
        self.full = None;
        self.previews.clear();
        self.on_screen = None;
        self.cancel_open();
        if let Some(Job::Decoding { id, .. }) = &self.job {
            self.job = Some(Job::Discarding { id: *id });
        }
    }

    #[must_use]
    pub fn shown(&self) -> Option<&Decoded<P>> {
        let (key, scale) = self.on_screen.as_ref()?;
        self.picture(key, *scale)
    }

    /// Whether the current photo is on screen, at either size.
    #[must_use]
    pub fn up(&self) -> Up {
        let current_shown = self
            .on_screen
            .as_ref()
            .zip(self.wanted.as_ref())
            .is_some_and(|((key, _), wanted)| *key == wanted.current);
        if current_shown {
            Up::Current
        } else {
            Up::Waiting
        }
    }

    /// The first rule that finds a picture wins.
    fn pick_on_screen(&self) -> Option<(K, Scale)> {
        let wanted = self.wanted.as_ref()?;
        let current = &wanted.current;
        if self.picture(current, Scale::Full).is_some() {
            return Some((current.clone(), Scale::Full));
        }
        if wanted.step == Step::Tapped && self.preview(current).is_some() {
            return Some((current.clone(), Scale::Preview));
        }
        // A timed change, or a tap faster than the previews, keeps the photo it left up.
        if let Some(on_screen) = &self.on_screen
            && self.picture(&on_screen.0, on_screen.1).is_some()
        {
            return Some(on_screen.clone());
        }
        self.preview(current)
            .map(|_| (current.clone(), Scale::Preview))
    }

    /// What to decode next, one at a time: after a tap the previews come first,
    /// so the next tap finds its photo previewed too.
    fn missing(&self, wanted: &Wanted<K>) -> Option<(K, Scale)> {
        let Wanted {
            previous,
            current,
            next,
            step,
        } = wanted;
        let full = Some((current, Scale::Full));
        // A lone photo takes no tap, so nothing would draw its preview.
        let alone = previous == current && next == current;
        let preview = |key| (!alone).then_some((key, Scale::Preview));
        let order = match step {
            Step::Timed => [full, preview(next), preview(previous), preview(current)],
            Step::Tapped => [
                preview(current).filter(|_| self.picture(current, Scale::Full).is_none()),
                preview(next),
                preview(previous),
                full,
            ],
        };
        order
            .into_iter()
            .flatten()
            .find(|(key, scale)| self.lacks(key, *scale))
            .map(|(key, scale)| (key.clone(), scale))
    }

    fn lacks(&self, key: &K, scale: Scale) -> bool {
        match scale {
            Scale::Full => self.picture(key, scale).is_none(),
            Scale::Preview => self.preview(key).is_none() && !self.no_preview.contains(key),
        }
    }

    fn picture(&self, key: &K, scale: Scale) -> Option<&Decoded<P>> {
        match scale {
            Scale::Full => self
                .full
                .as_ref()
                .filter(|(held, _)| held == key)
                .map(|(_, picture)| picture),
            Scale::Preview => self.preview(key),
        }
    }

    fn preview(&self, key: &K) -> Option<&Decoded<P>> {
        self.previews
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, picture)| picture)
    }

    /// Open `key` unless a job is already on its way:
    /// an open of anything else is cancelled, a decode is waited out.
    fn open(&mut self, key: K, scale: Scale) -> Option<(K, Scale)> {
        match &self.job {
            Some(Job::Decoding { .. } | Job::Discarding { .. }) => None,
            Some(Job::Opening {
                key: opening,
                scale: opening_scale,
                ..
            }) if *opening == key && *opening_scale == scale => None,
            Some(Job::Opening { .. }) | None => {
                self.job = None;
                Some((key, scale))
            }
        }
    }

    fn cancel_open(&mut self) {
        if let Some(Job::Opening { .. }) = &self.job {
            self.job = None;
        }
    }
}

#[cfg(test)]
mod tests;
