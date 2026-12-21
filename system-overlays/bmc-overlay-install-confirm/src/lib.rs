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

//! Full-screen prompt that asks the person at the device to allow a widget install or removal.
//!
//! A widget may ask bmc to install another widget from the signed catalogue or a package file,
//! or to remove an installed one; bmc goes ahead only once the user taps Install or Remove here.
//! The prompt maps on `deck_widget_confirm_v1`'s `install_requested` or `uninstall_requested`
//! and unmaps on an answer or on `install_withdrawn`.
//! Cancel fills as bmc's deadline runs; bmc withdraws the prompt once it passes,
//! and the overlay sends no answer of its own.

use std::time::{Duration, Instant};

use bmc_forge_ui::dialog::{DialogBody, DialogSize, Viewport};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::spacing::BLOCK_GAP;
use bmc_forge_ui::{Availability, Dialog, PillButton, Switch, Theme, Toggle};
use bmc_intl::{Intl, format_message};
use bmc_render::renderer::Renderer;
use bmc_render::ui::{
    BLACK, CrossAlign, Node, PropsData, ViewportShape, col, props, row, text, touchable,
};
use bmc_system_overlay::{
    Anchor, ConfirmKind, FrameKind, InputRegion, InstallConfirmRequest, InstallOrigin,
    InstallRequested, Layer, LayerConfig, OverlayFrame, OverlayViewport, RenderOutcome,
    SystemOverlay, TickOutcome, TouchEvent, TreeUi,
};
use unicode_segmentation::UnicodeSegmentation;

const DIALOG_KEY: &str = "install-confirm";
const CANCEL_KEY: &str = "install-confirm-cancel";
const INSTALL_KEY: &str = "install-confirm-install";
const BLOCK_KEY: &str = "install-confirm-block";
const BLOCK_ROW_KEY: &str = "install-confirm-block-row";

/// Between two redraws while the deadline runs: the fill crosses a Cancel pill about 120 px wide
/// in the span bmc sends, so at bmc's usual 10 s it grows a pixel or two this often.
const FILL_STEP: Duration = Duration::from_millis(125);

/// How long the prompt ignores touches after it is first drawn. A widget chooses when to ask,
/// so it could time the prompt under a tap it coaxed the user into;
/// half a second is longer than such a tap lasts.
pub const TAP_GUARD: Duration = Duration::from_millis(500);

/// The install or removal the prompt asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub request_id: u32,
    pub name: String,
    pub kind: ConfirmKind,
    /// Display name of the widget that asks.
    pub requester: String,
    /// When bmc stops waiting for an answer.
    pub deadline: Instant,
    /// The whole deadline, which the Cancel fill spans.
    /// A prompt replayed to a newly bound overlay has less left, so its fill starts part of the way along.
    pub span: Duration,
    /// Whether Cancel may also block the requester.
    pub offer_block: bool,
}

impl Prompt {
    /// The prompt `requested` describes, received at `received`.
    #[must_use]
    pub fn received(requested: InstallRequested, received: Instant) -> Self {
        Self {
            request_id: requested.request_id,
            name: requested.name,
            kind: requested.kind,
            requester: requested.requester,
            deadline: received + requested.timeout,
            span: requested.span,
            offer_block: requested.offer_block,
        }
    }

    /// How much of the span has run by `now`, from 0 to 1.
    #[must_use]
    pub fn elapsed_share(&self, now: Instant) -> f32 {
        if self.span.is_zero() {
            return 1.0;
        }
        let left = self.deadline.saturating_duration_since(now);
        1.0 - (left.as_secs_f32() / self.span.as_secs_f32()).min(1.0)
    }
}

/// Full-screen overlay shown while an install waits for the user's answer.
#[expect(missing_debug_implementations, reason = "TreeUi is not Debug")]
pub struct InstallConfirmOverlay {
    prompt: Option<Prompt>,
    /// When the prompt takes touches: [`TAP_GUARD`] after its first frame, `None` until that frame.
    /// Touches before it, and the rest of the gesture they start, are dropped.
    armed_at: Option<Instant>,
    /// Set while a touch that began before `armed_at` is still down.
    ignoring: bool,
    block: Toggle,
    /// Whether a frame showed the Cancel fill full, after which nothing moves.
    filled: bool,
    /// When the fill has grown enough to redraw: a [`FILL_STEP`] after the last frame.
    next_fill_at: Option<Instant>,
    answers: Vec<InstallConfirmRequest>,
    dirty: bool,
    tree: TreeUi,
}

impl Default for InstallConfirmOverlay {
    fn default() -> Self {
        Self::new(Instant::now())
    }
}

impl InstallConfirmOverlay {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self {
            prompt: None,
            armed_at: None,
            ignoring: false,
            block: Toggle::Off,
            filled: false,
            next_fill_at: None,
            answers: Vec::new(),
            dirty: false,
            tree: TreeUi::new(now),
        }
    }

    /// Shows `prompt`, dropping any touch meant for what was on screen before.
    pub fn show(&mut self, prompt: Prompt) {
        self.tree.restart();
        self.tree.cancel_touch();
        self.prompt = Some(prompt);
        self.armed_at = None;
        self.ignoring = true;
        self.block = Toggle::Off;
        self.filled = false;
        self.next_fill_at = None;
        self.dirty = true;
    }

    /// Takes a touch at `now`, unless it belongs to a gesture begun before the prompt took touches.
    pub fn touch(&mut self, event: TouchEvent, now: Instant) {
        if self.prompt.is_none() {
            return;
        }
        if self.ignoring {
            let armed = self.armed_at.is_some_and(|armed_at| now >= armed_at);
            if !armed || !matches!(event, TouchEvent::Down { .. }) {
                return;
            }
            self.ignoring = false;
        }
        self.tree.push_touch(event);
        self.dirty = true;
    }

    #[must_use]
    pub fn prompt(&self) -> Option<&Prompt> {
        self.prompt.as_ref()
    }

    /// Draws the prompt into `frame` as of `frame.now` and queues the answer a tap gave.
    pub fn render_frame(
        &mut self,
        r: &mut dyn Renderer,
        viewport: OverlayViewport,
        intl: &Intl,
        frame: OverlayFrame,
    ) -> RenderOutcome {
        let Some(prompt) = self.prompt.clone() else {
            return RenderOutcome::default();
        };
        self.armed_at
            .get_or_insert_with(|| Instant::now() + TAP_GUARD);
        let touches = self.tree.resolve_input();
        let block_tapped =
            touches.click(BLOCK_KEY).is_some() || touches.click(BLOCK_ROW_KEY).is_some();
        if prompt.offer_block && block_tapped {
            self.block = match self.block {
                Toggle::Off => Toggle::On,
                Toggle::On => Toggle::Off,
            };
        }
        let answer = if touches.click(INSTALL_KEY).is_some() {
            Some(true)
        } else if touches.click(CANCEL_KEY).is_some() {
            Some(false)
        } else {
            None
        };
        let block = self.block;
        let tree_frame = match self.tree.render(frame, viewport.size(), r, intl, || {
            build_prompt_tree(&prompt, block, viewport, intl, frame.now)
        }) {
            Ok(tree_frame) => tree_frame,
            Err(err) => {
                tracing::error!("install prompt render failed: {err}");
                return RenderOutcome::default();
            }
        };
        self.filled = prompt.elapsed_share(frame.now) >= 1.0;
        self.next_fill_at = Some(frame.now + FILL_STEP);
        let outcome = tree_frame.outcome();
        if let Some(accepted) = answer {
            self.answer(accepted);
        }
        outcome
    }

    #[cfg(test)]
    fn element_bounds(&self, key: &str) -> Option<bmc_render::interaction::Rect> {
        self.tree.element_bounds(key)
    }

    fn answer(&mut self, accepted: bool) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let request_id = prompt.request_id;
        self.answers.push(if accepted {
            InstallConfirmRequest::Accept { request_id }
        } else if prompt.offer_block && self.block == Toggle::On {
            InstallConfirmRequest::DeclineAndBlock { request_id }
        } else {
            InstallConfirmRequest::Decline { request_id }
        });
    }
}

/// The dialog's text, which names the widget that asks and tells a package file apart from the catalogue:
/// a file's name is whatever its author wrote.
#[must_use]
pub fn prompt_body(prompt: &Prompt, name_chars: usize, intl: &Intl) -> String {
    let name = shown_name(&prompt.name, name_chars);
    let requester = shown_name(&prompt.requester, name_chars);
    let (name, requester) = (name.as_str(), requester.as_str());
    match prompt.kind {
        ConfirmKind::Install {
            origin: InstallOrigin::Catalogue,
            ..
        } => format_message!(
            intl,
            default_message: "{requester} asks to install {name} from the widget catalogue.",
            description: "Install confirmation screen, the text of the dialog titled \"Install {name}?\"; requester is the name of the widget that asks, name the name of the widget to install",
            values: { requester: requester, name: name },
        ),
        ConfirmKind::Install {
            origin: InstallOrigin::PackageFile,
            ..
        } => format_message!(
            intl,
            default_message: "{requester} asks to install {name} from a package file it supplied. It does not come from the widget catalogue.",
            description: "Install confirmation screen, the text of the dialog titled \"Install {name}?\" when the widget to install comes from a file the asking widget supplied rather than the official catalogue; requester is the name of the widget that asks, name the name of the widget to install",
            values: { requester: requester, name: name },
        ),
        ConfirmKind::Uninstall { scenes: 0 } => format_message!(
            intl,
            default_message: "{requester} asks to remove {name} from this Deck. This cannot be undone.",
            description: "Widget removal confirmation screen, the text of the dialog titled \"Remove {name}?\" when the widget is on no scene; the removal has no undo; requester is the name of the widget that asks, name the name of the installed widget to remove",
            values: { requester: requester, name: name },
        ),
        ConfirmKind::Uninstall { scenes } => format_message!(
            intl,
            default_message: "{requester} asks to remove {name} from this Deck. It is on {scenes, plural, one {{scenes} scene} other {{scenes} scenes}}, which will lose it. This cannot be undone.",
            description: "Widget removal confirmation screen, the text of the dialog titled \"Remove {name}?\" when the widget is on one or more scenes, which lose it once it is removed; the removal has no undo; requester is the name of the widget that asks, name the name of the installed widget to remove, scenes how many scenes it is on, at least 1",
            values: { requester: requester, name: name, scenes: u64::try_from(scenes).expect("BUG: a scene count fits in u64") },
        ),
    }
}

/// The most characters of a name the prompt shows: a widget's author writes both names it shows,
/// and an unbounded one could push the buttons off the screen.
pub const NAME_CHARS: usize = 24;

/// [`NAME_CHARS`] on a panel too short for a dialog's margins, such as the BMM101's 320 px,
/// where the title, the text, a two-line switch label and the actions share the whole height.
pub const SMALL_NAME_CHARS: usize = 16;

/// How many characters of a name the prompt shows in `viewport`.
#[must_use]
pub fn name_chars(viewport: Viewport) -> usize {
    if fills_the_panel(viewport) {
        SMALL_NAME_CHARS
    } else {
        NAME_CHARS
    }
}

/// Whether `viewport` is too short for a dialog's margins, so the prompt lies over the whole of it.
fn fills_the_panel(viewport: Viewport) -> bool {
    DialogSize::with_control(viewport) == DialogSize::Fill
}

/// `name` as the prompt shows it, cut to `max_chars` with an ellipsis.
/// A line break or other control character reads as a space,
/// and a bidi override or isolate is dropped, so a name cannot reorder the sentence around it.
/// The cut falls between grapheme clusters, so an accent never loses its letter.
#[must_use]
pub fn shown_name(name: &str, max_chars: usize) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !is_bidi_control(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() <= max_chars {
        return cleaned.to_owned();
    }
    let mut shown = String::new();
    let mut chars = 0;
    for grapheme in cleaned.graphemes(true) {
        chars += grapheme.chars().count();
        if chars > max_chars {
            break;
        }
        shown.push_str(grapheme);
    }
    format!("{}…", shown.trim_end())
}

/// The embeddings, overrides and isolates of Unicode's bidi algorithm.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// The dialog over a black page the size of `viewport`, its deadline as of `now`,
/// with the switch offering to block the requester at `block` when the prompt offers it.
#[must_use]
pub fn build_prompt_tree(
    prompt: &Prompt,
    block: Toggle,
    viewport: OverlayViewport,
    intl: &Intl,
    now: Instant,
) -> Node {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a panel's pixels are far inside f32's exact range"
    )]
    let viewport = Viewport {
        width: viewport.width as f32,
        height: viewport.height as f32,
        shape: ViewportShape::Rectangular,
    };
    let name_chars = name_chars(viewport);
    let name = shown_name(&prompt.name, name_chars);
    let title = match prompt.kind {
        ConfirmKind::Install { .. } => format_message!(
            intl,
            default_message: "Install {name}?",
            description: "Install confirmation screen, the title of the dialog asking whether to install a widget another widget asked for; name is the widget's name",
            values: { name: name.as_str() },
        ),
        ConfirmKind::Uninstall { .. } => format_message!(
            intl,
            default_message: "Remove {name}?",
            description: "Widget removal confirmation screen, the title of the dialog asking whether to remove an installed widget another widget asked to remove; name is the widget's name",
            values: { name: name.as_str() },
        ),
    };
    let wording = prompt_body(prompt, name_chars, intl);
    let cancel = format_message!(
        intl,
        default_message: "Cancel",
        description: "Install and widget removal confirmation screens, the button that refuses to install or remove the widget; keep it short",
    );
    let install = match prompt.kind {
        ConfirmKind::Install { .. } => format_message!(
            intl,
            default_message: "Install",
            description: "Install confirmation screen, the button that allows the install; keep it short",
        ),
        ConfirmKind::Uninstall { .. } => format_message!(
            intl,
            default_message: "Remove",
            description: "Widget removal confirmation screen, the button that allows removing the widget; keep it short",
        ),
    };
    let theme = Theme::default();
    let body = if prompt.offer_block {
        block_form(
            &wording,
            &shown_name(&prompt.requester, name_chars),
            block,
            &theme,
            viewport,
            intl,
        )
    } else if fills_the_panel(viewport) {
        // A text-only dialog keeps Regular's margins on the BMM101 and runs its actions off the panel;
        // an empty control gives the text the whole panel, as a switch would.
        DialogBody::TextAndControl {
            text: &wording,
            control: col(props!(), []),
        }
    } else {
        DialogBody::Text(&wording)
    };
    let dialog = Dialog {
        key: DIALOG_KEY,
        title: Some(&title),
        body,
        leading: None,
        actions: vec![
            PillButton {
                progress: Some(prompt.elapsed_share(now)),
                ..PillButton::new(&cancel, CANCEL_KEY)
            },
            PillButton {
                emphasis: Emphasis::Filled,
                ..PillButton::new(&install, INSTALL_KEY)
            },
        ],
        // A stray tap beside the dialog answers nothing; only the buttons do.
        outside_key: None,
    };
    let page = row(
        PropsData {
            width: viewport.width,
            height: viewport.height,
            background: BLACK,
            ..PropsData::default()
        },
        [],
    );
    dialog.view(&theme, page, viewport)
}

/// The dialog's text over a switch that blocks the requester.
fn block_form<'a>(
    body: &'a str,
    requester: &str,
    block: Toggle,
    theme: &Theme,
    viewport: Viewport,
    intl: &Intl,
) -> DialogBody<'a> {
    let label = format_message!(
        intl,
        default_message: "Don't let {requester} ask again for an hour",
        description: "Install and widget removal confirmation screens, the label beside a switch under the dialog's text; turned on, Cancel also stops the widget that asked from asking to install or remove anything for an hour; requester is that widget's name",
        values: { requester: requester },
    );
    let role = DialogSize::with_control(viewport).body_role();
    let switch = Switch {
        state: block,
        availability: Availability::Enabled,
        key: BLOCK_KEY,
    };
    // First, so the switch lies over it: a tap on the label toggles the switch as one on the switch does.
    let whole_row = touchable(
        BLOCK_ROW_KEY,
        props!(inset_top: 0.0, inset_right: 0.0, inset_bottom: 0.0, inset_left: 0.0),
        [],
    );
    let control = row(
        props!(gap: BLOCK_GAP, cross_align: CrossAlign::Center),
        [
            whole_row,
            switch.view(theme),
            col(
                props!(flex: 1),
                [text(label, role.style(theme.scheme.on_surface))],
            ),
        ],
    );
    DialogBody::TextAndControl {
        text: body,
        control,
    }
}

impl SystemOverlay for InstallConfirmOverlay {
    fn layer_config(&self) -> LayerConfig {
        LayerConfig {
            layer: Layer::Top,
            anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
            size: (0, 0),
            margin_top: 0,
            margin_right: 0,
            margin_bottom: 0,
            margin_left: 0,
            exclusive_zone: 0,
            namespace: "bmc-overlay-install-confirm".to_owned(),
            input: InputRegion::Full,
        }
    }

    fn uses_install_confirm(&self) -> bool {
        true
    }

    fn on_install_requested(&mut self, prompt: InstallRequested) {
        self.show(Prompt::received(prompt, Instant::now()));
    }

    fn on_install_withdrawn(&mut self, request_id: u32) {
        if self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.request_id == request_id)
        {
            self.prompt = None;
        }
    }

    fn tick(&mut self, now: Instant) -> TickOutcome {
        let filling = self.prompt.is_some() && !self.filled;
        let fill_due = filling && self.next_fill_at.is_none_or(|at| now >= at);
        TickOutcome {
            visible: self.prompt.is_some(),
            wants_render: std::mem::take(&mut self.dirty) || fill_due,
            next_wake: filling.then(|| {
                self.next_fill_at
                    .filter(|at| *at > now)
                    .unwrap_or(now + FILL_STEP)
            }),
        }
    }

    fn on_touch(&mut self, event: TouchEvent) {
        self.touch(event, Instant::now());
    }

    fn drain_install_confirm_requests(&mut self) -> Vec<InstallConfirmRequest> {
        std::mem::take(&mut self.answers)
    }

    fn render(
        &mut self,
        r: &mut dyn Renderer,
        viewport: OverlayViewport,
        intl: &Intl,
        frame: FrameKind,
    ) -> RenderOutcome {
        self.render_frame(r, viewport, intl, OverlayFrame::on_surface(frame))
    }

    fn tree_ui(&mut self) -> Option<&mut TreeUi> {
        Some(&mut self.tree)
    }
}

#[cfg(test)]
mod tests;
