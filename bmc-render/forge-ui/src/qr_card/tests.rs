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

use bmc_ui::{Draw, Fill, PathPaint};
use qrcodegen::QrCode;

use super::{
    BRACKET_WIDTH, ECC, EYE_RADIUS, Grid, HostQrCard, QUIET_ZONE_MODULES, QrCard, SKELETON_MODULES,
    modules_per_side,
};
use crate::Theme;

const SIZE: f32 = 240.0;
const URL: &str = "http://192.168.1.20";
/// 96 bytes, which takes version 6: at 41 modules a 240 px card's quiet zone
/// is narrower than the brackets need, so the margin widens.
const LONG: &str = "WIFI:T:WPA;S:Braiins Deck setup network 5 GHz;P:a much longer passphrase for the setup;H:false;;";

fn draws(payload: &str) -> Vec<Draw> {
    QrCard {
        payload: Some(payload),
        size: SIZE,
    }
    .draws(&Theme::default())
}

/// `payload`'s card painted pixel by pixel,
/// a light module dark as a scanner reads an inverted code,
/// and decoded by an independent reader.
/// The brackets count as background.
fn scan(payload: &str) -> String {
    let light = Fill::Solid(Theme::default().scheme.on_surface);
    let draws = draws(payload);
    let lit = |x: usize, y: usize| {
        #[expect(clippy::cast_precision_loss, reason = "a pixel of a 240 px card")]
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut top = None;
        for draw in &draws {
            if let Draw::Rect { x, y, w, h, fill } = draw
                && (*x..x + w).contains(&px)
                && (*y..y + h).contains(&py)
            {
                top = Some(*fill);
            } else if let Draw::Circle { cx, cy, r, fill } = draw
                && (px - cx).hypot(py - cy) <= *r
            {
                top = Some(*fill);
            }
        }
        top == Some(light)
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole, positive card size"
    )]
    let side = SIZE as usize;
    let mut image = rqrr::PreparedImage::prepare_from_bitmap(side, side, lit);
    let grids = image.detect_grids();
    let [grid] = grids.as_slice() else {
        panic!("one code on the card, found {}", grids.len());
    };
    grid.decode().expect("the card decodes").1
}

fn grid(payload: &str) -> Grid {
    let code = QrCode::encode_text(payload, ECC).expect("BUG: the payload encodes");
    Grid::fit(modules_per_side(&code), SIZE)
}

#[test]
fn the_card_scans_back_to_its_payload() {
    for payload in [URL, LONG] {
        assert_eq!(scan(payload), payload);
    }
}

#[test]
fn the_three_eyes_are_rounded() {
    let rounded_corners = draws(URL)
        .iter()
        .filter(
            |draw| matches!(draw, Draw::Circle { r, .. } if (r - EYE_RADIUS).abs() < f32::EPSILON),
        )
        .count();
    assert_eq!(rounded_corners, 3 * 4);
}

#[test]
fn an_accent_bracket_marks_each_corner() {
    let primary = Theme::default().accent.primary_container;
    let brackets = draws(URL)
        .iter()
        .filter(|draw| {
            matches!(draw, Draw::Path { paint: PathPaint::Stroke { color, .. }, .. } if *color == primary)
        })
        .count();
    assert_eq!(brackets, 4);
}

#[test]
fn no_light_module_falls_in_the_quiet_zone() {
    let grid = grid(URL);
    assert!(
        grid.origin >= f32::from(QUIET_ZONE_MODULES) * grid.module - 0.5,
        "a {QUIET_ZONE_MODULES}-module quiet zone"
    );
    let light = Fill::Solid(Theme::default().scheme.on_surface);
    for draw in draws(URL) {
        if let Draw::Rect { x, y, w, h, fill } = draw
            && fill == light
        {
            assert!(
                x >= grid.origin - 0.5 && x + w <= SIZE - grid.origin + 0.5,
                "a module at x {x}..{}",
                x + w
            );
            assert!(
                y >= grid.origin - 0.5 && y + h <= SIZE - grid.origin + 0.5,
                "a module at y {y}..{}",
                y + h
            );
        }
    }
}

#[test]
fn small_modules_still_leave_a_stroke_of_room_outside_the_brackets() {
    let clear = BRACKET_WIDTH - 0.01..=SIZE - BRACKET_WIDTH + 0.01;
    for draw in draws(LONG) {
        if let Draw::Path {
            points,
            paint: PathPaint::Stroke { .. },
            ..
        } = draw
        {
            for (x, y) in points {
                assert!(
                    clear.contains(&x) && clear.contains(&y),
                    "the bracket at ({x}, {y}) comes within a stroke of the card's edge"
                );
            }
        }
    }
}

#[test]
fn a_payload_too_long_to_encode_draws_nothing() {
    assert!(draws(&"x".repeat(8_000)).is_empty());
}

#[test]
fn different_payloads_draw_different_codes() {
    assert_ne!(
        format!("{:?}", draws(URL)),
        format!("{:?}", draws("http://192.168.1.21"))
    );
}

fn skeleton() -> Vec<Draw> {
    QrCard {
        payload: None,
        size: SIZE,
    }
    .draws(&Theme::default())
}

#[test]
fn the_skeleton_keeps_the_brackets_and_the_eyes_but_no_accent() {
    let theme = Theme::default();
    let drawn = skeleton();
    let strokes: Vec<_> = drawn
        .iter()
        .filter_map(|draw| {
            if let Draw::Path {
                paint: PathPaint::Stroke { color, .. },
                ..
            } = draw
            {
                Some(*color)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(strokes.len(), 4, "a bracket at each corner");
    assert!(
        strokes
            .iter()
            .all(|color| *color != theme.accent.primary_container),
        "greyed, not in the accent"
    );
    let rounded_corners = drawn
        .iter()
        .filter(
            |draw| matches!(draw, Draw::Circle { r, .. } if (r - EYE_RADIUS).abs() < f32::EPSILON),
        )
        .count();
    assert_eq!(rounded_corners, 3 * 4, "three eyes");
}

#[test]
fn the_skeleton_draws_no_modules() {
    let light = Fill::Solid(Theme::default().scheme.on_surface);
    assert!(
        !skeleton()
            .iter()
            .any(|draw| matches!(draw, Draw::Rect { fill, .. } if *fill == light))
    );
}

#[test]
fn a_web_address_code_lands_its_eyes_where_the_skeleton_drew_them() {
    let code = QrCode::encode_text("http://255.255.255.255", ECC).expect("BUG: an address encodes");
    assert_eq!(modules_per_side(&code), SKELETON_MODULES);
}

#[test]
fn modules_per_side_agree_with_the_encoder_from_short_to_long_payloads() {
    for length in [1, 40, 400, 2_000] {
        let code = QrCode::encode_text(&"a".repeat(length), ECC).expect("BUG: the payload encodes");
        assert_eq!(
            i32::from(modules_per_side(&code)),
            code.size(),
            "{length} characters"
        );
    }
}

fn host_draws() -> Vec<Draw> {
    HostQrCard {
        payload: URL,
        size: SIZE,
    }
    .draws(&Theme::default())
}

fn bracket_points(draws: &[Draw]) -> Vec<(f32, f32)> {
    let brackets: Vec<_> = draws
        .iter()
        .filter_map(|draw| {
            if let Draw::Path { points, .. } = draw {
                Some(points)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(brackets.len(), 4, "the card draws a bracket at each corner");
    brackets.into_iter().flatten().copied().collect()
}

/// The host's code: its top-left corner, its side and its quiet zone in modules.
fn host_code(draws: &[Draw]) -> (f32, f32, u8) {
    draws
        .iter()
        .find_map(|draw| {
            let Draw::Qr {
                x,
                y,
                size,
                style,
                text,
            } = draw
            else {
                return None;
            };
            assert_eq!(x, y, "the code is square in a square card");
            (text == URL).then_some((*x, *size, style.quiet_zone))
        })
        .expect("BUG: the host card hands its payload to the host to encode")
}

#[test]
fn the_host_code_keeps_the_standards_quiet_zone() {
    let (_, _, quiet_zone) = host_code(&host_draws());

    assert!(
        quiet_zone >= 4,
        "a quiet zone of {quiet_zone} modules is under the standard's four"
    );
}

#[test]
fn the_host_brackets_stay_clear_of_the_code() {
    let draws = host_draws();
    let (origin, side, quiet_zone) = host_code(&draws);
    let code = QrCode::encode_text(URL, ECC).expect("BUG: the payload encodes");
    let quiet_zone = f32::from(quiet_zone);
    let inset = side * quiet_zone / (f32::from(modules_per_side(&code)) + 2.0 * quiet_zone);
    let (start, end) = (origin + inset, origin + side - inset);
    let clear = |at: f32| at < start - BRACKET_WIDTH || at > end + BRACKET_WIDTH;

    for (x, y) in bracket_points(&draws) {
        assert!(
            clear(x) || clear(y),
            "the bracket at ({x}, {y}) runs into the modules at {start}..{end}"
        );
    }
}

#[test]
fn the_host_brackets_leave_a_stroke_of_room_at_the_cards_edge() {
    let clear = BRACKET_WIDTH - 0.01..=SIZE - BRACKET_WIDTH + 0.01;

    for (x, y) in bracket_points(&host_draws()) {
        assert!(
            clear.contains(&x) && clear.contains(&y),
            "the bracket at ({x}, {y}) comes within a stroke of the card's edge"
        );
    }
}
