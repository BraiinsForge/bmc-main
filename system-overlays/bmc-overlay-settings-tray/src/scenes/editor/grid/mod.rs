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

//! Where a scene's widgets can go on the slot grid: placing a picked widget,
//! resizing and moving the tapped one, and what stands in the way.

use bmc_system_overlay::{InstalledWidget, ListedWidget, SlotGrid, WidgetSize};

/// One slot of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub row: u8,
    pub col: u8,
}

/// A block of slots: its size and top-left slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub size: WidgetSize,
    pub row: u8,
    pub col: u8,
}

impl Spot {
    #[must_use]
    pub fn of(widget: &ListedWidget) -> Self {
        Self {
            size: widget.size,
            row: widget.row,
            col: widget.col,
        }
    }

    fn overlaps(self, other: Self, grid: SlotGrid) -> bool {
        let (columns, rows) = self.size.span(grid);
        let (other_columns, other_rows) = other.size.span(grid);
        self.col < other.col + other_columns
            && other.col < self.col + columns
            && self.row < other.row + other_rows
            && other.row < self.row + rows
    }

    fn on_grid(self, grid: SlotGrid) -> bool {
        let (columns, rows) = self.size.span(grid);
        self.col + columns <= grid.columns && self.row + rows <= grid.rows
    }

    fn distance(self, row: u8, col: u8) -> usize {
        usize::from(self.row.abs_diff(row)) + usize::from(self.col.abs_diff(col))
    }
}

/// Where the arrows move the tapped widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Left,
    Right,
    Down,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Up, Self::Left, Self::Right, Self::Down];

    /// `spot` one slot this way, where that is still on `grid`.
    fn step(self, spot: Spot, grid: SlotGrid) -> Option<Spot> {
        let (row, col) = match self {
            Self::Up => (spot.row.checked_sub(1)?, spot.col),
            Self::Down => (spot.row + 1, spot.col),
            Self::Left => (spot.row, spot.col.checked_sub(1)?),
            Self::Right => (spot.row, spot.col + 1),
        };
        Some(Spot { row, col, ..spot }).filter(|spot| spot.on_grid(grid))
    }
}

/// What a resize or a move of the tapped widget comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    To(Spot),
    /// The widgets in the way; the moved widget itself at the grid's edge.
    Blocked(Vec<String>),
}

/// A scene's widgets on the grid they are laid out on.
#[derive(Debug, Clone, Copy)]
pub struct Layout<'a> {
    pub grid: SlotGrid,
    pub widgets: &'a [ListedWidget],
}

impl Layout<'_> {
    /// Where `spot` takes on the drawn grid: its slots across and down.
    #[must_use]
    pub fn span(self, spot: Spot) -> (u8, u8) {
        spot.size.span(self.grid)
    }

    /// Whether `spot` lies on the grid clear of every widget but `except`.
    fn spot_free(self, spot: Spot, except: Option<&str>) -> bool {
        spot.on_grid(self.grid) && self.blockers(spot, except).is_empty()
    }

    /// The widgets but `except` that `spot` overlaps.
    fn blockers(self, spot: Spot, except: Option<&str>) -> Vec<String> {
        self.widgets
            .iter()
            .filter(|widget| {
                Some(widget.id.as_str()) != except && Spot::of(widget).overlaps(spot, self.grid)
            })
            .map(|widget| widget.id.clone())
            .collect()
    }

    /// Where a widget of `size` goes to cover the slot at `row` and `col`: anchored there,
    /// else shifted left, then up, as far as it takes to fit; `None` where nothing covering it fits.
    #[must_use]
    pub fn spot_at(self, size: WidgetSize, row: u8, col: u8, except: Option<&str>) -> Option<Spot> {
        let (columns, rows) = size.span(self.grid);
        (0..rows)
            .flat_map(|up| (0..columns).map(move |left| (up, left)))
            .filter_map(|(up, left)| {
                Some(Spot {
                    size,
                    row: row.checked_sub(up)?,
                    col: col.checked_sub(left)?,
                })
            })
            .find(|&spot| self.spot_free(spot, except))
    }

    /// Where `widget` picked into the free slot `cell` goes: its smallest size that fits there.
    #[must_use]
    pub fn placement(self, widget: &InstalledWidget, cell: Cell) -> Option<Spot> {
        WidgetSize::ALL
            .into_iter()
            .filter(|size| widget.sizes.contains(size))
            .find_map(|size| self.spot_at(size, cell.row, cell.col, None))
    }

    /// The picker's widgets, each with where it would go,
    /// `None` where it fits nowhere covering `cell`.
    #[must_use]
    pub fn choices(
        self,
        installed: &[InstalledWidget],
        cell: Cell,
    ) -> Vec<(&InstalledWidget, Option<Spot>)> {
        installed
            .iter()
            .map(|widget| (widget, self.placement(widget, cell)))
            .collect()
    }

    /// `widget` resized to `size`: the free spot of that size overlapping where it is now
    /// that lies nearest its top-left slot.
    #[must_use]
    pub fn resize(self, widget: &ListedWidget, size: WidgetSize) -> Step {
        let now = Spot::of(widget);
        let nearest = self
            .cells()
            .map(|Cell { row, col }| Spot { size, row, col })
            .filter(|&spot| spot.overlaps(now, self.grid) && self.spot_free(spot, Some(&widget.id)))
            .min_by_key(|spot| spot.distance(widget.row, widget.col));
        if let Some(spot) = nearest {
            return Step::To(spot);
        }
        let (columns, rows) = size.span(self.grid);
        let tried = Spot {
            size,
            row: widget.row.min(self.grid.rows.saturating_sub(rows)),
            col: widget.col.min(self.grid.columns.saturating_sub(columns)),
        };
        blocked(self.blockers(tried, Some(&widget.id)), widget)
    }

    /// `widget` moved one slot `direction`, at the same size.
    #[must_use]
    pub fn move_step(self, widget: &ListedWidget, direction: Direction) -> Step {
        let Some(spot) = direction.step(Spot::of(widget), self.grid) else {
            return blocked(Vec::new(), widget);
        };
        let in_the_way = self.blockers(spot, Some(&widget.id));
        if in_the_way.is_empty() {
            Step::To(spot)
        } else {
            blocked(in_the_way, widget)
        }
    }

    /// The slots no widget covers, row by row.
    #[must_use]
    pub fn free_cells(self) -> Vec<Cell> {
        self.cells()
            .filter(|&Cell { row, col }| {
                let spot = Spot {
                    size: WidgetSize::Small,
                    row,
                    col,
                };
                self.spot_free(spot, None)
            })
            .collect()
    }

    fn cells(self) -> impl Iterator<Item = Cell> {
        let SlotGrid { columns, rows } = self.grid;
        (0..rows).flat_map(move |row| (0..columns).map(move |col| Cell { row, col }))
    }
}

/// Refused for `in_the_way`, or for `widget` itself where nothing in particular is.
fn blocked(in_the_way: Vec<String>, widget: &ListedWidget) -> Step {
    if in_the_way.is_empty() {
        Step::Blocked(vec![widget.id.clone()])
    } else {
        Step::Blocked(in_the_way)
    }
}

#[cfg(test)]
pub(crate) mod tests;
