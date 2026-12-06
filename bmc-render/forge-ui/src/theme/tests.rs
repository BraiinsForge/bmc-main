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

use std::collections::HashSet;

use bmc_ui::Color;

use super::{Accent, AccentPreset, Scheme};
use crate::contrast::wcag_ratio;

/// WCAG's AA level for text, as an on tile sets its 20 px caption on the fill;
/// it is also AAA for the tile's 24 px bold title and state word.
const MIN_RATIO_ON_FILL: f32 = 4.5;
/// WCAG's AA level for text: the light tone's text and icons.
const MIN_RATIO_LIGHT_TONE: f32 = 4.5;

fn assert_legible(what: &str, foreground: Color, background: Color, min_ratio: f32) {
    let ratio = wcag_ratio(foreground, background);
    assert!(
        ratio >= min_ratio,
        "{what}: WCAG {ratio:.2}:1 is under {min_ratio}:1"
    );
}

// TODO(BDK-530): check under the night filter too, once it and the night palette exist;
// Gray 100 on Delicate White keeps about 6:1 under a 2800 K filter.
fn assert_accent_legible(id: &str, accent: Accent, scheme: &Scheme) {
    assert_legible(
        &format!("{id}: text on the fill"),
        accent.on_primary_container,
        accent.primary_container,
        MIN_RATIO_ON_FILL,
    );
    let backgrounds = [
        ("surface", scheme.surface),
        (
            "surface_container_highest",
            scheme.surface_container_highest,
        ),
        ("the selection tint", accent.selection_tint(scheme)),
    ];
    for (name, background) in backgrounds {
        assert_legible(
            &format!("{id}: the light tone on {name}"),
            accent.primary,
            background,
            MIN_RATIO_LIGHT_TONE,
        );
    }
}

#[test]
fn every_preset_keeps_its_accent_legible() {
    for preset in AccentPreset::ALL {
        assert_accent_legible(preset.id, preset.dark, &Scheme::DARK);
        assert!(
            preset.light.is_none(),
            "{}: a light accent needs a light scheme to be checked against",
            preset.id
        );
    }
}

#[test]
fn the_selection_tint_is_the_fill_at_thirty_percent_over_the_surface() {
    let accent = AccentPreset::DELICATE_WHITE.dark;
    assert_eq!(
        accent.selection_tint(&Scheme::DARK),
        Color::from_hex(0x484136)
    );
}

#[test]
fn preset_ids_are_unique() {
    let mut seen = HashSet::new();
    for preset in AccentPreset::ALL {
        assert!(seen.insert(preset.id), "{} is listed twice", preset.id);
    }
}

/// A second preset, so a lookup that ignores its id cannot pass as one that finds it.
const VIOLET: AccentPreset = AccentPreset {
    id: "violet-60",
    dark: Accent {
        primary: Color::from_hex(0xD0BCFF),
        primary_container: Color::from_hex(0x4F378B),
        on_primary_container: Color::from_hex(0xF8F4F2),
    },
    light: None,
};
const TWO_PRESETS: &[AccentPreset] = &[AccentPreset::DELICATE_WHITE, VIOLET];

#[test]
fn an_unknown_preset_id_falls_back_to_delicate_white() {
    assert_eq!(
        AccentPreset::find_in(TWO_PRESETS, "teal-50"),
        &AccentPreset::DELICATE_WHITE
    );
}

#[test]
fn a_known_preset_id_finds_its_preset() {
    assert_eq!(AccentPreset::find_in(TWO_PRESETS, "violet-60"), &VIOLET);
}

#[test]
fn a_disabled_colour_is_forty_percent_of_the_way_from_the_surface() {
    let scheme = Scheme::DARK;
    // From #0D0D0D towards #F8F4F2: 13 + (248 - 13) × 0.4 = 107, and so on.
    assert_eq!(
        scheme.disabled(scheme.on_surface),
        Color::from_hex(0x6B6969)
    );
}

#[test]
fn fading_over_a_backdrop_blends_from_that_backdrop_not_the_surface() {
    // From #BC4500 towards #F8F4F2 at 0.5: 188 + (248 - 188) × 0.5 = 218, and so on.
    assert_eq!(
        Scheme::faded_over(Color::from_hex(0xBC4500), Scheme::DARK.on_surface, 0.5),
        Color::from_hex(0xDA9D79)
    );
}

#[test]
fn a_disabled_colour_is_opaque_whatever_it_blends() {
    let scheme = Scheme::DARK;
    assert_eq!(scheme.disabled(scheme.state_layer()).alpha(), 0xFF);
}
