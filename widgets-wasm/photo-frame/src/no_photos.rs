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

//! What a frame with no photos shows: the way to the Deck web app,
//! where the photos are uploaded.

use bmc_wasm_sdk::network::NetworkInfo;
use bmc_wasm_sdk::typography::{LDQUO, NBSP, RDQUO};
use bmc_wasm_sdk::*;

/// The non-breaking spaces keep "Deck web app" whole on its line.
const UPLOAD: &str = "Upload your photos in the Deck\u{a0}web\u{a0}app";
const UPLOAD_SHORT: &str = "Add photos in the Deck\u{a0}web\u{a0}app";

const PADDING: f32 = 16.0;
/// A web app URL is about 29 modules across with its quiet zone,
/// so this gives each module five pixels: plenty for a phone camera.
const QR_SIDE: f32 = 148.0;
/// Four pixels a module, for frames too narrow for the full QR and the text.
const NARROW_QR_SIDE: f32 = 116.0;
const QR_GAP: f32 = 32.0;
const LINE_GAP: f32 = 12.0;
const LINE_HEIGHT: f32 = 1.3;
const TEXT_SIZE: u32 = 24;
const NARROW_TEXT_SIZE: u32 = 20;
/// Wraps the instruction onto two balanced lines beside the QR.
const TEXT_WIDTH: f32 = 360.0;

/// Between Small (317 wide) and BMM101 (480): narrower frames have no room for a QR.
const QR_MIN_WIDTH: f32 = 400.0;
/// Between BMM101 (320 high) and Large (480): taller frames stack the QR above the text.
const STACK_MIN_HEIGHT: f32 = 400.0;
/// Between Large (638 wide) and Fullscreen (1280), which runs the QR beside the text again.
const WIDE_MIN_WIDTH: f32 = 900.0;

/// The Deck web app on the Deck's network: None for a network name or an address the Deck lacks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebApp {
    pub ssid: Option<String>,
    pub url: Option<String>,
}

impl WebApp {
    #[must_use]
    pub fn on(network: NetworkInfo) -> Self {
        Self {
            ssid: Some(network.ssid).filter(|ssid| !ssid.is_empty()),
            url: (!network.ip.is_empty()).then(|| fmt!("http://{}", network.ip)),
        }
    }
}

#[derive(Clone, Copy)]
enum Qr {
    Beside { side: f32 },
    Above,
}

fn qr(width: f32, height: f32) -> Option<Qr> {
    if width < QR_MIN_WIDTH {
        None
    } else if height >= STACK_MIN_HEIGHT && width < WIDE_MIN_WIDTH {
        Some(Qr::Above)
    } else if width - 2.0 * PADDING - QR_SIDE - QR_GAP >= TEXT_WIDTH {
        Some(Qr::Beside { side: QR_SIDE })
    } else {
        Some(Qr::Beside {
            side: NARROW_QR_SIDE,
        })
    }
}

/// The instruction, the network and the address, led by a QR code
/// to the address where the frame has room for one. It takes no tap.
#[must_use]
pub fn no_photos_view((width, height): (f32, f32), web_app: &WebApp) -> Node {
    let content_width = width - 2.0 * PADDING;
    let qr = qr(width, height).zip(web_app.url.as_deref());
    let (text_width, align, cross_align) = match qr {
        Some((Qr::Beside { side }, _)) => (
            (content_width - side - QR_GAP).min(TEXT_WIDTH),
            TextAlign::Left,
            CrossAlign::Start,
        ),
        Some((Qr::Above, _)) | None => (content_width, TextAlign::Center, CrossAlign::Center),
    };
    let size = if text_width < TEXT_WIDTH {
        NARROW_TEXT_SIZE
    } else {
        TEXT_SIZE
    };
    let line = |content: String, color: Color| {
        text(
            content,
            style!(size: size, color: color, align: align, line_height: LINE_HEIGHT),
        )
    };

    let roomy = width >= QR_MIN_WIDTH;
    let instruction = if roomy { UPLOAD } else { UPLOAD_SHORT };
    let mut lines = vec![line(instruction.to_owned(), WHITE)];
    if let Some(ssid) = web_app.ssid.as_ref().filter(|_| roomy) {
        lines.push(line(
            fmt!("On the network{NBSP}{LDQUO}{ssid}{RDQUO}"),
            GRAY_40,
        ));
    }
    if let Some(url) = &web_app.url {
        lines.push(line(url.clone(), TEAL_30));
    }
    let text_block = col(
        props!(gap: LINE_GAP, width: text_width, cross_align: cross_align),
        lines,
    );

    let code = |side: f32, url: &str| {
        canvas(
            props!(width: side, height: side),
            [Draw::qr(0.0, 0.0, side, url, QrStyle::default())],
        )
    };
    let content = match qr {
        Some((Qr::Beside { side }, url)) => row(
            props!(gap: QR_GAP, cross_align: CrossAlign::Center),
            [code(side, url), text_block],
        ),
        Some((Qr::Above, url)) => col(
            props!(gap: LINE_GAP, cross_align: CrossAlign::Center),
            [code(QR_SIDE, url), text_block],
        ),
        None => text_block,
    };
    col(
        props!(background: BLACK, padding: PADDING),
        [center(props!(flex: 1.0), [content])],
    )
}

#[cfg(test)]
mod tests {
    use bmc_wasm_sdk::network::NetworkInfo;
    use bmc_wasm_sdk::*;

    use super::{UPLOAD, UPLOAD_SHORT, WebApp, no_photos_view};

    const FULL: (f32, f32) = (1280.0, 480.0);
    const LARGE: (f32, f32) = (638.0, 480.0);
    const MEDIUM: (f32, f32) = (638.0, 238.0);
    const SMALL: (f32, f32) = (317.0, 238.0);
    const BMM101: (f32, f32) = (480.0, 320.0);
    const QR_SIZES: [(f32, f32); 4] = [FULL, LARGE, MEDIUM, BMM101];
    const URL: &str = "http://192.168.1.42";

    fn on_network() -> WebApp {
        WebApp::on(NetworkInfo {
            ssid: "Home".to_owned(),
            ip: "192.168.1.42".to_owned(),
        })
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

    #[wasm_test]
    fn the_address_is_the_web_app_on_the_decks_ip() {
        assert_eq!(on_network().url.as_deref(), Some(URL));
    }

    #[wasm_test]
    fn an_unknown_ip_gives_no_address() {
        let web_app = WebApp::on(NetworkInfo {
            ssid: "Home".to_owned(),
            ip: String::new(),
        });

        assert_eq!(web_app.url, None);
    }

    #[wasm_test]
    fn the_qr_leads_to_the_address_where_the_frame_has_room() {
        let web_app = on_network();

        assert_eq!(
            QR_SIZES.map(|size| qr_texts(&no_photos_view(size, &web_app))),
            QR_SIZES.map(|_| vec![URL.to_owned()])
        );
    }

    #[wasm_test]
    fn small_shows_no_qr() {
        assert!(qr_texts(&no_photos_view(SMALL, &on_network())).is_empty());
    }

    #[wasm_test]
    fn without_an_address_there_is_no_qr() {
        let web_app = WebApp {
            ssid: Some("Home".to_owned()),
            url: None,
        };

        assert!(qr_texts(&no_photos_view(FULL, &web_app)).is_empty());
    }

    #[wasm_test]
    fn the_text_names_the_web_app_its_network_and_address() {
        assert_eq!(
            texts(&no_photos_view(MEDIUM, &on_network())),
            [UPLOAD, "On the network\u{a0}\u{201c}Home\u{201d}", URL]
        );
    }

    #[wasm_test]
    fn small_keeps_the_short_instruction_and_the_address() {
        assert_eq!(
            texts(&no_photos_view(SMALL, &on_network())),
            [UPLOAD_SHORT, URL]
        );
    }

    #[wasm_test]
    fn an_unknown_network_drops_its_lines() {
        assert_eq!(texts(&no_photos_view(FULL, &WebApp::default())), [UPLOAD]);
    }

    #[wasm_test]
    fn takes_no_tap() {
        assert!(interaction_keys(&no_photos_view(FULL, &on_network())).is_empty());
    }
}
