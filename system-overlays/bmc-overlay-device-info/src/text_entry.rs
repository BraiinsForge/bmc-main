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

//! The full-screen keyboard a network's name or password is typed on.

use std::time::Instant;

use bmc_intl::{Intl, format_message};
use bmc_render::renderer::Renderer;
use bmc_render_keyboard::layout::QWERTY_US;
use bmc_render_keyboard::sound::SilentSink;
use bmc_render_keyboard::{
    ConfirmRule, KeyboardIcons, KeyboardInput, KeyboardResult, KeyboardState, KeyboardTheme,
    KeyboardTree,
};
use bmc_system_overlay::{FrameKind, OverlayFrame, RenderOutcome, TreeUi, WifiNetworkId};

use crate::DeviceInfoRenderState;

pub struct TextEntry {
    typing: Typing,
    keyboard: KeyboardState,
    icons: Option<KeyboardIcons>,
}

/// What the keyboard is typing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typing {
    /// A scanned network's password, which joins it.
    Password {
        network: WifiNetworkId,
        ssid: String,
    },
    /// The form's name, which goes back to the form.
    ManualName,
    /// The form's password, for the name `ssid` it holds so far.
    ManualPassword { ssid: String },
}

/// What a frame of the keyboard came to.
pub enum TextFrame {
    /// Still typing.
    Drawn(RenderOutcome),
    Confirmed(String),
    Cancelled,
}

/// Without the text, which may be a password no log may carry.
impl std::fmt::Debug for TextEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextEntry")
            .field("typing", &self.typing)
            .finish_non_exhaustive()
    }
}

/// Without the text, which may be a password no log may carry.
impl std::fmt::Debug for TextFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Drawn(outcome) => f.debug_tuple("Drawn").field(outcome).finish(),
            Self::Confirmed(_) => f.write_str("Confirmed(..)"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// Act on the frame's touches and draw it,
/// unless they confirmed or cancelled.
pub fn render_text_entry(
    r: &mut dyn Renderer,
    size: (u32, u32),
    state: &mut DeviceInfoRenderState,
    entry: &mut TextEntry,
    intl: &Intl,
    frame: OverlayFrame,
) -> TextFrame {
    let tree = &mut state.tree;
    match entry.take_input(tree, r, size, intl, frame.now) {
        Taken::Editing(pending) => {
            TextFrame::Drawn(entry.render(pending, tree, r, size, intl, frame))
        }
        Taken::Confirmed(text) => TextFrame::Confirmed(text),
        Taken::Cancelled => TextFrame::Cancelled,
    }
}

/// What a frame's touches did to the keyboard.
enum Taken {
    Editing(Pending),
    Confirmed(String),
    Cancelled,
}

/// A frame's touches, acted on.
struct Pending {
    /// The key a finger is on.
    held: Option<String>,
    redraw: bool,
    next_change_in_ms: u32,
}

impl TextEntry {
    /// `text` is what the field opens with.
    #[must_use]
    pub fn new(typing: Typing, text: &str) -> Self {
        let mut keyboard = match typing {
            Typing::Password { .. } | Typing::ManualPassword { .. } => {
                KeyboardState::for_password(text, "", "")
            }
            Typing::ManualName => KeyboardState::for_text(text, "", ""),
        };
        // The form takes an empty password back, and its Connect waits for one.
        if matches!(typing, Typing::Password { .. }) {
            keyboard.confirm_rule = ConfirmRule::NeedsText;
        }
        Self {
            typing,
            keyboard,
            icons: None,
        }
    }

    pub(crate) fn typing(&self) -> &Typing {
        &self.typing
    }

    /// Worded every frame, so a language
    /// change reaches an open keyboard.
    fn word(&mut self, intl: &Intl) {
        let password_for = |ssid: &str| {
            format_message!(
                intl,
                default_message: "Password for {network}",
                description: "Device-info Wi-Fi setup, the title over the on-screen keyboard a secured network's password is typed on; network is the network's name",
                values: { network: ssid },
            )
        };
        let password = format_message!(
            intl,
            default_message: "Password",
            description: "Device-info Wi-Fi setup, the placeholder in the empty field the network's password is typed into",
        );
        let back = format_message!(
            intl,
            default_message: "Back",
            description: "Device-info Wi-Fi setup, the on-screen keyboard's button that closes it unchanged and returns to the form of a network typed in by hand; keep it short",
        );
        let done = format_message!(
            intl,
            default_message: "Done",
            description: "Device-info Wi-Fi setup, the on-screen keyboard's confirm key: keep what was typed and return to the form of a network typed in by hand; keep it short",
        );
        let (title, placeholder, confirm, cancel) = match &self.typing {
            Typing::Password { ssid, .. } => (
                password_for(ssid),
                password,
                format_message!(
                    intl,
                    default_message: "Join",
                    description: "Device-info Wi-Fi setup, the on-screen keyboard's confirm key: join the network with the typed password; the key is narrow on a small screen, so keep it to one very short word",
                ),
                format_message!(
                    intl,
                    default_message: "Networks",
                    description: "Device-info Wi-Fi setup, the on-screen keyboard's button that closes it without joining and returns to the network list; keep it short",
                ),
            ),
            Typing::ManualName => {
                let name = format_message!(
                    intl,
                    default_message: "Network name",
                    description: "Device-info Wi-Fi setup, the title over the on-screen keyboard, and the placeholder in its empty field, for the name of a network typed in by hand",
                );
                (name.clone(), name, done, back)
            }
            Typing::ManualPassword { ssid } if ssid.trim().is_empty() => {
                (password.clone(), password, done, back)
            }
            Typing::ManualPassword { ssid } => (password_for(ssid), password, done, back),
        };
        self.keyboard.title = title;
        self.keyboard.placeholder = placeholder;
        self.keyboard.confirm_label = confirm;
        self.keyboard.cancel_label = cancel;
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "display sizes are well below f32 mantissa precision"
    )]
    fn keyboard(
        &mut self,
        renderer: &mut dyn Renderer,
        (width, height): (u32, u32),
    ) -> KeyboardTree<'static> {
        KeyboardTree {
            layout: &QWERTY_US,
            key_set: crate::ui::tier_for((width, height)).key_set,
            theme: &KeyboardTheme::CARBON_DARK,
            icons: *self
                .icons
                .get_or_insert_with(|| KeyboardIcons::register(renderer)),
            width: width as f32,
            height: height as f32,
        }
    }

    /// Before the build, so the frame already shows what they did.
    fn take_input(
        &mut self,
        tree: &mut TreeUi,
        renderer: &mut dyn Renderer,
        size: (u32, u32),
        intl: &Intl,
        now: Instant,
    ) -> Taken {
        self.word(intl);
        let keyboard = self.keyboard(renderer, size);
        let touches = tree.resolve_input();
        let input = KeyboardInput {
            click: touches
                .click
                .as_ref()
                .map(|(key, hit)| (key.as_str(), *hit)),
            held: touches.held.as_ref().map(|(key, hit)| (key.as_str(), *hit)),
            strokes: &touches.strokes,
        };
        let applied = keyboard.apply_at(&mut self.keyboard, input, now, &mut SilentSink, renderer);
        match applied.result {
            KeyboardResult::Editing => Taken::Editing(Pending {
                held: touches.held.map(|(key, _)| key),
                redraw: applied.redraw,
                next_change_in_ms: applied.next_change_in_ms,
            }),
            KeyboardResult::Confirmed(text) => Taken::Confirmed(text),
            KeyboardResult::Cancelled => Taken::Cancelled,
        }
    }

    fn render(
        &mut self,
        pending: Pending,
        tree: &mut TreeUi,
        renderer: &mut dyn Renderer,
        size: (u32, u32),
        intl: &Intl,
        mut frame: OverlayFrame,
    ) -> RenderOutcome {
        let keyboard = self.keyboard(renderer, size);
        let Pending {
            held,
            redraw,
            next_change_in_ms,
        } = pending;
        // A replay would miss what the clock changed: a blink, a repeat, a popup.
        if redraw {
            frame.kind = FrameKind::Fresh;
        }
        let held = held.as_deref();
        let build = || keyboard.build(&self.keyboard, held);
        let mut outcome = match tree.render(frame, size, renderer, intl, build) {
            Ok(drawn) => drawn.outcome(),
            Err(err) => {
                tracing::error!("keyboard tree render failed: {err}");
                return RenderOutcome::default();
            }
        };
        outcome.host_frame_delay_ms = Some(
            outcome
                .host_frame_delay_ms
                .map_or(next_change_in_ms, |delay| delay.min(next_change_in_ms)),
        );
        outcome
    }
}
