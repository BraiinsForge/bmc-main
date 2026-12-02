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

use std::cell::RefCell;

use bmc_gallery::prelude::*;
use bmc_render_keyboard::layout::{ALL_LAYOUTS, KeyboardLayout};
use bmc_render_keyboard::sound::SilentSink;
use bmc_render_keyboard::theme::{HYPERFUSE_SKIN, LLAMA_SKIN};
use bmc_render_keyboard::{
    EnterBehavior, KeyCode, KeyboardIcons, KeyboardInput, KeyboardResult, KeyboardState,
    KeyboardTheme, KeyboardTree, letters_touch_key,
};
use bmc_system_overlay::{FrameKind, OverlayFrame, TouchEvent, TreeUi};
use gallery::eframe::egui::{self, Sense};
use gallery::matchers::{any, contains_substring, ends_with, not, starts_with};

scene_meta! { title: "Components / Controls / Keyboard" }

static LLAMA_THEME: std::sync::OnceLock<KeyboardTheme> = std::sync::OnceLock::new();
static HYPERFUSE_THEME: std::sync::OnceLock<KeyboardTheme> = std::sync::OnceLock::new();

/// One layout's keyboard as a host keeps it:
/// its state and the tree it renders through.
struct Stage {
    keyboard: KeyboardState,
    tree: TreeUi,
    icons: Option<KeyboardIcons>,
}

impl Stage {
    fn new() -> Self {
        Self {
            keyboard: fresh_keyboard(EnterBehavior::Confirm),
            tree: TreeUi::new(std::time::Instant::now()),
            icons: None,
        }
    }
}

struct SceneState {
    stages: Vec<Stage>,
    audio: RodioSink,
    // The text the knob and every keyboard last agreed on.
    text: String,
}

impl SceneState {
    /// Bring every keyboard and the knob to one text:
    /// the knob's when it was edited, else what a keyboard typed.
    fn sync_text(&mut self, knob: &Knob<String>) {
        let value = knob.get();
        if value != self.text {
            self.agree_on(value);
            return;
        }
        let Some(typed) = self
            .stages
            .iter()
            .map(|stage| &stage.keyboard.text)
            .find(|typed| **typed != self.text)
            .cloned()
        else {
            return;
        };
        // Agreed on only once the knob holds it: a running play's knob refuses the write,
        // and the old value it keeps would read as an edit next frame, wiping what was typed.
        if knob.set(typed.clone()) {
            self.agree_on(typed);
        }
    }

    fn agree_on(&mut self, text: String) {
        for stage in &mut self.stages {
            if stage.keyboard.text != text {
                stage.keyboard.text.clone_from(&text);
                stage.keyboard.cursor = text.len();
            }
        }
        self.text = text;
    }
}

thread_local! {
    static STATE: RefCell<SceneState> = RefCell::new(SceneState {
        stages: ALL_LAYOUTS.iter().map(|_| Stage::new()).collect(),
        audio: RodioSink::new(),
        text: String::new(),
    });
}

fn fresh_keyboard(enter: EnterBehavior) -> KeyboardState {
    KeyboardState::new("", "Wi-Fi Password", "Type here...").with_enter(enter)
}

fn overlay_touch(event: bmc_render::interaction::TouchEvent) -> Option<TouchEvent> {
    use bmc_render::interaction::TouchEvent as Pointer;
    Some(match event {
        Pointer::Down { x, y } => TouchEvent::Down {
            id: 0,
            x: f64::from(x),
            y: f64::from(y),
        },
        Pointer::Move { x, y } => TouchEvent::Motion {
            id: 0,
            x: f64::from(x),
            y: f64::from(y),
        },
        Pointer::Up => TouchEvent::Up { id: 0 },
        Pointer::Cancel => TouchEvent::Cancel,
        Pointer::Scroll { .. } => return None,
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn keyboard_frame(
    layout: &'static KeyboardLayout,
    index: usize,
    sound: bool,
    theme: &'static KeyboardTheme,
    enter: EnterBehavior,
    confirm_label: String,
    cancel_label: String,
) -> CustomInputRenderFn {
    Box::new(move |renderer, interaction, width, height, delta_ms| {
        let touch_regions = STATE.with_borrow_mut(|scene| {
            let stage = &mut scene.stages[index];
            stage.keyboard.enter_behavior = enter;
            confirm_label.clone_into(&mut stage.keyboard.confirm_label);
            cancel_label.clone_into(&mut stage.keyboard.cancel_label);
            for event in interaction.frame_events() {
                if let Some(touch) = overlay_touch(*event) {
                    stage.tree.push_touch(touch);
                }
            }
            let keyboard = KeyboardTree {
                layout,
                theme,
                icons: *stage
                    .icons
                    .get_or_insert_with(|| KeyboardIcons::register(renderer)),
                width,
                height,
            };
            let Stage {
                keyboard: state,
                tree,
                ..
            } = stage;
            // Acted on before the build, so the frame
            // that takes a touch already shows it.
            let touches = tree.resolve_input();
            if let Some((key, _)) = &touches.click {
                action(key);
            }
            let input = KeyboardInput {
                click: touches
                    .click
                    .as_ref()
                    .map(|(key, hit)| (key.as_str(), *hit)),
                held: touches.held.as_ref().map(|(key, hit)| (key.as_str(), *hit)),
                strokes: &touches.strokes,
            };
            let mut silent = SilentSink;
            let audio: &mut dyn bmc_render_keyboard::AudioSink =
                if sound { &mut scene.audio } else { &mut silent };
            if !matches!(
                keyboard
                    .apply(state, input, delta_ms, audio, renderer)
                    .result,
                KeyboardResult::Editing
            ) {
                *state = fresh_keyboard(enter);
            }
            let build = || keyboard.build(state, input.held.map(|(key, _)| key));
            if let Err(err) = tree.render(
                OverlayFrame::unlayered(FrameKind::Fresh),
                (width as u32, height as u32),
                renderer,
                &intl(),
                build,
            ) {
                eprintln!("keyboard tree render failed: {err}");
            }
            tree.touch_regions()
                .map(|(key, rect)| (key.to_owned(), rect))
                .collect()
        });
        CustomFrame {
            // The cursor fades, and a released key's highlight with it.
            animating: true,
            touch_regions,
        }
    })
}

#[scene(default)]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a 0..=1 slider interpolated between two positive device sizes"
)]
fn layouts(ctx: &mut SceneCtx, ui: &mut Ui) {
    text_knob(ctx);
    let sound = ctx.toggle("Sound", true).get();
    let size = ctx.slider("Size", 0.4, 0.0, 1.0, 0.01).get();

    let theme: &'static KeyboardTheme = match ctx
        .radio("Theme", &["Dark", "Light", "Llama", "Hyperfuse"], 0)
        .get()
    {
        1 => &KeyboardTheme::CARBON_LIGHT,
        2 => LLAMA_THEME.get_or_init(|| KeyboardTheme::from_skin(&LLAMA_SKIN)),
        3 => HYPERFUSE_THEME.get_or_init(|| KeyboardTheme::from_skin(&HYPERFUSE_SKIN)),
        _ => &KeyboardTheme::CARBON_DARK,
    };

    let enter = match ctx.radio("Enter", &["Confirm", "Newline"], 0).get() {
        1 => EnterBehavior::InsertNewline,
        _ => EnterBehavior::Confirm,
    };
    let confirm_label = confirm_label_knob(ctx);
    let cancel_label = cancel_label_knob(ctx);

    let w = (300.0 + size * (1_280.0 - 300.0)) as u32;
    let h = (150.0 + size * (480.0 - 150.0)) as u32;

    #[expect(
        clippy::cast_precision_loss,
        reason = "a stage is at most 1280 px wide"
    )]
    let stage_w = w as f32;
    ctx.wrapping_flow_with(
        ui,
        ALL_LAYOUTS.iter().enumerate(),
        |_| stage_w,
        |ctx, ui, (i, layout)| {
            ui.heading(layout.name);
            ui.label(layout.variant);
            ctx.custom_stage_input(
                ui,
                (w, h),
                keyboard_frame(
                    layout,
                    i,
                    sound,
                    theme,
                    enter,
                    confirm_label.clone(),
                    cancel_label.clone(),
                ),
            );
        },
    );
}

/// The US layout alone, so each of its keys is one widget
/// to a play, on a stage half the Deck's size.
#[scene]
fn typing(ctx: &mut SceneCtx, ui: &mut Ui) {
    text_knob(ctx);
    let confirm_label = confirm_label_knob(ctx);
    let cancel_label = cancel_label_knob(ctx);
    ctx.custom_stage_input(
        ui,
        (640_u32, 240_u32),
        keyboard_frame(
            ALL_LAYOUTS[0],
            0,
            false,
            &KeyboardTheme::CARBON_DARK,
            EnterBehavior::Confirm,
            confirm_label,
            cancel_label,
        ),
    );
    publish_text(ui);
}

/// What the confirm key says, as a screen words it, such as "Connect".
fn confirm_label_knob(ctx: &mut SceneCtx) -> String {
    ctx.text("Confirm label", "OK").get()
}

/// What the cancel key says, as a host translates it.
fn cancel_label_knob(ctx: &mut SceneCtx) -> String {
    ctx.text("Cancel label", "Cancel").get()
}

const TEXT: &str = "kb::text";

/// The US keyboard's text, as the value of a `TEXT` widget
/// over the stage, for a play to read through its own driver's tree.
///
/// The window draws on a thread other than the play's,
/// and headless plays run side by side, so no shared slot would do.
fn publish_text(ui: &Ui) {
    let id = ui.id().with(TEXT);
    ui.interact(ui.min_rect(), id, Sense::hover());
    let text = STATE.with_borrow(|scene| scene.stages[0].keyboard.text.clone());
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(egui::accesskit::Role::TextInput);
        node.set_label(TEXT);
        node.set_value(text);
    });
}

/// The Text knob, kept in step with every keyboard's text.
fn text_knob(ctx: &mut SceneCtx) {
    let text = ctx.text("Text", "");
    STATE.with_borrow_mut(|scene| scene.sync_text(&text));
}

/// Tap the key on the US layout's letters that types `code`.
fn tap(p: &mut Play, code: KeyCode) -> PlayResult {
    let key = letters_touch_key(ALL_LAYOUTS[0], |on_key| on_key == code)
        .expect("BUG: the US letters have every lowercase letter, Shift, Space and Backspace");
    p.click(key.as_str())
}

/// Tap out `text` as a person would, a capital by Shift and then its letter.
fn type_text(p: &mut Play, text: &str) -> PlayResult {
    for ch in text.chars() {
        if ch == ' ' {
            tap(p, KeyCode::Space)?;
        } else if ch.is_uppercase() {
            tap(p, KeyCode::Shift)?;
            tap(p, KeyCode::Char(ch.to_ascii_lowercase()))?;
        } else {
            tap(p, KeyCode::Char(ch))?;
        }
    }
    Ok(())
}

fn erase(p: &mut Play, chars: usize) -> PlayResult {
    repeat(p, KeyCode::Backspace, chars)
}

fn repeat(p: &mut Play, code: KeyCode, times: usize) -> PlayResult {
    for _ in 0..times {
        tap(p, code)?;
    }
    Ok(())
}

/// Wait for the US keyboard to show `text`.
fn expect_typed(p: &mut Play, text: &str) -> PlayResult {
    p.expect(TEXT).to_have_value(text.to_owned())
}

#[play(typing)]
fn types_a_sentence_and_fixes_its_slips(p: &mut Play) -> PlayResult {
    p.step("slip on ipsum and dolor without noticing the first", |p| {
        type_text(p, "Lorem ipsun dolar")?;
        expect_typed(p, "Lorem ipsun dolar")
    })?;
    p.step("fix dolor and slip on amet", |p| {
        erase(p, 2)?;
        type_text(p, "or sit amwt")?;
        expect_typed(p, "Lorem ipsun dolor sit amwt")
    })?;
    p.step("fix amet", |p| {
        erase(p, 2)?;
        type_text(p, "et")?;
        expect_typed(p, "Lorem ipsun dolor sit amet")
    })?;
    p.step("go back to ipsum and fix it in place", |p| {
        repeat(p, KeyCode::CursorLeft, " dolor sit amet".len())?;
        erase(p, 1)?;
        type_text(p, "m")?;
        expect_typed(p, "Lorem ipsum dolor sit amet")
    })?;
    p.step("go on to the end and finish the sentence", |p| {
        repeat(p, KeyCode::CursorRight, " dolor sit amet".len())?;
        type_text(p, ".")?;
        expect_typed(p, "Lorem ipsum dolor sit amet.")
    })
}

const FIELD: &str = "kb::field";

/// Longer than the field, so a tap on its middle lands
/// mid-text, and without the `x` the tap play looks for.
fn long_text() -> String {
    "correct horse battery staple ".repeat(3)
}

#[play(typing)]
fn a_tap_on_the_field_types_where_it_lands(p: &mut Play) -> PlayResult {
    p.set_knob("Text", long_text());
    p.step("the text comes in from the knob", |p| {
        expect_typed(p, &long_text())
    })?;
    p.step("tap the field's middle and type there", |p| {
        p.click(FIELD)?;
        type_text(p, "x")?;
        p.expect(TEXT).to_have_value(contains_substring("x"))?;
        p.expect(TEXT)
            .to_have_value(not(any![starts_with("x"), ends_with("x")]))
    })
}

#[play(typing)]
fn a_pan_lift_leaves_the_cursor(p: &mut Play) -> PlayResult {
    p.set_knob("Text", long_text());
    p.step("the text comes in from the knob", |p| {
        expect_typed(p, &long_text())
    })?;
    p.step("pan the text, lifting inside the field", |p| {
        p.drag(FIELD, [150.0, 0.0])
    })?;
    p.step("type, which still goes in at the end", |p| {
        type_text(p, "y")?;
        expect_typed(p, &format!("{}y", long_text()))
    })
}

#[play(typing)]
fn the_thumb_drags_the_cursor_to_the_end(p: &mut Play) -> PlayResult {
    p.set_knob("Text", long_text());
    p.step("the text comes in from the knob", |p| {
        expect_typed(p, &long_text())
    })?;
    p.step(
        "tap the field's middle, then drag the thumb past the text",
        |p| {
            p.click(FIELD)?;
            p.drag("kb::thumb", [300.0, 0.0])
        },
    )?;
    p.step("type, which goes in where the thumb left the cursor", |p| {
        type_text(p, "z")?;
        expect_typed(p, &format!("{}z", long_text()))
    })
}
