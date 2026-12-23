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

//! Colours by role, named as Material 3 names them. Only colours are themeable:
//! shapes, spacing and type are constants that layouts depend on.
//!
//! [`Theme`] arrives resolved: whoever draws a screen picks the user's preset
//! and the current scheme once and hands the plain values down;
//! components never look a preset up.

#[cfg(test)]
mod tests;

use bmc_ui::Color;
use palette::{Mix, Srgb};

const STATE_LAYER_OPACITY: f32 = 0.16;

/// How much of a disabled element's colour shows over the surface.
pub(crate) const DISABLED_STRENGTH: f32 = 0.4;

/// How much of the accent's fill the selection tint shows over the surface.
const SELECTION_TINT_STRENGTH: f32 = 0.3;

/// The scheme's roles, which a light scheme would replace without touching the components.
/// The design language's role table says what each one paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scheme {
    /// The screen.
    pub surface: Color,
    /// One step above the surface.
    pub surface_container_low: Color,
    /// Two steps above the surface.
    pub surface_container: Color,
    /// Three steps above the surface, where a control rests.
    pub surface_container_highest: Color,
    /// The strong line and the dimmest text that must still read on any step.
    pub outline: Color,
    /// The faint line, and a disabled glyph.
    pub outline_variant: Color,
    /// Text and icons.
    pub on_surface: Color,
    /// Secondary text and icons.
    pub on_surface_variant: Color,
    /// A ringing alarm. Our own role, since M3's `error` means a failure. Never the accent.
    pub alarm: Color,
    /// What stands in the way of a refused action, as Material 3's `error`.
    pub error: Color,
    /// Laid over the page under a dialog. Black at 60 % leaves the page at 40 % of its brightness:
    /// M3's 32 % scrim barely shows on the near-black surface.
    pub scrim: Color,
}

impl Scheme {
    pub const DARK: Self = Self {
        surface: Color::from_hex(0x0D0D0D),
        surface_container_low: Color::from_hex(0x1E1E1E),
        surface_container: Color::from_hex(0x262626),
        surface_container_highest: Color::from_hex(0x3D3D3D),
        outline: Color::from_hex(0x8A8A8A),
        outline_variant: Color::from_hex(0x5A5A5A),
        on_surface: Color::from_hex(0xF8F4F2),
        on_surface_variant: Color::from_hex(0xC8C8C8),
        alarm: Color::from_hex(0xEB6307),
        error: Color::from_hex(0xFF5C5C),
        scrim: Color::from_rgba(0, 0, 0, 153),
    };

    /// The press ripple: `on_surface`, faint, so it darkens by itself on a light scheme.
    #[must_use]
    pub const fn state_layer(&self) -> Color {
        self.on_surface.with_alpha(STATE_LAYER_OPACITY)
    }

    /// `color` as a disabled element shows it.
    #[must_use]
    pub fn disabled(&self, color: Color) -> Color {
        self.faded(color, DISABLED_STRENGTH)
    }

    /// `color` at `strength`, from 0 (the surface) to 1 (itself), blended opaque over the surface:
    /// a body's shapes overlap, and translucent ones would show the seams.
    /// It takes an opaque `color`: its alpha is ignored.
    #[must_use]
    pub fn faded(&self, color: Color, strength: f32) -> Color {
        Self::faded_over(self.surface, color, strength)
    }

    /// [`Self::faded`] over `backdrop` rather than the surface,
    /// for what lies on a fill of its own, such as a tile or a dialog's panel.
    #[must_use]
    pub fn faded_over(backdrop: Color, color: Color, strength: f32) -> Color {
        // Mixed in gamma-encoded sRGB, as the screen composites a translucent layer.
        let mixed: Srgb<u8> = srgb(backdrop).mix(srgb(color), strength).into_format();
        Color::from_rgb(mixed.red, mixed.green, mixed.blue)
    }
}

/// The user's accent in Material 3's dark-scheme roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
    /// The accent's light tone, for icons and text on grey.
    pub primary: Color,
    /// The accent as a fill.
    pub primary_container: Color,
    /// Anything drawn on `primary_container`.
    pub on_primary_container: Color,
}

impl Accent {
    /// Material 3's navigation indicator behind a selected item: the fill, faint over the surface.
    #[must_use]
    pub fn selection_tint(&self, scheme: &Scheme) -> Color {
        scheme.faded(self.primary_container, SELECTION_TINT_STRENGTH)
    }
}

/// An accent a user can pick, stored in their settings by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccentPreset {
    pub id: &'static str,
    pub dark: Accent,
    /// `None` until a light scheme is designed.
    pub light: Option<Accent>,
}

impl AccentPreset {
    pub const DELICATE_WHITE: Self = Self {
        id: "delicate-white",
        dark: Accent {
            // Light enough to serve as its own light tone.
            primary: Color::from_hex(0xD3B997),
            primary_container: Color::from_hex(0xD3B997),
            // Forge Gray 100.
            on_primary_container: Color::from_hex(0x1B1511),
        },
        light: None,
    };

    /// The curated list users pick from.
    pub const ALL: &[Self] = &[Self::DELICATE_WHITE];

    /// The preset stored as `id`, or Delicate White for an id this build does not know,
    /// such as one a newer BMC application wrote.
    #[must_use]
    pub fn find(id: &str) -> &'static Self {
        Self::find_in(Self::ALL, id)
    }

    fn find_in(presets: &'static [Self], id: &str) -> &'static Self {
        presets
            .iter()
            .find(|preset| preset.id == id)
            .unwrap_or(&Self::DELICATE_WHITE)
    }
}

/// Which of a preset's schemes a theme takes.
/// Not the night filter, which the compositor lays over whatever the screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    /// Material 3's dark scheme, the only one designed so far.
    #[default]
    Dark,
}

/// Everything a component's colours come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub scheme: Scheme,
    pub accent: Accent,
}

impl Theme {
    /// Creates the `Theme` `preset` gives in `appearance`.
    #[must_use]
    pub const fn from_preset(preset: &AccentPreset, appearance: Appearance) -> Self {
        match appearance {
            Appearance::Dark => Self {
                scheme: Scheme::DARK,
                accent: preset.dark,
            },
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::from_preset(&AccentPreset::DELICATE_WHITE, Appearance::Dark)
    }
}

/// `color` as palette's sRGB, its alpha dropped.
pub(crate) fn srgb(color: Color) -> Srgb<f32> {
    Srgb::new(color.red(), color.green(), color.blue()).into_format()
}
