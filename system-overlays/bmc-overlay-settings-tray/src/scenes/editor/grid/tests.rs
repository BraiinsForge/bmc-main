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

use bmc_system_overlay::{InstalledWidget, ListedWidget, SlotGrid, WidgetSize};

use super::{Cell, Direction, Layout, Spot, Step};

/// The Deck's grid.
pub(crate) const DECK: SlotGrid = SlotGrid {
    columns: 4,
    rows: 2,
};

fn on_deck(widgets: &[ListedWidget]) -> Layout<'_> {
    Layout {
        grid: DECK,
        widgets,
    }
}

pub(crate) fn placed(id: &str, size: WidgetSize, row: u8, col: u8) -> ListedWidget {
    ListedWidget {
        id: id.to_owned(),
        widget_type: "clock".to_owned(),
        name: "Clock".to_owned(),
        size,
        row,
        col,
    }
}

pub(crate) fn installed(id: &str, sizes: &[WidgetSize]) -> InstalledWidget {
    InstalledWidget {
        id: id.to_owned(),
        name: id.to_owned(),
        sizes: sizes.to_vec(),
    }
}

fn spot(size: WidgetSize, row: u8, col: u8) -> Spot {
    Spot { size, row, col }
}

#[test]
fn a_widget_grown_at_the_right_edge_shifts_left_to_fit() {
    let spot = on_deck(&[]).spot_at(WidgetSize::Large, 0, 3, None);

    assert_eq!(spot, Some(self::spot(WidgetSize::Large, 0, 2)));
}

#[test]
fn a_widget_grown_on_the_bottom_row_shifts_up_to_fit() {
    let spot = on_deck(&[]).spot_at(WidgetSize::Large, 1, 0, None);

    assert_eq!(spot, Some(self::spot(WidgetSize::Large, 0, 0)));
}

#[test]
fn a_picked_widget_takes_its_smallest_size() {
    let clock = installed("clock", &[WidgetSize::Large, WidgetSize::Medium]);

    let spot = on_deck(&[]).placement(&clock, Cell { row: 1, col: 3 });

    assert_eq!(spot, Some(self::spot(WidgetSize::Medium, 1, 2)));
}

#[test]
fn a_widget_that_only_fills_the_screen_does_so_from_any_slot() {
    let fleet = installed("fleet", &[WidgetSize::Full]);

    let spot = on_deck(&[]).placement(&fleet, Cell { row: 1, col: 3 });

    assert_eq!(spot, Some(self::spot(WidgetSize::Full, 0, 0)));
}

#[test]
fn a_widget_too_wide_for_the_slot_has_no_place() {
    let widgets = [placed("a", WidgetSize::Small, 0, 1)];
    let calendar = installed("calendar", &[WidgetSize::Medium, WidgetSize::Large]);

    let spot = on_deck(&widgets).placement(&calendar, Cell { row: 0, col: 0 });

    assert_eq!(
        spot, None,
        "nothing two slots wide covers the slot beside a"
    );
}

#[test]
fn the_picker_greys_a_widget_that_fits_nowhere_on_the_slot() {
    let widgets = [placed("a", WidgetSize::Small, 0, 1)];
    let offered = [
        installed("clock", &[WidgetSize::Small]),
        installed("calendar", &[WidgetSize::Medium]),
        installed("fleet", &[WidgetSize::Full]),
    ];

    let fits: Vec<bool> = on_deck(&widgets)
        .choices(&offered, Cell { row: 0, col: 0 })
        .into_iter()
        .map(|(_, spot)| spot.is_some())
        .collect();

    assert_eq!(fits, [true, false, false]);
}

#[test]
fn a_resize_takes_the_nearest_free_spot_over_the_widget() {
    let widgets = [
        placed("w", WidgetSize::Small, 1, 1),
        placed("a", WidgetSize::Small, 0, 0),
    ];

    let step = on_deck(&widgets).resize(&widgets[0], WidgetSize::Large);

    assert_eq!(step, Step::To(spot(WidgetSize::Large, 0, 1)));
}

#[test]
fn a_shrunk_widget_stays_at_its_top_left() {
    let widgets = [placed("w", WidgetSize::Large, 0, 2)];

    let step = on_deck(&widgets).resize(&widgets[0], WidgetSize::Small);

    assert_eq!(step, Step::To(spot(WidgetSize::Small, 0, 2)));
}

#[test]
fn a_resize_with_no_room_blinks_what_is_in_the_way() {
    let widgets = [
        placed("w", WidgetSize::Small, 0, 0),
        placed("a", WidgetSize::Small, 0, 1),
        placed("b", WidgetSize::Small, 1, 0),
    ];

    let step = on_deck(&widgets).resize(&widgets[0], WidgetSize::Large);

    assert_eq!(step, Step::Blocked(vec!["a".to_owned(), "b".to_owned()]));
}

#[test]
fn an_arrow_moves_the_widget_a_slot() {
    let widgets = [placed("w", WidgetSize::Medium, 0, 0)];

    let step = on_deck(&widgets).move_step(&widgets[0], Direction::Right);

    assert_eq!(step, Step::To(spot(WidgetSize::Medium, 0, 1)));
}

#[test]
fn a_move_onto_a_widget_blinks_that_widget() {
    let widgets = [
        placed("w", WidgetSize::Small, 0, 0),
        placed("a", WidgetSize::Small, 1, 0),
    ];

    let step = on_deck(&widgets).move_step(&widgets[0], Direction::Down);

    assert_eq!(step, Step::Blocked(vec!["a".to_owned()]));
}

#[test]
fn a_move_past_the_edge_blinks_the_widget_itself() {
    let widgets = [placed("w", WidgetSize::Medium, 0, 2)];

    let step = on_deck(&widgets).move_step(&widgets[0], Direction::Right);

    assert_eq!(step, Step::Blocked(vec!["w".to_owned()]));
}

#[test]
fn a_full_screen_widget_spans_the_grid_it_is_on() {
    let wide = SlotGrid {
        columns: 6,
        rows: 3,
    };
    let fleet = installed("fleet", &[WidgetSize::Full]);
    let layout = Layout {
        grid: wide,
        widgets: &[],
    };

    let spot = layout
        .placement(&fleet, Cell { row: 2, col: 5 })
        .expect("BUG: a full screen widget fits an empty grid");

    assert_eq!(layout.span(spot), (6, 3));
}

#[test]
fn a_move_stops_at_the_edge_of_the_grid_it_is_on() {
    let narrow = SlotGrid {
        columns: 2,
        rows: 2,
    };
    let widgets = [placed("w", WidgetSize::Small, 0, 1)];
    let layout = Layout {
        grid: narrow,
        widgets: &widgets,
    };

    let step = layout.move_step(&widgets[0], Direction::Right);

    assert_eq!(step, Step::Blocked(vec!["w".to_owned()]));
}
