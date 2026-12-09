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

//! The widget's tree: the photo, the overlay when it shows,
//! and the two tap halves.

use std::num::NonZeroUsize;

use bmc_wasm_sdk::*;

use crate::Sizing;
use crate::fit::{self, DrawRect};
use crate::indicator::{self, Position};
use crate::slideshow::{Overlay, Side, Touch};

const KEY_LEFT: &str = "photo_left";
const KEY_RIGHT: &str = "photo_right";
const MESSAGE_TEXT_SIZE: u32 = 24;

/// `draw_photo` runs once per half with the whole widget's rect, shifted to the half's origin;
/// the half clips it to its own box.
#[must_use]
pub fn photo_view(
    draw_photo: impl Fn(DrawRect) -> Draw,
    (width, height): (f32, f32),
    position: Position,
    overlay: Overlay,
) -> Node {
    let layout = match overlay {
        Overlay::Shown => Some(indicator::layout(width, height, position.count)),
        Overlay::Hidden => None,
    };
    let draws_at = |origin_x: f32| {
        let mut draws = vec![draw_photo(DrawRect {
            x: -origin_x,
            y: 0.0,
            width,
            height,
        })];
        if let Some(layout) = &layout {
            draws.extend(indicator::draws(layout, position.index, origin_x));
        }
        draws
    };

    if position.count == NonZeroUsize::MIN {
        return col(
            props!(background: BLACK),
            [canvas(props!(flex: 1.0), draws_at(0.0))],
        );
    }
    let left_width = (width / 2.0).floor();
    row(
        props!(background: BLACK),
        [
            touchable(
                KEY_LEFT,
                props!(width: left_width, height: height),
                draws_at(0.0),
            ),
            touchable(
                KEY_RIGHT,
                props!(flex: 1.0, height: height),
                draws_at(left_width),
            ),
        ],
    )
}

/// The host decodes a photo already fitted to the widget:
/// a filling one is cropped to the box, a whole one of `aspect` sits centred in it.
#[must_use]
pub fn draw_picture(bitmap: BitmapId, sizing: Sizing, aspect: f32, rect: DrawRect) -> Draw {
    let at = match sizing {
        Sizing::Cover => rect,
        Sizing::Contain => fit::place(Sizing::Contain, aspect, rect),
    };
    Draw::bitmap_id(at.x, at.y, at.width, at.height, Some(bitmap))
}

/// A line of text in place of the photo; it takes no tap.
#[must_use]
pub fn message_view(message: &str) -> Node {
    col(
        props!(background: BLACK),
        [center(
            props!(flex: 1.0),
            [text(
                message.to_owned(),
                style!(
                    size: MESSAGE_TEXT_SIZE,
                    weight: FontWeight::REGULAR,
                    color: GRAY_30,
                    line_height: 1.0
                ),
            )],
        )],
    )
}

#[must_use]
pub fn touch_of(result: &TreeRenderResult) -> Touch {
    if result.clicks.contains_key(KEY_LEFT) {
        Touch::Click(Side::Left)
    } else if result.clicks.contains_key(KEY_RIGHT) {
        Touch::Click(Side::Right)
    } else if result.drags.contains_key(KEY_LEFT) || result.drags.contains_key(KEY_RIGHT) {
        Touch::Drag
    } else {
        Touch::Nothing
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::num::NonZeroUsize;

    use bmc_wasm_sdk::*;

    use super::{KEY_LEFT, KEY_RIGHT, draw_picture, message_view, photo_view, touch_of};
    use crate::Sizing;
    use crate::indicator::{self, Position};
    use crate::slideshow::{Overlay, Side, Touch};
    use crate::testing::anchors;

    const SIX: NonZeroUsize = NonZeroUsize::new(6).expect("BUG: six is not zero");
    const MEDIUM: (f32, f32) = (638.0, 238.0);
    /// Absorbs float rounding from shifting a draw into a half and back.
    const TOLERANCE: f32 = 0.01;

    /// One draw's anchor points in widget coordinates.
    type Shape = Vec<(f32, f32)>;

    /// The view at Medium, with a photo stand-in that needs no asset host.
    fn view(count: NonZeroUsize, overlay: Overlay) -> Node {
        photo_view(
            |r| Draw::rect(r.x, r.y, r.width, r.height, BLACK),
            MEDIUM,
            Position { index: 0, count },
            overlay,
        )
    }

    /// The draws of each half in widget coordinates, left first.
    fn halves(overlay: Overlay) -> [Vec<Shape>; 2] {
        halves_of(view(SIX, overlay))
    }

    fn halves_of(view: Node) -> [Vec<Shape>; 2] {
        let Node::Row(_, halves) = view else {
            panic!("the view is not a row of halves");
        };
        let [
            Node::Canvas {
                props: left_props,
                draws: left,
                ..
            },
            Node::Canvas { draws: right, .. },
        ] = halves.as_slice()
        else {
            panic!("the view is not two canvases");
        };
        [shapes(left, 0.0), shapes(right, left_props.width)]
    }

    fn shapes(draws: &[Draw], origin_x: f32) -> Vec<Shape> {
        draws
            .iter()
            .map(|draw| {
                anchors(draw)
                    .into_iter()
                    .map(|(x, y)| (x + origin_x, y))
                    .collect()
            })
            .collect()
    }

    fn photo() -> Shape {
        vec![(0.0, 0.0), MEDIUM]
    }

    fn same(a: &[Shape], b: &[Shape]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| {
                        (a.0 - b.0).abs() < TOLERANCE && (a.1 - b.1).abs() < TOLERANCE
                    })
            })
    }

    fn hit() -> TouchHit {
        TouchHit {
            x: 1.0,
            y: 1.0,
            width: 2.0,
            height: 2.0,
        }
    }

    #[wasm_test]
    fn taps_split_into_a_left_and_a_right_half() {
        let Node::Row(_, halves) = view(SIX, Overlay::Hidden) else {
            panic!("the view is not a row of halves");
        };
        let [
            Node::Canvas {
                props: left,
                touch_key: left_key,
                ..
            },
            Node::Canvas {
                props: right,
                touch_key: right_key,
                ..
            },
        ] = halves.as_slice()
        else {
            panic!("the view is not two touch canvases");
        };

        assert_eq!(
            (
                left_key.as_deref(),
                left.width,
                right_key.as_deref(),
                right.flex
            ),
            (Some(KEY_LEFT), 319.0, Some(KEY_RIGHT), 1.0),
            "left half, 319 of 638 px; the right half takes the rest"
        );
    }

    #[wasm_test]
    fn one_photo_takes_no_tap() {
        assert!(interaction_keys(&view(NonZeroUsize::MIN, Overlay::Hidden)).is_empty());
    }

    #[wasm_test]
    fn one_photo_fills_the_widget_with_the_photo() {
        let Node::Column(_, children) = view(NonZeroUsize::MIN, Overlay::Hidden) else {
            panic!("a single photo is not one column");
        };
        let [Node::Canvas { props, draws, .. }] = children.as_slice() else {
            panic!("a single photo is not one canvas");
        };

        assert!(
            (props.flex - 1.0).abs() < TOLERANCE
                && same(&shapes(draws.as_slice(), 0.0), &[photo()]),
            "flex {} draws {draws:?}",
            props.flex
        );
    }

    // At an odd width a fractional seam would leave the halves half a pixel apart.
    #[wasm_test]
    fn halves_meet_on_a_whole_pixel_at_an_odd_width() {
        let Node::Row(_, halves) = photo_view(
            |r| Draw::rect(r.x, r.y, r.width, r.height, BLACK),
            (317.0, 238.0),
            Position {
                index: 0,
                count: SIX,
            },
            Overlay::Hidden,
        ) else {
            panic!("the view is not a row of halves");
        };
        let [Node::Canvas { props, .. }, _] = halves.as_slice() else {
            panic!("the view is not two canvases");
        };

        assert_eq!(props.width.fract(), 0.0, "left half {} px", props.width);
    }

    #[wasm_test]
    fn resting_view_draws_only_the_photo() {
        let [left, right] = halves(Overlay::Hidden);

        assert!(
            same(&left, &[photo()]) && same(&right, &[photo()]),
            "{left:?} and {right:?}"
        );
    }

    #[wasm_test]
    fn shown_overlay_draws_over_the_photo() {
        let [left, _] = halves(Overlay::Shown);
        let overlay = indicator::draws(&indicator::layout(MEDIUM.0, MEDIUM.1, SIX), 0, 0.0);
        let expected: Vec<Shape> = std::iter::once(photo())
            .chain(shapes(&overlay, 0.0))
            .collect();

        assert!(
            same(&left, &expected),
            "the photo, then the whole overlay: {left:?}"
        );
    }

    // Where the halves meet, the picture must not jump or lose the overlay.
    #[wasm_test]
    fn both_halves_draw_the_same_picture() {
        let [left, right] = halves(Overlay::Shown);

        assert!(same(&left, &right), "{left:?} and {right:?}");
    }

    #[wasm_test]
    fn filling_picture_covers_the_widget_in_both_halves() {
        let bitmap = BitmapId::from_wire(1).expect("BUG: one is a bitmap id");
        let square = 1.0;
        let [left, right] = halves_of(photo_view(
            |r| draw_picture(bitmap, Sizing::Cover, square, r),
            MEDIUM,
            Position {
                index: 0,
                count: SIX,
            },
            Overlay::Hidden,
        ));

        assert!(
            same(&left, &[photo()]) && same(&right, &[photo()]),
            "{left:?} and {right:?}"
        );
    }

    // Catches a whole photo drawn at each half's own centre, or stretched to the widget.
    #[wasm_test]
    fn whole_picture_sits_centred_in_the_widget_across_both_halves() {
        let bitmap = BitmapId::from_wire(1).expect("BUG: one is a bitmap id");
        let square = 1.0;
        let [left, right] = halves_of(photo_view(
            |r| draw_picture(bitmap, Sizing::Contain, square, r),
            MEDIUM,
            Position {
                index: 0,
                count: SIX,
            },
            Overlay::Hidden,
        ));
        let centred = [vec![(200.0, 0.0), (438.0, 238.0)]];

        assert!(
            same(&left, &centred) && same(&right, &centred),
            "{left:?} and {right:?}"
        );
    }

    #[wasm_test]
    fn message_takes_no_tap() {
        assert!(interaction_keys(&message_view("Loading the photos")).is_empty());
    }

    #[wasm_test]
    fn click_on_the_left_half_reads_as_left() {
        let result = TreeRenderResult {
            clicks: HashMap::from([(KEY_LEFT.to_owned(), hit())]),
            drags: HashMap::new(),
        };

        assert_eq!(touch_of(&result), Touch::Click(Side::Left));
    }

    #[wasm_test]
    fn click_on_the_right_half_reads_as_right() {
        let result = TreeRenderResult {
            clicks: HashMap::from([(KEY_RIGHT.to_owned(), hit())]),
            drags: HashMap::new(),
        };

        assert_eq!(touch_of(&result), Touch::Click(Side::Right));
    }

    #[wasm_test]
    fn finger_held_on_either_half_is_a_drag() {
        let held_on = |key: &str| TreeRenderResult {
            clicks: HashMap::new(),
            drags: HashMap::from([(key.to_owned(), hit())]),
        };

        assert_eq!(
            [KEY_LEFT, KEY_RIGHT].map(|key| touch_of(&held_on(key))),
            [Touch::Drag, Touch::Drag]
        );
    }

    #[wasm_test]
    fn empty_result_is_nothing() {
        assert_eq!(touch_of(&TreeRenderResult::default()), Touch::Nothing);
    }
}
