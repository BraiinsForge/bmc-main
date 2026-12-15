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

//! Finishing the setup on the device itself, with the settings it already has,
//! instead of on the settings page in a web browser.

use std::sync::Once;

use bmc_forge_ui::dialog::{DialogBody, Viewport};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::spacing::GAP_SMALL;
use bmc_forge_ui::{Availability, Dialog, PillButton, RippleSample, Theme};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{BLACK, Node, PropsData, TextAlign, ViewportShape, col, fixed_height, row};

use super::{Tier, content};

/// Whether the settings step offers finishing the setup on the device itself,
/// and how far the dialog that asks first has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupSkip {
    /// Outside the first setup, on a miner, which needs its pool from the browser,
    /// before the settings step has its address,
    /// or with a compositor too old to take the request.
    Unavailable,
    Offered,
    Asking,
    /// Sent; the setup-completed screen follows once bmc has finished.
    Finishing,
    /// The dialog again, saying the request was refused or failed.
    Failed,
}

/// Where the setup was finished, which decides what its ready screen points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupFinish {
    /// On the settings page, whose browser goes on to the login.
    InBrowser,
    /// On the device itself, so no browser has the settings page open yet.
    OnDevice,
}

/// A control on the settings step or its dialog, and the touch key it is drawn under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkipKey {
    /// The settings step's way to the dialog.
    Open,
    Back,
    Confirm,
    /// A tap beside the dialog, which closes it as Back does.
    Outside,
}

impl SkipKey {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Open => "skip-setup",
            Self::Back => "skip-setup-back",
            Self::Confirm => "skip-setup-confirm",
            Self::Outside => "skip-setup-outside",
        }
    }

    pub(crate) fn parse(key: &str) -> Option<Self> {
        [Self::Open, Self::Back, Self::Confirm, Self::Outside]
            .into_iter()
            .find(|candidate| candidate.key() == key)
    }
}

/// How far finishing on the device has got, and the ripple under a finger on its controls.
#[derive(Debug, Clone, Copy)]
pub(super) struct SkipControls<'a> {
    pub(super) stage: SetupSkip,
    pub(super) ripple: Option<(&'a str, RippleSample)>,
}

impl SkipControls<'_> {
    fn ripple(self, control: SkipKey) -> Option<RippleSample> {
        self.ripple
            .filter(|(key, _)| *key == control.key())
            .map(|(_, sample)| sample)
    }
}

/// The settings step's button under its caption, below the address and the QR code's line,
/// where `skip` offers one.
pub(super) fn button(intl: &Intl, tier: Tier, skip: SkipControls<'_>) -> Option<Node> {
    match skip.stage {
        SetupSkip::Unavailable => None,
        SetupSkip::Offered | SetupSkip::Asking | SetupSkip::Finishing | SetupSkip::Failed => {
            let label = format_message!(
                intl,
                default_message: "Continue with defaults",
                description: "Device-info setup, a button on the settings step that finishes the setup on the device itself, keeping the settings it already has, instead of in a web browser; keep it short",
            );
            let button = PillButton {
                ripple: skip.ripple(SkipKey::Open),
                ..PillButton::new(&label, SkipKey::Open.key())
            }
            // The settings step is drawn on black, not on the Forge surface.
            .view_on(&Theme::default(), BLACK);
            let caption = format_message!(
                intl,
                default_message: "Or finish it here",
                description: "Device-info setup, the line above the settings step's \"Continue with defaults\" button, offering it as another way to finish the setup than the address and QR code above; it is the setup named in the screen's title, here is the device itself",
            );
            Some(col(
                PropsData::default(),
                [
                    content(tier, &caption, TextAlign::Left),
                    fixed_height(GAP_SMALL),
                    // Its own row, so the pill hugs its label rather than the column's width.
                    row(PropsData::default(), [button]),
                ],
            ))
        }
    }
}

static NOT_A_ROW_REPORTED: Once = Once::new();

/// `page` under the dialog that asks before finishing on the device, while `skip` has it open.
pub(super) fn dialog_over(
    page: Node,
    intl: &Intl,
    skip: SkipControls<'_>,
    device_name: &str,
    panel: (u32, u32),
) -> Node {
    let finishing = match skip.stage {
        SetupSkip::Unavailable | SetupSkip::Offered => return page,
        SetupSkip::Asking | SetupSkip::Failed => false,
        SetupSkip::Finishing => true,
    };
    let title = format_message!(
        intl,
        default_message: "Continue with defaults?",
        description: "Device-info setup, the title of the dialog that asks before finishing the setup on the device itself, keeping the settings it already has, instead of in a web browser",
    );
    let keeps = format_message!(
        intl,
        default_message: "{device_name} keeps its default settings. You can change them later in a web browser.",
        description: "Device-info setup, the text of the dialog that asks before finishing the setup with the settings the device has; device_name is the product name",
        values: { device_name: device_name },
    );
    let try_again = format_message!(
        intl,
        default_message: "Couldn't continue with defaults. Try again.",
        description: "Device-info setup, the text of the dialog titled \"Continue with defaults?\" once finishing the setup on the device failed; its Continue button tries again",
    );
    let back_label = format_message!(
        intl,
        default_message: "Back",
        description: "Device-info setup, the dialog's button that closes it and stays on the settings step's address and QR code",
    );
    let continue_label = format_message!(
        intl,
        default_message: "Continue",
        description: "Device-info setup, the confirm button of the dialog titled \"Continue with defaults?\"; keep it short",
    );
    let pending = format_message!(
        intl,
        default_message: "Setting up…",
        description: "Device-info setup, the dialog's Continue button once tapped, while the device finishes its setup; keep it short",
    );
    let availability = if finishing {
        Availability::Disabled
    } else {
        Availability::Enabled
    };
    let back = PillButton {
        availability,
        ripple: skip.ripple(SkipKey::Back),
        ..PillButton::new(&back_label, SkipKey::Back.key())
    };
    let confirm = PillButton {
        emphasis: Emphasis::Filled,
        pending: finishing.then_some(pending.as_str()),
        ripple: skip.ripple(SkipKey::Confirm),
        ..PillButton::new(&continue_label, SkipKey::Confirm.key())
    };
    let dialog = Dialog {
        key: SkipKey::Open.key(),
        title: Some(&title),
        body: DialogBody::Text(match skip.stage {
            SetupSkip::Failed => &try_again,
            SetupSkip::Unavailable
            | SetupSkip::Offered
            | SetupSkip::Asking
            | SetupSkip::Finishing => &keeps,
        }),
        leading: None,
        actions: vec![back, confirm],
        // Once sent there is nothing to go back to.
        outside_key: (!finishing).then_some(SkipKey::Outside.key()),
    };
    let (width, height) = panel;
    #[expect(
        clippy::cast_precision_loss,
        reason = "a panel's pixels are far inside f32's exact range"
    )]
    let viewport = Viewport {
        width: width as f32,
        height: height as f32,
        shape: ViewportShape::Rectangular,
    };
    // Stacked under the scrim, the page no longer fills the screen by itself.
    debug_assert!(
        matches!(page, Node::Row(..)),
        "BUG: every screen is rooted in a row"
    );
    let filling = |props| PropsData {
        width: viewport.width,
        height: viewport.height,
        ..props
    };
    let page = if let Node::Row(props, columns) = page {
        Node::Row(filling(props), columns)
    } else {
        // A wrapping row sizes the page to its content, but the dialog still asks.
        NOT_A_ROW_REPORTED
            .call_once(|| tracing::error!("the settings step is not rooted in a row"));
        row(filling(PropsData::default()), [page])
    };
    row(
        PropsData::default(),
        [dialog.view(&Theme::default(), page, viewport)],
    )
}
