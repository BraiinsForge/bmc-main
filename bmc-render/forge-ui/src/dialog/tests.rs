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

use bmc_ui::{Node, ViewportShape, col, interaction_keys, props, touchable};

use super::{Dialog, DialogBody, DialogSize, Viewport, is_inert};
use crate::pill_button::Emphasis;
use crate::test_support::row_props;
use crate::{PillButton, Theme};

const DECK: Viewport = rectangle(1280.0, 480.0);

const fn rectangle(width: f32, height: f32) -> Viewport {
    Viewport {
        width,
        height,
        shape: ViewportShape::Rectangular,
    }
}

fn page() -> Node {
    col(
        props!(flex: 1),
        [touchable("tile", props!(width: 100.0, height: 100.0), [])],
    )
}

fn confirmation(outside_key: Option<&'static str>) -> Dialog<'static> {
    Dialog {
        key: "confirm",
        title: Some("Delete alarm?"),
        body: DialogBody::Text("The 06:30 alarm will be removed."),
        leading: None,
        actions: vec![
            PillButton::new("Cancel", "cancel"),
            PillButton {
                emphasis: Emphasis::Filled,
                ..PillButton::new("Delete", "delete")
            },
        ],
        outside_key,
    }
}

fn layers(node: &Node) -> &[Node] {
    let Node::Column(_, layers) = node else {
        panic!("a dialog lays its layers in a column the viewport's size");
    };
    layers
}

// Keys come in walk order, and a tap answers to the region on top: the last one in that order.

#[test]
fn a_dialog_stacks_its_actions_over_the_panel_over_the_scrim_over_the_page() {
    let node = confirmation(Some("outside")).view(&Theme::default(), page(), DECK);
    assert_eq!(
        interaction_keys(&node),
        [
            "tile",
            "outside",
            "forge-ui.dialog.confirm.panel",
            "cancel",
            "delete"
        ]
    );
}

#[test]
fn without_an_outside_key_a_tap_outside_does_nothing() {
    let node = confirmation(None).view(&Theme::default(), page(), DECK);
    assert_eq!(
        interaction_keys(&node),
        [
            "tile",
            "forge-ui.dialog.confirm.scrim",
            "forge-ui.dialog.confirm.panel",
            "cancel",
            "delete"
        ]
    );
}

#[test]
fn a_dialog_over_a_dialog_lies_over_all_of_the_lower_one() {
    let theme = Theme::default();
    let editor = Dialog {
        key: "editor",
        ..confirmation(Some("editor.outside"))
    }
    .view(&theme, page(), DECK);
    let mut confirm = confirmation(Some("confirm.outside"));
    confirm.actions[0].key = "confirm.cancel";
    confirm.actions[1].key = "confirm.delete";
    let node = confirm.view(&theme, editor, DECK);
    assert_eq!(
        interaction_keys(&node),
        [
            "tile",
            "editor.outside",
            "forge-ui.dialog.editor.panel",
            "cancel",
            "delete",
            "confirm.outside",
            "forge-ui.dialog.confirm.panel",
            "confirm.cancel",
            "confirm.delete",
        ]
    );
}

/// The host keeps one region per key: a key registered twice
/// takes the second region's bounds at the first one's depth.
fn assert_no_key_twice(node: &Node) {
    let keys = interaction_keys(node);
    let repeated: Vec<_> = keys
        .iter()
        .enumerate()
        .filter(|(index, key)| keys[..*index].contains(key))
        .map(|(_, key)| key)
        .collect();
    assert!(repeated.is_empty(), "registered twice: {repeated:?}");
}

#[test]
fn a_dialog_without_an_outside_key_registers_no_key_twice() {
    assert_no_key_twice(&confirmation(None).view(&Theme::default(), page(), DECK));
}

#[test]
fn a_dialog_over_a_dialog_registers_no_key_twice() {
    let theme = Theme::default();
    let editor = Dialog {
        key: "editor",
        ..confirmation(None)
    }
    .view(&theme, page(), DECK);
    let mut confirm = confirmation(None);
    confirm.actions[0].key = "confirm.cancel";
    confirm.actions[1].key = "confirm.delete";
    assert_no_key_twice(&confirm.view(&theme, editor, DECK));
}

#[test]
fn only_a_dialogs_own_keys_are_inert() {
    let node = confirmation(Some("outside")).view(&Theme::default(), page(), DECK);
    let inert: Vec<_> = interaction_keys(&node)
        .into_iter()
        .filter(|key| is_inert(key))
        .collect();
    assert_eq!(inert, ["forge-ui.dialog.confirm.panel"]);
}

#[test]
fn a_leading_action_comes_first_in_the_row() {
    let dialog = Dialog {
        leading: Some(PillButton::new("Delete", "delete-alarm")),
        ..confirmation(None)
    };
    let node = dialog.view(&Theme::default(), page(), DECK);
    assert_eq!(
        interaction_keys(&node),
        [
            "tile",
            "forge-ui.dialog.confirm.scrim",
            "forge-ui.dialog.confirm.panel",
            "delete-alarm",
            "cancel",
            "delete"
        ]
    );
}

#[test]
fn the_scrim_leaves_the_page_at_forty_percent() {
    let node = confirmation(None).view(&Theme::default(), page(), DECK);
    let [_, Node::Canvas { props, .. }, _] = layers(&node) else {
        panic!("the page, the scrim and the panel");
    };
    let left = 255 - props.background.alpha();
    assert!(
        (f32::from(left) / 255.0 - 0.4).abs() < 1e-6,
        "the page shows through at 40 %"
    );
}

#[test]
fn a_form_keeps_its_actions_to_the_stated_width() {
    const ACTIONS_WIDTH: f32 = 464.0;
    let dialog = Dialog {
        title: None,
        body: DialogBody::Form {
            content: col(props!(), []),
            size: (952.0, 440.0),
            actions_width: ACTIONS_WIDTH,
        },
        ..confirmation(None)
    };
    let node = dialog.view(&Theme::default(), page(), DECK);
    let actions = row_props(&node)
        .into_iter()
        .find(|props| props.inset_bottom.abs() < f32::EPSILON)
        .expect("BUG: a form's actions sit at the bottom of its area");
    assert!((actions.width - ACTIONS_WIDTH).abs() < f32::EPSILON);
}

#[test]
fn the_sizes_table_picks_its_size_for_every_viewport_it_names() {
    let round = Viewport {
        width: 480.0,
        height: 480.0,
        shape: ViewportShape::Round,
    };
    let sizes = [
        ("Deck Fullscreen", DECK),
        ("Deck Large", rectangle(638.0, 480.0)),
        ("BMM101", rectangle(480.0, 320.0)),
        ("Deck Medium", rectangle(638.0, 238.0)),
        ("BFM100", round),
        ("Deck Small", rectangle(317.0, 238.0)),
        ("BMM100", rectangle(320.0, 240.0)),
    ]
    .map(|(name, viewport)| (name, DialogSize::from_viewport(viewport)));
    assert_eq!(
        sizes,
        [
            ("Deck Fullscreen", DialogSize::Regular),
            ("Deck Large", DialogSize::Regular),
            ("BMM101", DialogSize::Regular),
            ("Deck Medium", DialogSize::Compact),
            ("BFM100", DialogSize::Compact),
            ("Deck Small", DialogSize::Fill),
            ("BMM100", DialogSize::Fill),
        ]
    );
}

#[test]
fn a_fill_dialog_lies_over_the_whole_viewport() {
    let node = confirmation(None).view(&Theme::default(), page(), rectangle(317.0, 238.0));
    let [_, _, panel] = layers(&node) else {
        panic!("the page, the scrim and the panel");
    };
    let Node::Column(props, _) = panel else {
        panic!("a filling panel is laid straight over the viewport, not centred");
    };
    assert!(props.is_absolute() && props.inset_bottom.abs() < f32::EPSILON);
}

#[test]
fn a_fill_dialog_has_no_outside_to_tap() {
    let node =
        confirmation(Some("outside")).view(&Theme::default(), page(), rectangle(317.0, 238.0));
    assert!(interaction_keys(&node).iter().all(|key| key != "outside"));
}

#[test]
fn a_form_as_large_as_the_viewport_has_no_outside_to_tap() {
    let form = Dialog {
        body: DialogBody::Form {
            content: col(props!(), []),
            size: (DECK.width, DECK.height),
            actions_width: 400.0,
        },
        ..confirmation(Some("outside"))
    };
    let node = form.view(&Theme::default(), page(), DECK);
    assert!(interaction_keys(&node).iter().all(|key| key != "outside"));
}

#[test]
fn a_form_smaller_than_the_viewport_keeps_its_outside() {
    let form = Dialog {
        body: DialogBody::Form {
            content: col(props!(), []),
            size: (600.0, 400.0),
            actions_width: 400.0,
        },
        ..confirmation(Some("outside"))
    };
    let node = form.view(&Theme::default(), page(), DECK);
    assert!(interaction_keys(&node).iter().any(|key| key == "outside"));
}

#[test]
fn a_round_viewport_fits_the_panel_in_its_inscribed_square() {
    let round = Viewport {
        width: 480.0,
        height: 480.0,
        shape: ViewportShape::Round,
    };
    let node = confirmation(None).view(&Theme::default(), page(), round);
    let [_, _, Node::Center(_, panel)] = layers(&node) else {
        panic!("the page, the scrim and the centred panel");
    };
    let [Node::Column(props, _)] = panel.as_slice() else {
        panic!("one panel");
    };
    let side = 480.0 / std::f32::consts::SQRT_2;
    assert!((props.width - side).abs() < 0.01 && (props.max_height - side).abs() < 0.01);
}

#[test]
fn a_pressed_dialog_button_masks_its_ends_in_the_dialogs_colour() {
    let theme = Theme::default();
    let mut dialog = confirmation(None);
    dialog.actions[0].ripple = Some(crate::motion::RippleSample {
        x: 10.0,
        y: 10.0,
        radius: 30.0,
        opacity: 1.0,
    });
    let node = dialog.view(&theme, page(), DECK);
    assert_eq!(crate::test_support::mask_count(&node), 0);
    assert!(crate::test_support::mask_count_in(&node, theme.scheme.surface_container) > 0);
}

#[test]
fn a_control_sits_under_the_text_above_the_actions() {
    let dialog = Dialog {
        body: DialogBody::TextAndControl {
            text: "The 06:30 alarm will be removed.",
            control: touchable("keep-a-copy", props!(width: 64.0, height: 36.0), []),
        },
        ..confirmation(None)
    };
    let keys = interaction_keys(&dialog.view(&Theme::default(), page(), DECK));
    let at = |key: &str| {
        keys.iter()
            .position(|k| k == key)
            .unwrap_or_else(|| panic!("BUG: {key} is in the dialog: {keys:?}"))
    };
    assert!(at("keep-a-copy") < at("cancel"), "{keys:?}");
}

#[test]
fn a_text_and_control_dialog_sizes_its_panel_as_text_does() {
    let with_control = Dialog {
        body: DialogBody::TextAndControl {
            text: "The 06:30 alarm will be removed.",
            control: touchable("keep-a-copy", props!(), []),
        },
        ..confirmation(None)
    };
    let panel_props = |dialog: &Dialog<'_>| {
        let node = dialog.view(&Theme::default(), page(), DECK);
        let [_, _, Node::Center(_, panel)] = layers(&node) else {
            panic!("the page, the scrim and the centred panel");
        };
        let [Node::Column(props, _)] = panel.as_slice() else {
            panic!("one panel");
        };
        (props.width, props.height, props.max_height)
    };
    assert_eq!(panel_props(&with_control), panel_props(&confirmation(None)));
}

#[test]
fn a_viewport_too_short_for_a_control_fills() {
    let deck_medium = rectangle(638.0, 238.0);
    let sizes = [DECK, rectangle(480.0, 320.0), deck_medium].map(DialogSize::with_control);
    assert_eq!(
        sizes,
        [DialogSize::Regular, DialogSize::Fill, DialogSize::Fill]
    );
}

#[test]
fn a_tall_enough_compact_viewport_keeps_compact_for_a_control() {
    let round = Viewport {
        width: 480.0,
        height: 480.0,
        shape: ViewportShape::Round,
    };
    let sizes = [rectangle(420.0, 480.0), round].map(DialogSize::with_control);
    assert_eq!(sizes, [DialogSize::Compact, DialogSize::Compact]);
}
