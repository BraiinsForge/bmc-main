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

use bmc_render::renderer::test_support::ShapingRecorder;
use bmc_system_overlay::{Language, Layering};

use super::*;

/// bmc's answer deadline.
const SPAN: Duration = Duration::from_secs(10);

/// The Deck panel.
const PANEL: OverlayViewport = OverlayViewport {
    width: 1_280,
    height: 480,
    shape: bmc_system_overlay::DisplayShape::Rectangular,
};

fn weather() -> Prompt {
    weather_due(Instant::now() + SPAN)
}

fn weather_due(deadline: Instant) -> Prompt {
    Prompt {
        request_id: 7,
        name: "Weather".to_owned(),
        kind: ConfirmKind::Install {
            version: "1.2.0".to_owned(),
            origin: InstallOrigin::Catalogue,
        },
        requester: "App Store".to_owned(),
        deadline,
        span: SPAN,
        offer_block: false,
    }
}

fn package_file() -> ConfirmKind {
    ConfirmKind::Install {
        version: "1.2.0".to_owned(),
        origin: InstallOrigin::PackageFile,
    }
}

fn frame(overlay: &mut InstallConfirmOverlay) {
    frame_at(overlay, Instant::now());
}

fn frame_at(overlay: &mut InstallConfirmOverlay, now: Instant) {
    #[expect(clippy::cast_precision_loss, reason = "the panel fits f32")]
    let mut recorder = ShapingRecorder::new(PANEL.width as f32, PANEL.height as f32);
    let _ = overlay.render_frame(
        &mut recorder,
        PANEL,
        &bmc_intl::formatter(Language::default()),
        OverlayFrame {
            kind: FrameKind::Fresh,
            layering: Layering::Unlayered,
            now,
        },
    );
}

fn tree(prompt: &Prompt, block: Toggle, now: Instant) -> Node {
    build_prompt_tree(
        prompt,
        block,
        PANEL,
        &bmc_intl::formatter(Language::default()),
        now,
    )
}

fn children(node: &Node) -> &[Node] {
    let (Node::Column(_, children) | Node::Row(_, children) | Node::Center(_, children)) = node
    else {
        return &[];
    };
    children
}

fn is_keyed(node: &Node, key: &str) -> bool {
    matches!(node, Node::Canvas { touch_key: Some(touch_key), .. } if touch_key == key)
}

/// The share of the Cancel pill its fill covers, `None` when it draws none.
fn cancel_fill(node: &Node) -> Option<f32> {
    let children = children(node);
    if children.iter().any(|child| is_keyed(child, CANCEL_KEY)) {
        let Some(Node::Row(_, parts)) = children.first() else {
            return None;
        };
        let Some(Node::Column(fill, _)) = parts.first() else {
            return None;
        };
        return Some(fill.flex);
    }
    children.iter().find_map(cancel_fill)
}

/// The block switch the tree draws, as its `Debug` form, to compare with one drawn alone.
fn drawn_switch(node: &Node) -> Option<String> {
    if is_keyed(node, BLOCK_KEY) {
        return Some(format!("{node:?}"));
    }
    children(node).iter().find_map(drawn_switch)
}

fn switch_at(state: Toggle) -> String {
    let switch = Switch {
        state,
        availability: Availability::Enabled,
        key: BLOCK_KEY,
    };
    format!("{:?}", switch.view(&Theme::default()))
}

/// An overlay showing [`weather`], drawn once so its buttons have bounds,
/// with an instant just after that frame and one by which it takes a tap.
fn showing() -> (InstallConfirmOverlay, Instant, Instant) {
    let mut overlay = InstallConfirmOverlay::new(Instant::now());
    overlay.show(weather());
    frame(&mut overlay);
    let drawn = Instant::now();
    (overlay, drawn, drawn + TAP_GUARD)
}

fn centre_of(overlay: &InstallConfirmOverlay, key: &str) -> (f64, f64) {
    let (x, y) = overlay
        .element_bounds(key)
        .unwrap_or_else(|| panic!("BUG: {key} is not on screen"))
        .centre();
    (f64::from(x), f64::from(y))
}

/// [`showing`], with the prompt offering to block the requester.
fn offering_a_block() -> (InstallConfirmOverlay, Instant, Instant) {
    let mut overlay = InstallConfirmOverlay::new(Instant::now());
    overlay.show(Prompt {
        offer_block: true,
        ..weather()
    });
    frame(&mut overlay);
    let drawn = Instant::now();
    (overlay, drawn, drawn + TAP_GUARD)
}

fn tap(overlay: &mut InstallConfirmOverlay, key: &str, down: Instant, up: Instant) {
    let (x, y) = centre_of(overlay, key);
    overlay.touch(TouchEvent::Down { id: 0, x, y }, down);
    overlay.touch(TouchEvent::Up { id: 0 }, up);
    frame(overlay);
}

#[test]
fn tapping_install_allows_the_install() {
    let (mut overlay, _, armed) = showing();

    tap(&mut overlay, INSTALL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::Accept { request_id: 7 }]
    );
}

#[test]
fn tapping_cancel_refuses_the_install() {
    let (mut overlay, _, armed) = showing();

    tap(&mut overlay, CANCEL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::Decline { request_id: 7 }]
    );
}

#[test]
fn an_answered_prompt_unmaps() {
    let (mut overlay, _, armed) = showing();

    tap(&mut overlay, CANCEL_KEY, armed, armed);

    assert!(!overlay.tick(armed).visible);
}

#[test]
fn a_tap_as_the_prompt_appears_answers_nothing() {
    let (mut overlay, shown, _) = showing();

    tap(&mut overlay, INSTALL_KEY, shown, shown);

    assert!(
        overlay.drain_install_confirm_requests().is_empty(),
        "a widget could time its prompt under a tap it coaxed the user into"
    );
}

#[test]
fn a_press_begun_before_the_guard_ends_answers_nothing_when_lifted() {
    let (mut overlay, shown, armed) = showing();

    tap(&mut overlay, INSTALL_KEY, shown, armed + TAP_GUARD);

    assert!(overlay.drain_install_confirm_requests().is_empty());
}

#[test]
fn a_tap_after_a_guarded_one_still_answers() {
    let (mut overlay, shown, armed) = showing();
    tap(&mut overlay, INSTALL_KEY, shown, shown);

    tap(&mut overlay, INSTALL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::Accept { request_id: 7 }]
    );
}

#[test]
fn a_withdrawn_prompt_unmaps() {
    let (mut overlay, _, armed) = showing();

    overlay.on_install_withdrawn(7);

    assert!(!overlay.tick(armed).visible);
}

#[test]
fn withdrawing_another_prompt_keeps_this_one() {
    let (mut overlay, _, _) = showing();

    overlay.on_install_withdrawn(6);

    assert_eq!(overlay.prompt().map(|prompt| prompt.request_id), Some(7));
}

#[test]
fn a_tap_before_the_prompt_is_drawn_answers_nothing() {
    let mut overlay = InstallConfirmOverlay::new(Instant::now());
    overlay.show(weather());
    let long_after = Instant::now() + TAP_GUARD * 10;

    overlay.touch(
        TouchEvent::Down {
            id: 0,
            x: 0.0,
            y: 0.0,
        },
        long_after,
    );

    assert!(
        overlay.ignoring,
        "the guard counts from the first frame, which has not been drawn"
    );
}

#[test]
fn a_tap_meant_for_the_previous_prompt_answers_nothing() {
    let (mut overlay, _, armed) = showing();
    let (x, y) = centre_of(&overlay, INSTALL_KEY);
    overlay.touch(TouchEvent::Down { id: 0, x, y }, armed);
    overlay.touch(TouchEvent::Up { id: 0 }, armed);

    overlay.show(Prompt {
        request_id: 8,
        ..weather()
    });
    frame(&mut overlay);

    assert!(overlay.drain_install_confirm_requests().is_empty());
}

#[test]
fn a_package_file_never_reads_as_coming_from_the_catalogue() {
    let intl = bmc_intl::formatter(Language::default());
    let file = Prompt {
        kind: package_file(),
        ..weather()
    };

    let body = prompt_body(&file, NAME_CHARS, &intl);

    assert!(
        body.contains("does not come from the widget catalogue"),
        "a file's name is whatever its author wrote: {body}"
    );
}

#[test]
fn the_body_names_the_widget_that_asks() {
    let body = prompt_body(
        &weather(),
        NAME_CHARS,
        &bmc_intl::formatter(Language::default()),
    );

    assert_eq!(
        body,
        "App Store asks to install Weather from the widget catalogue."
    );
}

fn removing_weather(scenes: usize) -> Prompt {
    Prompt {
        kind: ConfirmKind::Uninstall { scenes },
        ..weather()
    }
}

fn uninstall_body(scenes: usize) -> String {
    prompt_body(
        &removing_weather(scenes),
        NAME_CHARS,
        &bmc_intl::formatter(Language::default()),
    )
}

#[test]
fn an_uninstall_prompt_asks_to_remove() {
    assert_eq!(
        uninstall_body(0),
        "App Store asks to remove Weather from this Deck. This cannot be undone."
    );
}

#[test]
fn an_uninstall_prompt_counts_its_scenes() {
    assert_eq!(
        uninstall_body(2),
        "App Store asks to remove Weather from this Deck. It is on 2 scenes, which will lose it. This cannot be undone."
    );
}

#[test]
fn an_uninstall_prompt_on_one_scene_says_scene() {
    let body = uninstall_body(1);

    assert!(
        body.contains("It is on 1 scene, which will lose it."),
        "{body}"
    );
}

/// Every text the tree draws, in order.
fn texts(node: &Node) -> Vec<String> {
    let mut out = Vec::new();
    if let Node::Paragraph { spans, .. } = node {
        out.extend(spans.iter().map(|span| span.text.clone()));
    }
    out.extend(children(node).iter().flat_map(texts));
    out
}

/// The label of the pill whose touch area is keyed `key`.
fn pill_label(node: &Node, key: &str) -> Option<Vec<String>> {
    let children = children(node);
    if children.iter().any(|child| is_keyed(child, key)) {
        return Some(texts(node));
    }
    children.iter().find_map(|child| pill_label(child, key))
}

#[test]
fn an_uninstall_prompt_is_titled_by_the_removal() {
    let node = tree(&removing_weather(2), Toggle::Off, Instant::now());

    assert_eq!(
        texts(&node).first().map(String::as_str),
        Some("Remove Weather?")
    );
}

#[test]
fn an_uninstall_prompt_confirms_with_remove() {
    let node = tree(&removing_weather(2), Toggle::Off, Instant::now());

    assert_eq!(
        pill_label(&node, INSTALL_KEY),
        Some(vec!["Remove".to_owned()])
    );
}

#[test]
fn accept_on_an_uninstall_prompt_sends_accept() {
    let mut overlay = InstallConfirmOverlay::new(Instant::now());
    overlay.show(removing_weather(2));
    frame(&mut overlay);
    let armed = Instant::now() + TAP_GUARD;

    tap(&mut overlay, INSTALL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::Accept { request_id: 7 }]
    );
}

#[test]
fn a_package_file_body_names_the_widget_that_supplied_it() {
    let file = Prompt {
        kind: package_file(),
        ..weather()
    };

    let body = prompt_body(&file, NAME_CHARS, &bmc_intl::formatter(Language::default()));

    assert!(
        body.starts_with("App Store asks to install Weather from a package file"),
        "{body}"
    );
}

#[test]
fn the_cancel_fill_follows_the_deadline() {
    let t0 = Instant::now();

    let node = tree(&weather_due(t0 + SPAN), Toggle::Off, t0 + SPAN / 2);

    let share = cancel_fill(&node).expect("BUG: half the deadline has run");
    assert!((share - 0.5).abs() < 1e-3, "{share}");
}

#[test]
fn the_cancel_fill_spans_the_deadline_bmc_sent() {
    let t0 = Instant::now();
    let prompt = Prompt {
        span: Duration::from_secs(30),
        ..weather_due(t0 + Duration::from_secs(30))
    };

    let node = tree(&prompt, Toggle::Off, t0 + Duration::from_secs(15));

    let share = cancel_fill(&node).expect("BUG: half the span has run");
    assert!((share - 0.5).abs() < 1e-3, "{share}");
}

#[test]
fn a_prompt_replayed_with_no_time_left_shows_cancel_full() {
    let t0 = Instant::now();
    let prompt = Prompt::received(
        InstallRequested {
            request_id: 7,
            name: "Weather".to_owned(),
            kind: ConfirmKind::Install {
                version: "1.2.0".to_owned(),
                origin: InstallOrigin::Catalogue,
            },
            requester: "App Store".to_owned(),
            timeout: Duration::ZERO,
            span: SPAN,
            offer_block: false,
        },
        t0,
    );

    let node = tree(&prompt, Toggle::Off, t0);

    assert_eq!(cancel_fill(&node), Some(1.0));
}

/// An overlay showing [`weather`] due a whole span after `t0`, its first frame drawn at `t0`.
fn drawn_at(t0: Instant) -> InstallConfirmOverlay {
    let mut overlay = InstallConfirmOverlay::new(t0);
    overlay.show(weather_due(t0 + SPAN));
    let _ = overlay.tick(t0);
    frame_at(&mut overlay, t0);
    overlay
}

#[test]
fn a_tick_just_after_a_frame_draws_nothing() {
    let t0 = Instant::now();
    let mut overlay = drawn_at(t0);

    let tick = overlay.tick(t0 + Duration::from_millis(1));

    assert!(
        !tick.wants_render,
        "the host ticks on every wake; the fill moves only every FILL_STEP"
    );
}

#[test]
fn the_overlay_wakes_for_the_next_fill_step() {
    let t0 = Instant::now();
    let mut overlay = drawn_at(t0);

    let tick = overlay.tick(t0 + Duration::from_millis(1));

    assert_eq!(tick.next_wake, Some(t0 + FILL_STEP));
}

#[test]
fn a_tick_a_fill_step_after_a_frame_redraws() {
    let t0 = Instant::now();
    let mut overlay = drawn_at(t0);

    let tick = overlay.tick(t0 + FILL_STEP);

    assert!(tick.wants_render);
}

#[test]
fn the_overlay_answers_nothing_when_the_deadline_passes() {
    let t0 = Instant::now();
    let mut overlay = InstallConfirmOverlay::new(t0);
    overlay.show(weather_due(t0 + SPAN));
    let past = t0 + SPAN + Duration::from_secs(1);

    frame_at(&mut overlay, past);
    let tick = overlay.tick(past);

    assert!(
        overlay.drain_install_confirm_requests().is_empty() && tick.visible,
        "bmc times the prompt out and withdraws it"
    );
}

#[test]
fn a_full_fill_stops_the_redraws() {
    let t0 = Instant::now();
    let mut overlay = InstallConfirmOverlay::new(t0);
    overlay.show(weather_due(t0));
    let _ = overlay.tick(t0);
    frame_at(&mut overlay, t0);

    let tick = overlay.tick(t0);

    assert!(!tick.wants_render && tick.next_wake.is_none());
}

#[test]
fn the_block_switch_is_absent_unless_offered() {
    let node = tree(&weather(), Toggle::Off, Instant::now());

    assert_eq!(drawn_switch(&node), None);
}

#[test]
fn an_offered_block_switch_starts_off() {
    let prompt = Prompt {
        offer_block: true,
        ..weather()
    };

    let node = tree(&prompt, Toggle::Off, Instant::now());

    assert_eq!(drawn_switch(&node), Some(switch_at(Toggle::Off)));
}

#[test]
fn tapping_the_switch_turns_it_on() {
    let (mut overlay, _, armed) = offering_a_block();

    tap(&mut overlay, BLOCK_KEY, armed, armed);

    assert_eq!(overlay.block, Toggle::On);
}

#[test]
fn cancel_with_the_switch_on_sends_decline_and_block() {
    let (mut overlay, _, armed) = offering_a_block();
    tap(&mut overlay, BLOCK_KEY, armed, armed);

    tap(&mut overlay, CANCEL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::DeclineAndBlock { request_id: 7 }]
    );
}

#[test]
fn cancel_with_the_switch_off_sends_decline() {
    let (mut overlay, _, armed) = offering_a_block();

    tap(&mut overlay, CANCEL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::Decline { request_id: 7 }]
    );
}

#[test]
fn install_ignores_the_switch() {
    let (mut overlay, _, armed) = offering_a_block();
    tap(&mut overlay, BLOCK_KEY, armed, armed);

    tap(&mut overlay, INSTALL_KEY, armed, armed);

    assert_eq!(
        overlay.drain_install_confirm_requests(),
        vec![InstallConfirmRequest::Accept { request_id: 7 }]
    );
}

#[test]
fn the_switch_obeys_the_tap_guard() {
    let (mut overlay, shown, _) = offering_a_block();

    tap(&mut overlay, BLOCK_KEY, shown, shown);

    assert_eq!(overlay.block, Toggle::Off);
}

#[test]
fn a_new_prompt_starts_with_the_switch_off() {
    let (mut overlay, _, armed) = offering_a_block();
    tap(&mut overlay, BLOCK_KEY, armed, armed);

    overlay.show(Prompt {
        request_id: 8,
        offer_block: true,
        ..weather()
    });

    assert_eq!(overlay.block, Toggle::Off);
}

#[test]
fn a_name_of_the_limit_is_shown_whole() {
    let name = "a".repeat(NAME_CHARS);

    assert_eq!(shown_name(&name, NAME_CHARS), name);
}

#[test]
fn a_longer_name_is_cut_to_the_limit_and_an_ellipsis() {
    let name = "a".repeat(NAME_CHARS + 1);

    assert_eq!(
        shown_name(&name, NAME_CHARS),
        format!("{}…", "a".repeat(NAME_CHARS))
    );
}

#[test]
fn a_name_is_cut_by_characters_not_bytes() {
    let name = "é".repeat(NAME_CHARS + 1);

    assert_eq!(
        shown_name(&name, NAME_CHARS),
        format!("{}…", "é".repeat(NAME_CHARS))
    );
}

#[test]
fn a_cut_never_splits_an_accent_from_its_letter() {
    let name = format!("{}e\u{301}b", "a".repeat(NAME_CHARS - 1));

    assert_eq!(
        shown_name(&name, NAME_CHARS),
        format!("{}…", "a".repeat(NAME_CHARS - 1))
    );
}

#[test]
fn a_line_break_in_a_name_reads_as_a_space() {
    assert_eq!(shown_name("App\nStore\t2", NAME_CHARS), "App Store 2");
}

#[test]
fn a_name_cannot_reorder_the_text_around_it() {
    assert_eq!(
        shown_name("\u{202E}erotS\u{2066} ppA\u{2069}\u{202C}", NAME_CHARS),
        "erotS ppA"
    );
}

#[test]
fn the_prompt_shows_a_long_requester_cut_short() {
    let prompt = Prompt {
        requester: "R".repeat(50),
        ..weather()
    };

    let body = prompt_body(
        &prompt,
        NAME_CHARS,
        &bmc_intl::formatter(Language::default()),
    );

    assert!(
        body.starts_with(&format!("{}… asks", "R".repeat(NAME_CHARS))),
        "{body}"
    );
}

/// Taps the block switch's label, at the far end of its row from the switch.
fn tap_label(overlay: &mut InstallConfirmOverlay, at: Instant) {
    let row = overlay
        .element_bounds(BLOCK_ROW_KEY)
        .expect("BUG: the prompt offers a block");
    let (x, y) = (row.x + row.w - 4.0, row.y + row.h / 2.0);
    overlay.touch(
        TouchEvent::Down {
            id: 0,
            x: f64::from(x),
            y: f64::from(y),
        },
        at,
    );
    overlay.touch(TouchEvent::Up { id: 0 }, at);
    frame(overlay);
}

#[test]
fn tapping_the_label_turns_the_switch_on() {
    let (mut overlay, _, armed) = offering_a_block();

    tap_label(&mut overlay, armed);

    assert_eq!(overlay.block, Toggle::On);
}

#[test]
fn the_label_obeys_the_tap_guard() {
    let (mut overlay, shown, _) = offering_a_block();

    tap_label(&mut overlay, shown);

    assert_eq!(overlay.block, Toggle::Off);
}

fn viewport_of(width: f32, height: f32) -> Viewport {
    Viewport {
        width,
        height,
        shape: ViewportShape::Rectangular,
    }
}

#[test]
fn a_small_panel_shows_shorter_names() {
    assert_eq!(name_chars(viewport_of(480.0, 320.0)), SMALL_NAME_CHARS);
}

#[test]
fn the_deck_shows_names_whole_up_to_the_limit() {
    assert_eq!(name_chars(viewport_of(1_280.0, 480.0)), NAME_CHARS);
}

/// The BMM101's panel, the smallest a prompt shows on.
const SMALL_PANEL: OverlayViewport = OverlayViewport {
    width: 480,
    height: 320,
    shape: bmc_system_overlay::DisplayShape::Rectangular,
};

/// How far the confirm pill's bottom edge lies above the small panel's,
/// for a prompt of `kind` with names longer than any limit.
fn room_below_the_actions(kind: ConfirmKind, offer_block: bool) -> f32 {
    let mut overlay = InstallConfirmOverlay::new(Instant::now());
    overlay.show(Prompt {
        name: "Weather Forecast and Radar with Hourly Detail Plus".to_owned(),
        requester: "The Community Widget Exchange for Deck Owners 2026".to_owned(),
        kind,
        offer_block,
        ..weather()
    });
    #[expect(clippy::cast_precision_loss, reason = "the panel fits f32")]
    let mut recorder = ShapingRecorder::new(SMALL_PANEL.width as f32, SMALL_PANEL.height as f32);
    let _ = overlay.render_frame(
        &mut recorder,
        SMALL_PANEL,
        &bmc_intl::formatter(Language::default()),
        OverlayFrame {
            kind: FrameKind::Fresh,
            layering: Layering::Unlayered,
            now: Instant::now(),
        },
    );
    let install = overlay
        .element_bounds(INSTALL_KEY)
        .expect("BUG: the prompt draws Install");
    #[expect(clippy::cast_precision_loss, reason = "the panel fits f32")]
    let panel_height = SMALL_PANEL.height as f32;
    panel_height - (install.y + install.h)
}

/// Clear space a finger needs below the actions on the panel's edge.
const ROOM_BELOW_THE_ACTIONS: f32 = 12.0;

#[test]
fn the_actions_stay_on_a_small_panel_with_the_block_offered() {
    let room = room_below_the_actions(package_file(), true);

    assert!(room >= ROOM_BELOW_THE_ACTIONS, "{room} px below Install");
}

#[test]
fn the_actions_stay_on_a_small_panel_without_the_block() {
    let room = room_below_the_actions(package_file(), false);

    assert!(room >= ROOM_BELOW_THE_ACTIONS, "{room} px below Install");
}

#[test]
fn the_uninstall_prompt_keeps_its_actions_on_the_bmm101() {
    let room = room_below_the_actions(ConfirmKind::Uninstall { scenes: 3 }, true);

    assert!(room >= ROOM_BELOW_THE_ACTIONS, "{room} px below Remove");
}
