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

use super::*;

const FRAME_W: f32 = 400.0;
const FRAME_H: f32 = 200.0;

fn transformed(text_transform: TextTransform) -> TextStyle {
    TextStyle {
        text_transform,
        ..TextStyle::default()
    }
}

#[test]
fn a_paragraph_draws_in_its_case_but_a_span_that_keeps_its_own() {
    let tree = Node::Paragraph {
        props: PropsData::default(),
        base_style: transformed(TextTransform::Uppercase),
        spans: vec![
            Span::plain("no signal"),
            Span::plain(" (wi-fi)").text_transform(TextTransform::None),
        ],
    };
    let drawn = record(&tree, FRAME_W, FRAME_H).paragraphs;
    assert_eq!(drawn[0].text, "NO SIGNAL (wi-fi)");
}

#[test]
fn laid_out_text_asks_the_renderer_for_no_case_of_its_own() {
    let resolved_cases = |node: &Node| {
        let mut taffy = TaffyTree::new();
        let english = bmc_intl::formatter(bmc_intl::Language::default());
        let id = build_taffy_node(
            &mut taffy,
            node,
            0,
            &english,
            &crate::components::RelTimeWords::new(),
            &mut TreeResult::default(),
            &mut Vec::new(),
        )
        .expect("BUG: taffy build failed");
        let paragraph = taffy
            .get_node_context(id)
            .and_then(|context| context.paragraph.clone())
            .expect("BUG: a text node lays out as a paragraph");
        paragraph
            .spans
            .iter()
            .map(|span| span.resolve_style(&paragraph.base_style).text_transform)
            .collect::<Vec<_>>()
    };
    let paragraph = Node::Paragraph {
        props: PropsData::default(),
        base_style: transformed(TextTransform::Uppercase),
        spans: vec![
            Span::plain("pm").text_transform(TextTransform::Lowercase),
            Span::plain("9:41"),
        ],
    };
    let rel_time = Node::RelTime {
        anchor: 0,
        format: RelTimeFormat {
            length: RelTimeLength::Short,
            segments: RelTimeSegments::Single,
            breaks: RelTimeBreaks::Anywhere,
        },
        clamp: RelTimeClamp::default(),
        style: transformed(TextTransform::Uppercase),
    };

    for node in [paragraph, rel_time] {
        assert!(
            resolved_cases(&node)
                .iter()
                .all(|case| *case == TextTransform::None),
            "its letters are cased already: {node:?}"
        );
    }
}

#[test]
fn canvas_text_draws_in_its_case() {
    let tree = Node::Canvas {
        props: PropsData::default(),
        touch_key: None,
        draws: vec![crate::tree::Draw::Text {
            x: 0.0,
            y: 0.0,
            text: "wed 24 Dec".to_owned(),
            style: transformed(TextTransform::FirstLetter),
        }],
    };
    let drawn = record(&tree, FRAME_W, FRAME_H).texts;
    assert_eq!(drawn[0].text, "Wed 24 Dec");
}

#[test]
fn a_frame_keys_its_layer_by_the_wording_it_is_drawn_in() {
    use crate::partition::StaticBytesKey;
    use crate::partition::static_layer::AssetGeneration;
    use bmc_intl::{Language, Translations};

    let tree = Node::Paragraph {
        props: PropsData::default(),
        base_style: TextStyle::default(),
        spans: vec![Span::plain("information")],
    };
    let key_under = |intl: &bmc_intl::Intl| {
        WalkState::default()
            .layer_frame(
                &tree,
                Some(StaticBytesKey(1)),
                (400, 200),
                AssetGeneration::Unchanging,
                true,
                0,
                intl,
            )
            .key
    };
    assert_ne!(
        key_under(&bmc_intl::formatter(Language::EN_GB)),
        key_under(&bmc_intl::formatter(Language::ZH)),
        "the language words and cases what the bytes leave to the host, so it keys the layer"
    );
    let before = Translations::load(&[]).0.formatter(Language::ZH);
    let after = Translations::load(&[]).0.formatter(Language::ZH);
    assert_ne!(
        key_under(&before),
        key_under(&after),
        "a pack (re)loaded for the language may word the host's text anew"
    );
}

/// The tree's bytes and boxes are the same in both languages,
/// so a patch would find nothing to redraw.
#[test]
fn a_new_language_redraws_the_layer_of_an_unchanged_tree() {
    use crate::partition::static_layer::{
        AssetGeneration, FrameTree, MissPolicy, StaticLayerCache,
    };
    use crate::partition::subtree::host_tree_key;
    use crate::renderer::test_support::ShapingRecorder;
    use bmc_intl::Language;

    let tree = Node::Canvas {
        props: PropsData {
            width: 300.0,
            height: 100.0,
            ..PropsData::default()
        },
        touch_key: None,
        draws: vec![crate::tree::Draw::Text {
            x: 0.0,
            y: 0.0,
            text: "miami".to_owned(),
            style: transformed(TextTransform::Uppercase),
        }],
    };
    let hashes = host_tree_key(&tree).expect("BUG: the host keys the tree");
    let mut renderer = ShapingRecorder::new(FRAME_W, FRAME_H).with_static_layers();
    let mut state = WalkState::default();
    let mut cache = StaticLayerCache::new(TEST_OWNER.clone(), MissPolicy::Release);
    let mut frame_in = |language| {
        let intl = bmc_intl::formatter(language);
        let frame = FrameTree {
            patchable: true,
            ..state.layer_frame(
                &tree,
                Some(hashes.static_bytes),
                (400, 200),
                AssetGeneration::Unchanging,
                true,
                0,
                &intl,
            )
        };
        let plan = cache.plan(&mut renderer, frame);
        let mut ctx = ProcessContext {
            static_layer: cache.layer_use(plan),
            node_hashes: Some(&hashes.nodes),
            ..state.next_context(16, 0, &intl)
        };
        let (result, _) = layout_and_render(
            &tree,
            FRAME_W,
            FRAME_H,
            &mut renderer,
            &mut FrameTimings::default(),
            &mut ctx,
        )
        .expect("BUG: the tree lays out");
        cache.commit(
            &mut renderer,
            plan,
            result.static_layer,
            result.layer_nodes,
            AssetGeneration::Unchanging,
        );
        result.static_layer
    };
    let captured = crate::tree::StaticLayer::Captured { empty: false };
    assert_eq!(frame_in(Language::EN_GB), captured);
    assert_eq!(
        frame_in(Language::ZH),
        captured,
        "the node hashes don't show a language change, so it must capture the layer again"
    );
}

#[test]
fn a_relative_time_draws_in_its_case() {
    let tree = Node::RelTime {
        anchor: -90,
        format: RelTimeFormat {
            length: RelTimeLength::Long,
            segments: RelTimeSegments::Single,
            breaks: RelTimeBreaks::Anywhere,
        },
        clamp: RelTimeClamp::default(),
        style: transformed(TextTransform::Uppercase),
    };
    let drawn = record(&tree, FRAME_W, FRAME_H).paragraphs;
    assert!(
        drawn[0].text.ends_with(" AGO") && !drawn[0].text.chars().any(char::is_lowercase),
        "drew {:?}",
        drawn[0].text
    );
}
