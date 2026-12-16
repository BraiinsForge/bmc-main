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

//! What the widget draws: the way to the Deck web app, led by a QR code
//! where the frame has room for one, and the swipe that opens the controls.

use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, SCREEN_MARGIN};
use bmc_forge_ui::{HostQrCard, Theme, TypeRole};
use bmc_wasm_sdk::network::NetworkInfo;
use bmc_wasm_sdk::*;

// No-break spaces keep short words off the end of a line, as Czech typesetting asks,
// and hold the bold gesture together where its line has room.
const HEADLINE: &str = "Přizpůsobte si Deck!";
const LEAD: &str = "Co na něm uvidíte, vyberete v\u{a0}telefonu nebo počítači:";
const NO_ADDRESS: &str = "Připojte Deck k\u{a0}Wi-Fi a\u{a0}vyberte si, co na něm uvidíte.";
const ALARM_QUESTION: &str = "Chcete si nastavit budík? ";
/// Bold, as on the hint after each boot, which leads into the same gesture.
const SWIPE: &str = "Přejeďte\u{a0}dolů";
const SWIPE_FROM: &str = " od horního okraje obrazovky a\u{a0}otevře se\u{a0}ovládání.";
/// For Medium and Small, where the full line runs past the bottom; on Medium kept
/// without an address too, so its wording does not change when one arrives.
/// It may break after "Přejeďte": held whole, beside the QR it takes a third line.
const SWIPE_FROM_TOP: &str = "Přejeďte shora\u{a0}dolů";
const TO_CONTROLS: &str = " a\u{a0}otevře se\u{a0}ovládání.";
/// Small ends with the gesture, as even the brief line runs past the bottom there.
const FULL_STOP: &str = ".";

/// The braiinsforge.com photo of a Deck on a sideboard, faded to the surface colour on the left.
/// Drawn at its own size, which is Fullscreen's, so smaller frames show mostly its dark side.
const BACKDROP: Bitmap = include_bitmap!("assets/evening-deck.jpg");
const BACKDROP_SIZE: (f32, f32) = (1_280.0, 480.0);

const QR_SIDE: f32 = 232.0;
const COMPACT_QR_SIDE: f32 = 190.0;
const QR_GAP: f32 = 2.0 * BLOCK_GAP;
/// Keeps the text off the Deck in the photo.
const TEXT_BESIDE_WIDTH: f32 = 440.0;
const TEXT_ALONE_WIDTH: f32 = 640.0;
const LINE_HEIGHT: f32 = 1.25;

/// The Deck web app on the Deck's own address; None while the Deck has none.
#[must_use]
pub fn web_app_url(network: &NetworkInfo) -> Option<String> {
    (!network.ip.is_empty()).then(|| fmt!("http://{}", network.ip))
}

#[derive(Clone, Copy)]
enum Density {
    Roomy,
    Compact,
}

/// Where the lines sit: against the QR beside them, or centred.
#[derive(Clone, Copy)]
enum Alignment {
    Leading,
    Centred,
}

impl Alignment {
    fn text(self) -> TextAlign {
        match self {
            Self::Leading => TextAlign::Left,
            Self::Centred => TextAlign::Center,
        }
    }

    fn cross(self) -> CrossAlign {
        match self {
            Self::Leading => CrossAlign::Start,
            Self::Centred => CrossAlign::Center,
        }
    }
}

#[derive(Clone, Copy)]
struct Block {
    width: f32,
    alignment: Alignment,
    density: Density,
    /// The bold gesture and the rest of its line.
    swipe: (&'static str, &'static str),
}

/// The headline, the way to the web app and the swipe hint.
fn text_block(block: Block, url: Option<&str>, theme: &Theme) -> Node {
    let scheme = &theme.scheme;
    let (title, body) = match block.density {
        Density::Roomy => (TypeRole::HEADLINE, TypeRole::BODY),
        Density::Compact => (TypeRole::TITLE, TypeRole::CAPTION),
    };
    let styled = |role: TypeRole, color: Color| {
        let mut style = role.style(color);
        style.align = block.alignment.text();
        style.line_height = LINE_HEIGHT;
        style
    };

    let mut lines = vec![text(HEADLINE, styled(title, scheme.on_surface))];
    match url {
        Some(url) => {
            lines.push(text(LEAD, styled(body, scheme.on_surface_variant)));
            lines.push(text(url, styled(TypeRole::TITLE, scheme.on_surface)));
        }
        None => lines.push(text(NO_ADDRESS, styled(body, scheme.on_surface_variant))),
    }
    lines.push(col(props!(height: GAP_SMALL), []));
    lines.push(paragraph(
        styled(body, scheme.on_surface_variant).into(),
        [
            span(ALARM_QUESTION, ()),
            span(
                block.swipe.0,
                style!(weight: FontWeight::BOLD, color: scheme.on_surface),
            ),
            span(block.swipe.1, ()),
        ],
    ));
    col(
        props!(gap: GAP_SMALL, width: block.width, cross_align: block.alignment.cross()),
        lines,
    )
}

fn backdrop(height: f32) -> Node {
    let (width, photo_height) = BACKDROP_SIZE;
    canvas(
        props!(inset_top: 0.0, inset_left: 0.0, inset_right: 0.0, inset_bottom: 0.0),
        [Draw::bitmap(
            0.0,
            (height - photo_height) / 2.0,
            width,
            photo_height,
            &BACKDROP,
        )],
    )
}

/// Without an address there is nothing to scan or type, so the QR and the address drop out.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "viewport sides are below 2^24 and exact in f32"
)]
pub fn deck_info_view(size: WidgetSize, url: Option<&str>) -> Node {
    let theme = Theme::default();
    let (width, height) = (size.width as f32, size.height as f32);
    let content_width = width - 2.0 * SCREEN_MARGIN;
    let density = match size.variant {
        SizeVariant::Full | SizeVariant::Large => Density::Roomy,
        SizeVariant::Medium | SizeVariant::Small => Density::Compact,
    };
    let swipe = match size.variant {
        SizeVariant::Full | SizeVariant::Large => (SWIPE, SWIPE_FROM),
        SizeVariant::Medium => (SWIPE_FROM_TOP, TO_CONTROLS),
        SizeVariant::Small => (SWIPE_FROM_TOP, FULL_STOP),
    };
    let centred = |width: f32, density: Density| Block {
        width,
        alignment: Alignment::Centred,
        density,
        swipe,
    };

    let content = match (url, size.variant) {
        (Some(url), SizeVariant::Full | SizeVariant::Medium) => {
            let qr_side = (height - 2.0 * SCREEN_MARGIN).min(match density {
                Density::Roomy => QR_SIDE,
                Density::Compact => COMPACT_QR_SIDE,
            });
            let block = Block {
                width: (content_width - qr_side - QR_GAP).min(TEXT_BESIDE_WIDTH),
                alignment: Alignment::Leading,
                density,
                swipe,
            };
            row(
                props!(gap: QR_GAP, cross_align: CrossAlign::Center),
                [
                    HostQrCard {
                        payload: url,
                        size: qr_side,
                    }
                    .view(&theme),
                    text_block(block, Some(url), &theme),
                ],
            )
        }
        (Some(url), SizeVariant::Large) => col(
            props!(gap: BLOCK_GAP, cross_align: CrossAlign::Center),
            [
                HostQrCard {
                    payload: url,
                    size: COMPACT_QR_SIDE,
                }
                .view(&theme),
                text_block(centred(content_width, density), Some(url), &theme),
            ],
        ),
        // Small has no room for a QR beside text that keeps the address on one line.
        (None, _) | (Some(_), SizeVariant::Small) => text_block(
            centred(content_width.min(TEXT_ALONE_WIDTH), density),
            url,
            &theme,
        ),
    };
    // On Fullscreen, the content keeps to the photo's dark side.
    let justify = match size.variant {
        SizeVariant::Full => Justify::Start,
        SizeVariant::Large | SizeVariant::Medium | SizeVariant::Small => Justify::Center,
    };
    col(
        props!(width: width, height: height, background: theme.scheme.surface),
        [
            backdrop(height),
            row(
                props!(
                    flex: 1.0,
                    padding: SCREEN_MARGIN,
                    justify_content: justify,
                    cross_align: CrossAlign::Center,
                ),
                [content],
            ),
        ],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::network::NetworkInfo;
    use bmc_wasm_sdk::*;

    use super::{
        ALARM_QUESTION, FULL_STOP, HEADLINE, LEAD, NO_ADDRESS, SWIPE, SWIPE_FROM, SWIPE_FROM_TOP,
        deck_info_view, web_app_url,
    };

    const QR_SIZES: [SizeVariant; 3] = [SizeVariant::Full, SizeVariant::Large, SizeVariant::Medium];
    const URL: &str = "http://192.168.1.42";

    fn view_at(variant: SizeVariant, url: Option<&str>) -> Node {
        deck_info_view(
            WidgetSize::from_dimensions(variant.width(), variant.height()),
            url,
        )
    }

    fn walk<'a>(node: &'a Node, nodes: &mut Vec<&'a Node>) {
        nodes.push(node);
        if let Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children) = node
        {
            for child in children {
                walk(child, nodes);
            }
        }
    }

    fn texts(view: &Node) -> Vec<String> {
        let mut nodes = Vec::new();
        walk(view, &mut nodes);
        nodes
            .into_iter()
            .filter_map(|node| match node {
                Node::Paragraph { spans, .. } => {
                    Some(spans.iter().map(|span| span.text.as_str()).collect())
                }
                _ => None,
            })
            .collect()
    }

    fn qr_texts(view: &Node) -> Vec<String> {
        let mut nodes = Vec::new();
        walk(view, &mut nodes);
        nodes
            .into_iter()
            .filter_map(|node| match node {
                Node::Canvas { draws, .. } => Some(draws),
                _ => None,
            })
            .flatten()
            .filter_map(|draw| match draw {
                Draw::Qr { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn swipe_hint() -> String {
        [ALARM_QUESTION, SWIPE, SWIPE_FROM].concat()
    }

    /// Catches a QR to a bare IP or a stale prefix: a phone opens it as a search, not the web app.
    #[wasm_test]
    fn the_address_is_the_web_app_on_the_decks_ip() {
        let network = NetworkInfo {
            ssid: "Home".to_owned(),
            ip: "192.168.1.42".to_owned(),
        };

        assert_eq!(web_app_url(&network).as_deref(), Some(URL));
    }

    /// Catches `http://` with no host, which the QR would lead to.
    #[wasm_test]
    fn an_unknown_ip_gives_no_address() {
        assert_eq!(web_app_url(&NetworkInfo::default()), None);
    }

    #[wasm_test]
    fn the_qr_leads_to_the_web_app_where_the_frame_has_room() {
        assert_eq!(
            QR_SIZES.map(|size| qr_texts(&view_at(size, Some(URL)))),
            QR_SIZES.map(|_| vec![URL.to_owned()])
        );
    }

    #[wasm_test]
    fn the_address_follows_the_way_to_the_web_app() {
        assert_eq!(
            texts(&view_at(SizeVariant::Full, Some(URL))),
            [
                HEADLINE.to_owned(),
                LEAD.to_owned(),
                URL.to_owned(),
                swipe_hint()
            ]
        );
    }

    /// Too narrow for a QR a camera reads: the address stays, to type in,
    /// and the swipe line is cut short enough to fit.
    #[wasm_test]
    fn small_keeps_the_address_without_a_qr() {
        let view = view_at(SizeVariant::Small, Some(URL));

        assert_eq!(
            (qr_texts(&view), texts(&view)),
            (
                vec![],
                vec![
                    HEADLINE.to_owned(),
                    LEAD.to_owned(),
                    URL.to_owned(),
                    [ALARM_QUESTION, SWIPE_FROM_TOP, FULL_STOP].concat(),
                ],
            )
        );
    }

    /// The swipe still works without a network, so its hint must not go with the address.
    #[wasm_test]
    fn without_an_address_the_deck_asks_for_wi_fi() {
        let view = view_at(SizeVariant::Full, None);

        assert_eq!(
            (qr_texts(&view), texts(&view)),
            (
                vec![],
                vec![HEADLINE.to_owned(), NO_ADDRESS.to_owned(), swipe_hint()]
            )
        );
    }

    #[wasm_test]
    fn every_size_says_where_the_swipe_starts() {
        for size in [
            SizeVariant::Full,
            SizeVariant::Large,
            SizeVariant::Medium,
            SizeVariant::Small,
        ] {
            let texts = texts(&view_at(size, Some(URL)));
            let swipe = texts.last().expect("BUG: the swipe hint closes every view");

            assert!(
                ["od horního okraje", "shora"]
                    .iter()
                    .any(|top| swipe.contains(top)),
                "{size:?}: {swipe}"
            );
        }
    }

    #[wasm_test]
    fn where_the_frame_has_room_the_swipe_says_it_opens_the_controls() {
        for size in QR_SIZES {
            let texts = texts(&view_at(size, Some(URL)));
            let swipe = texts.last().expect("BUG: the swipe hint closes every view");

            assert!(swipe.contains("ovládání"), "{size:?}: {swipe}");
        }
    }

    #[wasm_test]
    fn swipe_down_stands_out_as_on_the_boot_hint() {
        let view = view_at(SizeVariant::Medium, Some(URL));
        let mut nodes = Vec::new();
        walk(&view, &mut nodes);
        let bold: Vec<&str> = nodes
            .into_iter()
            .filter_map(|node| match node {
                Node::Paragraph { spans, .. } => Some(spans),
                _ => None,
            })
            .flatten()
            .filter(|span| span.weight == Some(FontWeight::BOLD))
            .map(|span| span.text.as_str())
            .collect();

        assert_eq!(bold, [SWIPE_FROM_TOP]);
    }
}
