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

use super::*;

/// Every combination, because a writer and a reader that disagree on one bit
/// do not merely lose that field: `has_color` and `has_size` govern
/// a variable-length tail, so a wrong bit desyncs the stream
/// and misreads every span after it.
#[test]
fn span_flags_round_trip_through_every_combination() {
    let weights = [None, Some(FontWeight::REGULAR), Some(FontWeight::BOLD)];
    let text_transforms = [
        None,
        Some(TextTransform::None),
        Some(TextTransform::FirstLetter),
        Some(TextTransform::Uppercase),
        Some(TextTransform::Lowercase),
    ];
    let styles = weights
        .into_iter()
        .flat_map(|weight| text_transforms.map(|text_transform| (weight, text_transform)));
    for (weight, text_transform) in styles {
        for bits in 0..(1_u8 << 5) {
            let flags = SpanFlags {
                weight,
                has_color: bits & 1 != 0,
                has_size: bits & 2 != 0,
                italic: bits & 4 != 0,
                underline: bits & 8 != 0,
                strikethrough: bits & 16 != 0,
                text_transform,
            };
            let (packed, extra) = flags.pack();
            assert_eq!(
                SpanFlags::unpack(packed, extra),
                flags,
                "packed as {packed:#06x}/{extra:#04x}"
            );
        }
    }
}

/// The round trip above cannot see a bit move, since both ends move together.
/// This is the layout as literal words — the one the writers shipped before
/// a span carried a size, plus the bit that version added so a relocated flag fails here.
#[test]
fn the_flag_words_keep_the_layout_shipped_widgets_wrote() {
    // weight 700 in bits 0–11; has_weight 12; has_color 13; italic 14; underline 15
    const EVERY_OLD_FLAG: u16 = 0x2BC | 0x1000 | 0x2000 | 0x4000 | 0x8000;
    // strikethrough bit 0 was the whole extra byte; has_size is bit 1
    const OLD_EXTRA: u8 = 0x01;
    const EXTRA_WITH_SIZE: u8 = OLD_EXTRA | 0x02;

    let every_bit = SpanFlags {
        weight: Some(FontWeight::BOLD),
        has_color: true,
        has_size: true,
        italic: true,
        underline: true,
        strikethrough: true,
        text_transform: None,
    };
    assert_eq!(every_bit.pack(), (EVERY_OLD_FLAG, EXTRA_WITH_SIZE));
    assert_eq!(
        SpanFlags::unpack(EVERY_OLD_FLAG, OLD_EXTRA),
        SpanFlags {
            has_size: false,
            ..every_bit
        },
        "a word from before spans carried a size must read as it always did"
    );

    // Every bit set hides a swap between two of them, so a word with
    // each set flag beside a clear one: has_color 13, underline 15.
    assert_eq!(
        SpanFlags::unpack(0x2000 | 0x8000, OLD_EXTRA),
        SpanFlags {
            weight: None,
            has_color: true,
            has_size: false,
            italic: false,
            underline: true,
            strikethrough: true,
            text_transform: None,
        }
    );
}

/// The bits by value: a widget that predates the field
/// writes zeros there, which must read as the paragraph's letter case.
#[test]
fn a_spans_letter_case_sits_in_bits_two_to_four_of_the_extra_byte() {
    let extra = |text_transform| {
        SpanFlags {
            text_transform,
            ..SpanFlags::default()
        }
        .pack()
        .1
    };
    assert_eq!(
        [
            extra(None),
            extra(Some(TextTransform::None)),
            extra(Some(TextTransform::FirstLetter)),
            extra(Some(TextTransform::Uppercase)),
            extra(Some(TextTransform::Lowercase)),
        ],
        [0, 1 << 2, 2 << 2, 3 << 2, 4 << 2]
    );
}

/// The weight shares its word with the flag bits, so a weight
/// wide enough to reach them would forge the ones above it.
#[test]
fn a_weight_cannot_reach_the_flag_bits() {
    let widest = SpanFlags {
        weight: Some(FontWeight(u16::MAX)),
        ..SpanFlags::default()
    };
    let (packed, extra) = widest.pack();
    let back = SpanFlags::unpack(packed, extra);

    assert_eq!(back.weight, Some(FontWeight(SpanFlags::WEIGHT_MASK)));
    assert!(!back.has_color, "a wide weight must not forge has_color");
    assert!(!back.italic && !back.underline, "nor the style bits");
    assert_eq!(extra, 0, "nor anything in the extra byte");
}

#[test]
fn arc_anchor_decodes_known_wire_values() {
    assert_eq!(ArcAnchor::try_from(0), Ok(ArcAnchor::Start));
    assert_eq!(ArcAnchor::try_from(1), Ok(ArcAnchor::Center));
    assert_eq!(ArcAnchor::try_from(2), Ok(ArcAnchor::End));
    assert_eq!(ArcAnchor::try_from(3), Err(InvalidArcAnchor(3)));
}

#[test]
fn arc_anchor_encodes_known_wire_values() {
    assert_eq!(u8::from(ArcAnchor::Start), 0);
    assert_eq!(u8::from(ArcAnchor::Center), 1);
    assert_eq!(u8::from(ArcAnchor::End), 2);
}

#[test]
fn arc_text_facing_decodes_known_wire_values() {
    assert_eq!(ArcTextFacing::try_from(0), Ok(ArcTextFacing::Outward));
    assert_eq!(ArcTextFacing::try_from(1), Ok(ArcTextFacing::Inward));
    assert_eq!(ArcTextFacing::try_from(2), Err(InvalidArcTextFacing(2)));
}

#[test]
fn arc_text_facing_encodes_known_wire_values() {
    assert_eq!(u8::from(ArcTextFacing::Outward), 0);
    assert_eq!(u8::from(ArcTextFacing::Inward), 1);
}

#[test]
fn props_data_round_trips() {
    let props = PropsData {
        padding: 1.0,
        margin: 2.0,
        gap: 3.0,
        background: GRAY_10,
        width: 4.0,
        height: 5.0,
        flex: 6.0,
        max_width: 7.0,
        max_height: 8.0,
        cross_align: CrossAlign::Center,
        justify_content: Justify::SpaceBetween,
        wrap: true,
        bg_np_id: BitmapId::from_wire(42),
        bg_np_left: 10,
        bg_np_top: 11,
        bg_np_right: 12,
        bg_np_bottom: 13,
        inset_top: 14.0,
        inset_right: 15.0,
        inset_bottom: 16.0,
        inset_left: 17.0,
        border_radius: 18.0,
        border_width: 19.0,
        border_color: GRAY_10,
    };
    let bytes = props.to_bytes();
    let back = PropsData::from_bytes(&bytes).expect("full-size buffer decodes");
    // Re-encoding the decoded props reproduces the bytes exactly.
    assert_eq!(back.to_bytes(), bytes);
    assert_eq!(back.bg_np_id, BitmapId::from_wire(42));
    assert_eq!(back.cross_align, CrossAlign::Center);
    assert!(back.wrap);
    assert_eq!(back.bg_np_bottom, 13);
    // Border floats round-trip exactly via the byte equality above;
    // spot-check only the color to avoid strict float comparison.
    assert_eq!(back.border_color, GRAY_10);
}

#[test]
fn props_data_from_bytes_rejects_truncated() {
    assert!(PropsData::from_bytes(&[0_u8; PropsData::SIZE - 1]).is_none());
}

fn decodes(props: PropsData) -> bool {
    PropsData::from_bytes(&props.to_bytes()).is_some()
}

#[test]
fn props_data_rejects_non_finite_or_negative_extents() {
    type Setter = fn(&mut PropsData, f32);
    let extents: [(&str, Setter); 9] = [
        ("padding", |p, v| p.padding = v),
        ("gap", |p, v| p.gap = v),
        ("width", |p, v| p.width = v),
        ("height", |p, v| p.height = v),
        ("flex", |p, v| p.flex = v),
        ("max_width", |p, v| p.max_width = v),
        ("max_height", |p, v| p.max_height = v),
        ("border_radius", |p, v| p.border_radius = v),
        ("border_width", |p, v| p.border_width = v),
    ];
    for (field, set) in extents {
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            let mut props = PropsData::default();
            set(&mut props, v);
            assert!(!decodes(props), "{field} accepted {v}");
        }
    }
}

#[test]
fn props_data_rejects_non_finite_margin() {
    for margin in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(
            !decodes(PropsData {
                margin,
                ..PropsData::default()
            }),
            "{margin}"
        );
    }
}

#[test]
fn props_data_decodes_defaults_and_keeps_nan_insets() {
    let back = PropsData::from_bytes(&PropsData::default().to_bytes())
        .expect("zero auto extents and NaN auto insets must decode");
    for inset in [
        back.inset_top,
        back.inset_right,
        back.inset_bottom,
        back.inset_left,
    ] {
        assert!(
            inset.is_nan(),
            "NaN inset is auto and must survive decoding"
        );
    }
}

#[test]
fn props_data_accepts_negative_zero_extent() {
    assert!(decodes(PropsData {
        gap: -0.0,
        ..PropsData::default()
    }));
}

#[test]
fn props_data_accepts_negative_margin() {
    assert!(decodes(PropsData {
        margin: -4.0,
        ..PropsData::default()
    }));
}

#[test]
fn text_style_rejects_non_finite_or_negative_outline_width() {
    for outline_width in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
        let s = TextStyle {
            outline_width,
            ..TextStyle::default()
        };
        assert!(
            TextStyle::from_bytes(&s.to_bytes()).is_none(),
            "{outline_width}"
        );
    }
}

#[test]
fn text_style_round_trips_default() {
    let s = TextStyle::default();
    let bytes = s.to_bytes();
    let back = TextStyle::from_bytes(&bytes).expect("full-size buffer decodes");
    assert_eq!(back.vertical_align, VerticalAlign::Top);
    assert_eq!(back.align, TextAlign::Left);
    assert_eq!(back.family, FontFamily::Sans);
}

#[test]
fn text_style_round_trips_every_family() {
    for variant in [FontFamily::Sans, FontFamily::DeckSans] {
        let s = TextStyle {
            family: variant,
            ..TextStyle::default()
        };
        let bytes = s.to_bytes();
        let back = TextStyle::from_bytes(&bytes).expect("full-size buffer decodes");
        assert_eq!(back.family, variant);
    }
}

#[test]
fn text_style_round_trips_every_letter_case_beside_the_other_flags2_fields() {
    for text_transform in [
        TextTransform::None,
        TextTransform::FirstLetter,
        TextTransform::Uppercase,
        TextTransform::Lowercase,
    ] {
        let s = TextStyle {
            text_transform,
            family: FontFamily::DeckSans,
            vertical_align: VerticalAlign::Baseline,
            ..TextStyle::default()
        };
        let back = TextStyle::from_bytes(&s.to_bytes()).expect("full-size buffer decodes");
        assert_eq!(
            (back.text_transform, back.family, back.vertical_align),
            (
                text_transform,
                FontFamily::DeckSans,
                VerticalAlign::Baseline
            )
        );
    }
}

/// A widget that predates the field writes zeros in bits 4–5 of `flags2`, which read as none.
#[test]
fn a_text_styles_letter_case_sits_in_bits_four_and_five_of_flags2() {
    let flags2 = |text_transform| {
        let bytes = TextStyle {
            text_transform,
            ..TextStyle::default()
        }
        .to_bytes();
        let at = TextStyle::SIZE - 4;
        u32::from_le_bytes(
            bytes[at..]
                .try_into()
                .expect("BUG: flags2 is the last four bytes"),
        )
    };
    assert_eq!(
        [
            flags2(TextTransform::None),
            flags2(TextTransform::FirstLetter),
            flags2(TextTransform::Uppercase),
            flags2(TextTransform::Lowercase),
        ],
        [0, 1 << 4, 2 << 4, 3 << 4]
    );
}

#[test]
fn text_style_family_independent_of_vertical_align() {
    let s = TextStyle {
        family: FontFamily::DeckSans,
        vertical_align: VerticalAlign::Baseline,
        ..TextStyle::default()
    };
    let back = TextStyle::from_bytes(&s.to_bytes()).expect("full-size buffer decodes");
    assert_eq!(back.family, FontFamily::DeckSans);
    assert_eq!(back.vertical_align, VerticalAlign::Baseline);
}

#[test]
fn text_style_round_trips_every_vertical_align() {
    for variant in [
        VerticalAlign::Top,
        VerticalAlign::Center,
        VerticalAlign::Bottom,
        VerticalAlign::Baseline,
    ] {
        let s = TextStyle {
            vertical_align: variant,
            ..TextStyle::default()
        };
        let bytes = s.to_bytes();
        let back = TextStyle::from_bytes(&bytes).expect("full-size buffer decodes");
        assert_eq!(back.vertical_align, variant);
    }
}

#[test]
fn auto_fit_round_trips_every_variant() {
    for variant in [AutoFit::Shrink, AutoFit::Grow, AutoFit::ShrinkAndGrow] {
        assert_eq!(AutoFit::from_u8(variant as u8), variant);
    }
}

#[test]
fn auto_fit_unknown_byte_falls_back_to_shrink() {
    assert_eq!(AutoFit::from_u8(255), AutoFit::Shrink);
    assert_eq!(AutoFit::default(), AutoFit::Shrink);
}

#[test]
fn text_style_vertical_align_independent_of_other_fields() {
    let s = TextStyle {
        size: 32,
        weight: FontWeight::BOLD,
        italic: true,
        underline: true,
        strikethrough: true,
        line_height: 1.6,
        align: TextAlign::Right,
        text_overflow: TextOverflow::Ellipsis,
        vertical_align: VerticalAlign::Baseline,
        ..TextStyle::default()
    };
    let back = TextStyle::from_bytes(&s.to_bytes()).expect("full-size buffer decodes");
    assert_eq!(back.size, 32);
    assert_eq!(back.weight, FontWeight::BOLD);
    assert!(back.italic);
    assert!(back.underline);
    assert!(back.strikethrough);
    assert!((back.line_height - 1.6).abs() < 0.01);
    assert_eq!(back.align, TextAlign::Right);
    assert_eq!(back.text_overflow, TextOverflow::Ellipsis);
    assert_eq!(back.vertical_align, VerticalAlign::Baseline);
}

#[test]
fn every_overflow_mode_survives_the_wire() {
    for mode in [
        TextOverflow::Wrap,
        TextOverflow::Clip,
        TextOverflow::Ellipsis,
        TextOverflow::Balance,
    ] {
        let style = TextStyle {
            text_overflow: mode,
            align: TextAlign::Center,
            ..TextStyle::default()
        };
        let back = TextStyle::from_bytes(&style.to_bytes()).expect("full-size buffer decodes");
        assert_eq!(back.text_overflow, mode);
        assert_eq!(
            back.align,
            TextAlign::Center,
            "{mode:?} spilled into the align bits"
        );
    }
}
