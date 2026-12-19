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

//! The question a Settings page asks before an action it cannot take back,
//! and how the request it confirmed got on.

use bmc_forge_ui::dialog::{DialogBody, Viewport};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::{Dialog, PillButton};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{Node, ViewportShape};

use super::{Category, RequestView, SettingsScreen};

/// The question's confirming button.
pub const CONFIRM_KEY: &str = "settings_confirm";
/// The question's Cancel.
pub const CANCEL_KEY: &str = "settings_confirm_cancel";
/// A tap beside the question, which cancels it.
pub const OUTSIDE_KEY: &str = "settings_confirm_outside";

/// What a Settings page asks before it acts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    Restart,
    ReconfigureWifi,
}

impl Question {
    /// The page the question belongs to.
    #[must_use]
    pub fn category(self) -> Category {
        match self {
            Self::Restart => Category::System,
            Self::ReconfigureWifi => Category::Network,
        }
    }
}

/// The question as Settings draws it over its page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmView {
    pub question: Question,
    /// How the request it confirmed is getting on; a refused restart fails with bmc's own sentence.
    pub answer: RequestView<Option<String>>,
}

/// The words of one question, in the tray's language.
struct Words {
    title: String,
    body: String,
    confirm: String,
    pending: String,
}

/// `page` with `confirm` asked over it.
pub(super) fn dialog(screen: &SettingsScreen<'_>, confirm: &ConfirmView, page: Node) -> Node {
    let intl = screen.intl;
    let words = match confirm.question {
        Question::Restart => restart_words(intl, &confirm.answer),
        Question::ReconfigureWifi => reconfigure_words(intl, &confirm.answer),
    };
    let cancel = format_message!(
        intl,
        default_message: "Cancel",
        description: "Asked before Settings restarts the Deck or starts Wi-Fi setup, the button that closes the question without acting",
    );
    let viewport = Viewport {
        width: screen.width,
        height: screen.height,
        shape: ViewportShape::Rectangular,
    };
    Dialog {
        key: "settings_confirm",
        title: Some(&words.title),
        body: DialogBody::Text(&words.body),
        leading: None,
        actions: vec![
            PillButton {
                ripple: screen.ripple(CANCEL_KEY),
                ..PillButton::new(&cancel, CANCEL_KEY)
            },
            PillButton {
                emphasis: Emphasis::Filled,
                pending: (confirm.answer == RequestView::Pending).then_some(words.pending.as_str()),
                ripple: screen.ripple(CONFIRM_KEY),
                ..PillButton::new(&words.confirm, CONFIRM_KEY)
            },
        ],
        outside_key: Some(OUTSIDE_KEY),
    }
    .view(screen.theme, page, viewport)
}

fn restart_words(intl: &Intl, answer: &RequestView<Option<String>>) -> Words {
    let body = match answer {
        RequestView::Idle | RequestView::Pending => format_message!(
            intl,
            default_message: "The Deck will shut down and start again.",
            description: "Asked before Settings restarts the Deck, under the question",
        ),
        RequestView::Failed(Some(reason)) => format_message!(
            intl,
            default_message: "Can't restart now: {reason}",
            description: "Asked before Settings restarts the Deck, in place of the text under the question once the Deck refused; reason is the Deck's own sentence, such as An upgrade is in progress",
            values: { reason: reason.as_str() },
        ),
        RequestView::Failed(None) => format_message!(
            intl,
            default_message: "Couldn't restart. Try again.",
            description: "Asked before Settings restarts the Deck, in place of the text under the question once the Deck did not restart",
        ),
    };
    Words {
        title: format_message!(
            intl,
            default_message: "Restart the Deck?",
            description: "Asked before Settings restarts the Deck, the question",
        ),
        body,
        confirm: format_message!(
            intl,
            default_message: "Restart",
            description: "Asked before Settings restarts the Deck, the button that restarts it",
        ),
        pending: format_message!(
            intl,
            default_message: "Restarting…",
            description: "Asked before Settings restarts the Deck, the Restart button while the Deck goes down",
        ),
    }
}

fn reconfigure_words(intl: &Intl, answer: &RequestView<Option<String>>) -> Words {
    let body = match answer {
        RequestView::Idle | RequestView::Pending => format_message!(
            intl,
            default_message: "Wi-Fi setup will open on the screen, where you can choose another network.",
            description: "Asked before Settings starts Wi-Fi setup, under the question",
        ),
        RequestView::Failed(_) => format_message!(
            intl,
            default_message: "Couldn't start Wi-Fi setup. Try again.",
            description: "Asked before Settings starts Wi-Fi setup, in place of the text under the question once setup did not start",
        ),
    };
    Words {
        title: format_message!(
            intl,
            default_message: "Start Wi-Fi setup?",
            description: "Asked before Settings starts Wi-Fi setup, the question; the button that confirms it repeats its verb, Start",
        ),
        body,
        confirm: format_message!(
            intl,
            default_message: "Start",
            description: "Asked before Settings starts Wi-Fi setup, the button that starts it; the verb of the question above it, Start Wi-Fi setup?",
        ),
        pending: format_message!(
            intl,
            default_message: "Starting…",
            description: "Asked before Settings starts Wi-Fi setup, the Start button while the Deck starts it",
        ),
    }
}
