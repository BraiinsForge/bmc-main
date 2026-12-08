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

//! Staging a system overlay: what it is read against, the touches it hit-tests,
//! and the caches each of its cards keeps.

use bmc_render::interaction::TouchEvent as Pointer;
use bmc_render::renderer::Renderer;
use bmc_render::ui::Color;
use bmc_system_overlay::TouchEvent;
use gallery::eframe::egui;

/// What a transparent overlay (the chip, the tray's empty band)
/// is read against: the stage's own backdrop, or a flat fill
/// standing in for a widget beneath.
pub fn draw_backdrop(r: &mut dyn Renderer, w: f32, h: f32, flat: bool) {
    if flat {
        r.fill_rect(0.0, 0.0, w, h, Color::from_rgba(32, 32, 32, 255));
    }
}

/// A stage pointer event as the touch the overlay hit-tests; a wheel is no touch.
#[must_use]
pub fn overlay_touch(event: Pointer) -> Option<TouchEvent> {
    Some(match event {
        Pointer::Down { x, y } => TouchEvent::Down {
            id: 0,
            x: f64::from(x),
            y: f64::from(y),
        },
        Pointer::Move { x, y } => TouchEvent::Motion {
            id: 0,
            x: f64::from(x),
            y: f64::from(y),
        },
        Pointer::Up => TouchEvent::Up { id: 0 },
        Pointer::Cancel => TouchEvent::Cancel,
        Pointer::Scroll { .. } => return None,
    })
}

/// What `matrix_with` measures its columns from: one entry per cell,
/// every card in a section being staged at the same size.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "an overlay surface is a few hundred pixels across"
)]
pub fn matrix_sizes(size: (u32, u32), count: usize) -> Vec<egui::Vec2> {
    vec![egui::vec2(size.0 as f32, size.1 as f32); count]
}

/// One retained state per stage: every card is drawn each frame and holds its own caches,
/// so a shared state would make each draw continue the previous card's animation.
/// Pages staging the same catalogue once per product share a set — only one draws at a time.
#[macro_export]
macro_rules! render_states {
    ($ty:ty; $($state:ident),+ $(,)?) => {
        ::std::thread_local! {
            $(static $state: ::std::cell::RefCell<$ty> =
                ::std::cell::RefCell::new(<$ty>::new(::std::time::Instant::now()));)+
        }
    };
}
