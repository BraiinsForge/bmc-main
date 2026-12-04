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

//! A decoded picture the widget owns: dropping it frees its texture.
//!
//! For pictures refreshed too often to save, such as a camera snapshot.
//! Nothing is written to flash, so the host cannot rebuild a picture:
//! when the widget goes dormant, the host frees the texture, and [`Picture::id`] returns `None` from then on.
//! The widget decodes again after `on_wake`.
//!
//! Pictures own the `__picture` tag prefix,
//! and every SDK call that takes a tag or a slot name traps on one under it:
//! dropping a picture frees whatever sits under its tag.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use bmc_ui::BitmapId;
use bmc_wasm_protocol::{ImageJobId, TAG_DELIMITER};

use crate::host;
use crate::net::FetchBodyRef;
use crate::slot::{Awaiting, DecodeOutcome, Fit, remember_image_callback};
use crate::widget::{Receiver, RegisterError, Target};

const TAG_PREFIX: &str = "__picture";

/// Whether `tag` is the prefix pictures own or a tag under it, so evicting one could free the other.
const fn is_picture_tag(tag: &str) -> bool {
    const fn starts_with(bytes: &[u8], prefix: &[u8]) -> bool {
        match (bytes, prefix) {
            (_, []) => true,
            ([byte, bytes @ ..], [expected, prefix @ ..]) => {
                *byte == *expected && starts_with(bytes, prefix)
            }
            ([], [_, ..]) => false,
        }
    }
    let Some((head, tail)) = tag.as_bytes().split_at_checked(TAG_PREFIX.len()) else {
        return false;
    };
    starts_with(head, TAG_PREFIX.as_bytes())
        && match tail {
            [] => true,
            [next, ..] => *next as char == TAG_DELIMITER,
        }
}

/// Panics on a tag under the prefix pictures own; in a `const`, it fails the build instead.
pub(crate) const fn refuse_picture_tag(tag: &str) {
    assert!(
        !is_picture_tag(tag),
        "__picture tags belong to Picture: evicting either could free the other"
    );
}

/// A decoded bitmap that is freed when this value drops.
#[derive(Debug)]
pub struct Picture {
    number: u64,
    tag: String,
    id: BitmapId,
}

/// How a picture decode ended.
#[derive(Debug)]
pub enum PictureOutcome {
    /// The decoded picture; dropping it frees the texture.
    Ready(Picture),
    /// The decode or its upload failed.
    Failed,
    /// The decode ended while the widget slept, and nothing was uploaded.
    WhileDormant,
}

/// A picture decode's result as a method of the value it is delivered to.
pub type PictureReadyMethod<T> = fn(&mut T, ImageJobId, PictureOutcome);

impl Picture {
    /// Decode a callback-scoped fetch body off the render thread, without saving it;
    /// `method` runs on `to` with the result.
    ///
    /// A refusal hands the body back in [`RegisterError`],
    /// inside [`HandleError::Register`](crate::HandleError::Register) through a [`PartHandle`](crate::PartHandle),
    /// which drops `body` while the handle is not live.
    /// A result for a part dropped meanwhile is freed at once.
    #[must_use = "a refused decode hands the body back"]
    pub fn decode<'a, T: 'static, R: Receiver<T>>(
        to: &R,
        body: FetchBodyRef<'a>,
        fit: Fit,
        method: PictureReadyMethod<T>,
    ) -> R::Out<Result<ImageJobId, RegisterError<FetchBodyRef<'a>>>> {
        to.__register(|target| {
            let (number, tag) = next_tag();
            let (max_w, max_h, cover) = fit.to_host();
            let job_id = host::register_bitmap_fit_ref_unsaved(&tag, body, max_w, max_h, cover)
                .map_err(RegisterError::new)?;
            remember_image_callback(job_id, on_target(number, tag, target, method));
            Ok(job_id)
        })
    }

    /// The bitmap to draw, or `None` once the host released it while the widget slept;
    /// decode again to show the picture.
    /// Call it in `render` and keep no copy of the id:
    /// a kept id draws nothing after sleep, and may draw another bitmap once the picture drops.
    #[must_use]
    pub fn id(&self) -> Option<BitmapId> {
        let released = RELEASED.with_borrow(|released| released.contains(&self.number));
        (!released).then_some(self.id)
    }

    fn adopt(number: u64, tag: String, id: BitmapId) -> Self {
        DRAWN_BY.with_borrow_mut(|drawn_by| drawn_by.insert(id.to_ffi(), number));
        Self { number, tag, id }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        RELEASED.with_borrow_mut(|released| released.remove(&self.number));
        DRAWN_BY.with_borrow_mut(|drawn_by| {
            if drawn_by.get(&self.id.to_ffi()) == Some(&self.number) {
                drawn_by.remove(&self.id.to_ffi());
            }
        });
        host::evict_picture(&self.tag);
    }
}

thread_local! {
    /// Never reset: a tag used twice would let a stale drop free a newer picture.
    static NEXT_TAG: Cell<u64> = const { Cell::new(0) };
    /// Bitmap ID to the picture drawing it; a newer picture on a reused ID replaces the older one.
    static DRAWN_BY: RefCell<BTreeMap<u32, u64>> = const { RefCell::new(BTreeMap::new()) };
    /// Numbers of the pictures, not bitmap IDs, that sleep released.
    static RELEASED: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
}

fn next_tag() -> (u64, String) {
    let n = NEXT_TAG.get();
    NEXT_TAG.set(n + 1);
    let mut tag = String::from(TAG_PREFIX);
    tag.push(TAG_DELIMITER);
    ufmt::uwrite!(&mut tag, "{}", n).expect("BUG: String uWrite cannot fail");
    (n, tag)
}

fn release(bitmap_id: u32) {
    if let Some(number) = DRAWN_BY.with_borrow(|drawn_by| drawn_by.get(&bitmap_id).copied()) {
        RELEASED.with_borrow_mut(|released| released.insert(number));
    }
}

/// Builds the `Picture` before looking for the part, so a result nobody takes is dropped, and freed, here.
fn on_target<T: 'static>(
    number: u64,
    tag: String,
    target: Target<T>,
    method: PictureReadyMethod<T>,
) -> Awaiting {
    Awaiting::Method(Rc::new(move |job_id, outcome| {
        let outcome = match outcome {
            DecodeOutcome::Ready(id) => {
                PictureOutcome::Ready(Picture::adopt(number, tag.clone(), id))
            }
            DecodeOutcome::Failed => PictureOutcome::Failed,
            DecodeOutcome::WhileDormant => PictureOutcome::WhileDormant,
        };
        target.deliver(|value| method(value, job_id, outcome));
    }))
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod wasm {
    use crate::widget;

    /// Host entry point: sleep released this unsaved bitmap.
    #[unsafe(no_mangle)]
    pub extern "C" fn __on_bitmap_released(bitmap_id: u32) {
        widget::export(|| super::release(bitmap_id));
    }
}

#[cfg(test)]
mod tests {
    use bmc_ui::BitmapId;
    use bmc_wasm_protocol::{FetchRequestId, ImageJobId};

    use super::{Picture, PictureOutcome, next_tag, on_target};
    use crate::host;
    use crate::net::FetchResponse;
    use crate::slot::{Fit, remember_image_callback};
    use crate::wasm_test;
    use crate::widget::Part;

    /// A 1×1 green RGBA PNG; the host decodes it before the upload.
    const ONE_PX_PNG: [u8; 70] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60,
        0xf8, 0xcf, 0xf0, 0x1f, 0x00, 0x04, 0x01, 0x01, 0xff, 0xae, 0xb5, 0x55, 0xf5, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    struct Viewer {
        pictures: Vec<Picture>,
        endings: Vec<&'static str>,
    }

    impl Viewer {
        fn on_picture(&mut self, _job_id: ImageJobId, outcome: PictureOutcome) {
            match outcome {
                PictureOutcome::Ready(picture) => self.pictures.push(picture),
                PictureOutcome::Failed => self.endings.push("failed"),
                PictureOutcome::WhileDormant => self.endings.push("while dormant"),
            }
        }
    }

    fn job(wire: u32) -> ImageJobId {
        ImageJobId::from_wire(wire).expect("BUG: test ids are non-zero")
    }

    /// A texture under `tag`, as a finished decode leaves one.
    fn uploaded(tag: &str) -> BitmapId {
        host::register_picture_bitmap(tag, &ONE_PX_PNG)
            .expect("BUG: the runner's renderer takes a 1 px PNG")
    }

    /// How many assets the host held under `tag`; the count comes from evicting them.
    fn held_by_host(tag: &str) -> u32 {
        host::evict_picture(tag)
    }

    fn viewer_awaiting(wire: u32, number: u64, tag: &str) -> Part<Viewer> {
        let part = Part::new(Viewer {
            pictures: Vec::new(),
            endings: Vec::new(),
        });
        remember_image_callback(
            job(wire),
            on_target(number, tag.to_owned(), part.target(), Viewer::on_picture),
        );
        part
    }

    fn ready(wire: u32, bitmap: Option<BitmapId>) {
        let bitmap = bitmap.map_or(0, BitmapId::to_ffi);
        crate::widget::as_host(|| crate::slot::wasm::__on_image_ready(wire, bitmap));
    }

    fn released_by_host(bitmap: BitmapId) {
        crate::widget::as_host(|| super::wasm::__on_bitmap_released(bitmap.to_ffi()));
    }

    #[wasm_test]
    fn a_released_picture_has_no_bitmap_to_draw() {
        let (number, tag) = next_tag();
        let picture = Picture::adopt(number, tag.clone(), uploaded(&tag));

        released_by_host(picture.id);

        assert_eq!(
            picture.id(),
            None,
            "the host freed the texture while the widget slept; drawing the ID would show nothing"
        );
    }

    #[wasm_test]
    fn a_newer_picture_on_a_reused_bitmap_is_not_the_released_one() {
        let (old_number, old_tag) = next_tag();
        let bitmap = uploaded(&old_tag);
        let old = Picture::adopt(old_number, old_tag.clone(), bitmap);
        released_by_host(bitmap);
        host::evict_picture(&old_tag);
        let (new_number, new_tag) = next_tag();
        let reused = uploaded(&new_tag);
        assert_eq!(
            reused, bitmap,
            "BUG: the host must hand the freed ID to the next upload"
        );
        let new = Picture::adopt(new_number, new_tag, reused);

        let while_old_lives = new.id();
        drop(old);
        let after_old_dropped = new.id();
        released_by_host(bitmap);

        assert_eq!(
            (while_old_lives, after_old_dropped, new.id()),
            (Some(bitmap), Some(bitmap), None),
            "evicting a released picture's tag can hand its ID to a new one; the old picture's state must not leak to it"
        );
    }

    #[wasm_test]
    fn a_notice_for_another_bitmap_leaves_a_picture_drawable() {
        let (number, tag) = next_tag();
        let picture = Picture::adopt(number, tag.clone(), uploaded(&tag));
        let other = BitmapId::from_ffi(picture.id.to_ffi() + 1)
            .expect("BUG: the next ID up is a valid bitmap id");

        released_by_host(other);

        assert_eq!(
            picture.id(),
            Some(picture.id),
            "only the picture drawing the released bitmap loses it"
        );
    }

    #[wasm_test]
    fn a_ready_decode_hands_over_a_picture_of_its_bitmap() {
        let (number, tag) = next_tag();
        let bitmap = uploaded(&tag);
        let part = viewer_awaiting(20, number, &tag);

        ready(20, Some(bitmap));

        assert_eq!(
            part.with(|viewer| viewer.pictures.iter().map(Picture::id).collect::<Vec<_>>()),
            vec![Some(bitmap)]
        );
    }

    #[wasm_test]
    fn each_picture_gets_a_tag_of_its_own() {
        assert_ne!(
            next_tag().1,
            next_tag().1,
            "a shared tag would let one picture's drop free another's texture"
        );
    }

    #[wasm_test]
    fn dropping_a_picture_frees_its_own_texture_and_no_other() {
        let (number, mine) = next_tag();
        let picture = Picture::adopt(number, mine.clone(), uploaded(&mine));
        let (_, other) = next_tag();
        uploaded(&other);

        drop(picture);

        assert_eq!(
            (held_by_host(&mine), held_by_host(&other)),
            (0, 1),
            "a drop must free exactly its own texture"
        );
    }

    #[wasm_test]
    fn a_picture_for_a_dropped_part_is_freed_at_once() {
        let (number, tag) = next_tag();
        let bitmap = uploaded(&tag);
        let part = viewer_awaiting(22, number, &tag);
        drop(part);

        ready(22, Some(bitmap));

        assert_eq!(
            held_by_host(&tag),
            0,
            "the host uploaded the bitmap; with nobody to own it, it must be freed at once"
        );
    }

    #[wasm_test]
    fn a_failed_decode_hands_over_no_picture() {
        let (number, tag) = next_tag();
        let part = viewer_awaiting(23, number, &tag);

        ready(23, None);

        assert_eq!(
            part.with(|viewer| (viewer.pictures.len(), viewer.endings.clone())),
            (0, vec!["failed"])
        );
    }

    #[wasm_test]
    fn a_decode_finished_while_dormant_reaches_the_method() {
        let (number, tag) = next_tag();
        let part = viewer_awaiting(24, number, &tag);

        crate::widget::as_host(|| crate::slot::wasm::__on_image_dropped(24));

        assert_eq!(
            part.with(|viewer| viewer.endings.clone()),
            vec!["while dormant"]
        );
    }

    #[wasm_test]
    fn a_refused_decode_hands_the_body_back() {
        let request = FetchRequestId::from_wire(7).expect("BUG: seven is a valid request ID");
        let response = FetchResponse::with_host_body(request, 70);
        let body = response
            .body_ref()
            .expect("BUG: a host body has a reference");
        let part = Part::new(Viewer {
            pictures: Vec::new(),
            endings: Vec::new(),
        });

        let refused = Picture::decode(&part, body, Fit::Within { w: 1, h: 1 }, Viewer::on_picture)
            .expect_err("the host keeps no body for request 7, so it must refuse");

        assert_eq!(
            Some(refused.into_inner()),
            response.body_ref(),
            "a refused body goes back to the caller, which may decode it another way"
        );
    }

    #[wasm_test]
    fn the_picture_prefix_covers_its_own_segments_only() {
        assert_eq!(
            ["__picture", "__picture:3", "__pictures", "album_art"].map(super::is_picture_tag),
            [true, true, false, false],
            "a slot evicting `__picture` frees every picture; `__pictures` is another tag"
        );
    }

    #[wasm_test]
    #[should_panic(expected = "__picture tags belong to Picture")]
    fn a_slot_under_the_picture_prefix_is_refused() {
        let _ = crate::slot::BitmapSlot::new("__picture:0");
    }

    #[wasm_test]
    #[should_panic(expected = "__picture tags belong to Picture")]
    fn registering_under_the_picture_prefix_is_refused() {
        let _ = host::register_bitmap("__picture:0", &ONE_PX_PNG);
    }

    #[wasm_test]
    #[should_panic(expected = "__picture tags belong to Picture")]
    fn evicting_the_picture_prefix_is_refused() {
        host::evict_prefix("__picture");
    }
}
