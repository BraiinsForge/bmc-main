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
use bmc_render_keyboard::layout::{ALL_LAYOUTS, KeyboardLayout, PhoneDigit};
use bmc_render_keyboard::sound::SilentSink;
use bmc_render_keyboard::theme::{HYPERFUSE_SKIN, LLAMA_SKIN};
use bmc_render_keyboard::{
    KeyCode, KeySet, KeyboardIcons, KeyboardInput, KeyboardResult, KeyboardState, KeyboardTheme,
    KeyboardTree, MASK, letters_touch_key, multi_tap_touch_key, number_pad_touch_key,
};
use bmc_system_overlay::{FrameKind, OverlayFrame, TreeUi};
use gallery::eframe::egui::{self, Sense};
use gallery::matchers::{any, contains_substring, ends_with, not, starts_with};

scene_meta! { title: "Components / Controls / Keyboard" }

static LLAMA_THEME: std::sync::OnceLock<KeyboardTheme> = std::sync::OnceLock::new();
static HYPERFUSE_THEME: std::sync::OnceLock<KeyboardTheme> = std::sync::OnceLock::new();

/// One layout's keyboard as a host keeps it:
/// its state and the tree it renders through.
struct Stage {
    keyboard: KeyboardState,
    kind: Kind,
    tree: TreeUi,
    icons: Option<KeyboardIcons>,
}

impl Stage {
    fn new() -> Self {
        Self {
            keyboard: Kind::Text.keyboard(""),
            kind: Kind::Text,
            tree: TreeUi::new(std::time::Instant::now()),
            icons: None,
        }
    }
}

/// The constructor a stage's keyboard comes from, as the Kind knob picks it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Password,
    Number,
    Pin,
}

impl Kind {
    fn knob(ctx: &mut SceneCtx) -> Self {
        match ctx.radio("Kind", &["Text", "Password"], 0).get() {
            1 => Self::Password,
            _ => Self::Text,
        }
    }

    /// The Kind knob of the number pad's scene, offering the pad's kinds.
    fn pad_knob(ctx: &mut SceneCtx) -> Self {
        match ctx.radio("Kind", &["Number", "PIN"], 0).get() {
            1 => Self::Pin,
            _ => Self::Number,
        }
    }

    fn keyboard(self, text: &str) -> KeyboardState {
        match self {
            Self::Text => KeyboardState::for_text(text, "Device name", "Type here..."),
            Self::Password => KeyboardState::for_password(text, "Wi-Fi Password", "Type here..."),
            Self::Number => KeyboardState::for_number(text, "Port", "Digits only"),
            Self::Pin => KeyboardState::for_pin(text, "Alarm code", "Digits only"),
        }
    }
}

/// The number pad's stage, after one per layout.
/// It keeps its own text, apart from the layouts' Text knob.
const PAD_STAGE: usize = ALL_LAYOUTS.len();
/// The phone pad's stage, after the number
/// pad's, with its own text too.
const PHONE_STAGE: usize = PAD_STAGE + 1;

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
        let Some(typed) = self.stages[..PAD_STAGE]
            .iter()
            .map(|stage| stage.keyboard.text())
            .find(|typed| *typed != self.text)
            .map(str::to_owned)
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
        for stage in &mut self.stages[..PAD_STAGE] {
            if stage.keyboard.text() != text {
                stage.keyboard.set_text(&text);
            }
        }
        self.text = text;
    }
}

thread_local! {
    static STATE: RefCell<SceneState> = RefCell::new(SceneState {
        stages: (0..=PHONE_STAGE).map(|_| Stage::new()).collect(),
        audio: RodioSink::new(),
        text: String::new(),
    });
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn keyboard_frame(
    layout: &'static KeyboardLayout,
    key_set: KeySet,
    index: usize,
    sound: bool,
    theme: &'static KeyboardTheme,
    kind: Kind,
    labels: Labels,
) -> CustomInputRenderFn {
    Box::new(move |renderer, interaction, width, height, delta_ms| {
        let touch_regions = STATE.with_borrow_mut(|scene| {
            let stage = &mut scene.stages[index];
            if stage.kind != kind {
                stage.keyboard = kind.keyboard(stage.keyboard.text());
                stage.kind = kind;
            }
            labels.confirm.clone_into(&mut stage.keyboard.confirm_label);
            labels.cancel.clone_into(&mut stage.keyboard.cancel_label);
            for event in interaction.frame_events() {
                if let Some(touch) = overlay_touch(*event) {
                    stage.tree.push_touch(touch);
                }
            }
            let keyboard = KeyboardTree {
                layout,
                key_set,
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
                *state = kind.keyboard("");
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

    let kind = Kind::knob(ctx);
    let labels = Labels::knobs(ctx);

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
                keyboard_frame(layout, KeySet::Full, i, sound, theme, kind, labels.clone()),
            );
        },
    );
}

/// The US layout alone, so each of its keys is one widget
/// to a play, on a stage half the Deck's size.
#[scene]
fn typing(ctx: &mut SceneCtx, ui: &mut Ui) {
    text_knob(ctx);
    let labels = Labels::knobs(ctx);
    let kind = Kind::knob(ctx);
    ctx.custom_stage_input(
        ui,
        (640_u32, 240_u32),
        keyboard_frame(
            ALL_LAYOUTS[0],
            KeySet::Full,
            0,
            false,
            &KeyboardTheme::CARBON_DARK,
            kind,
            labels,
        ),
    );
    publish_text(ui, 0);
}

/// The number pad on a stage the BMM101's size.
#[scene]
fn number_pad(ctx: &mut SceneCtx, ui: &mut Ui) {
    let labels = Labels::knobs(ctx);
    let kind = Kind::pad_knob(ctx);
    ctx.custom_stage_input(
        ui,
        (480_u32, 320_u32),
        keyboard_frame(
            ALL_LAYOUTS[0],
            KeySet::Full,
            PAD_STAGE,
            false,
            &KeyboardTheme::CARBON_DARK,
            kind,
            labels,
        ),
    );
    publish_text(ui, PAD_STAGE);
}

/// The phone pad, typing letters by repeated
/// presses, on a stage the BMM101's size.
#[scene]
fn phone_pad(ctx: &mut SceneCtx, ui: &mut Ui) {
    let labels = Labels::knobs(ctx);
    let kind = Kind::knob(ctx);
    ctx.custom_stage_input(
        ui,
        (480_u32, 320_u32),
        keyboard_frame(
            ALL_LAYOUTS[0],
            KeySet::MultiTap,
            PHONE_STAGE,
            false,
            &KeyboardTheme::CARBON_DARK,
            kind,
            labels,
        ),
    );
    publish_text(ui, PHONE_STAGE);
}

/// What the bar's keys say, as the knobs word them.
#[derive(Clone)]
struct Labels {
    // As a screen words it, such as "Connect".
    confirm: String,
    // As a host translates it.
    cancel: String,
}

impl Labels {
    fn knobs(ctx: &mut SceneCtx) -> Self {
        Self {
            confirm: ctx.text("Confirm label", "OK").get(),
            cancel: ctx.text("Cancel label", "Cancel").get(),
        }
    }
}

const TEXT: &str = "kb::text";
const SHOWN: &str = "kb::shown";
const PENDING: &str = "kb::pending";

/// The text of the keyboard on `stage`, what its field shows of it,
/// and whether a phone pad letter is pending, as the values of a `TEXT`,
/// a `SHOWN` and a `PENDING` widget over the stage,
/// for a play to read through its own driver's tree.
///
/// The window draws on a thread other than the play's,
/// and headless plays run side by side, so no shared slot would do.
fn publish_text(ui: &Ui, stage: usize) {
    let (text, shown, pending) = STATE.with_borrow(|scene| {
        let keyboard = &scene.stages[stage].keyboard;
        (
            keyboard.text().to_owned(),
            keyboard.shown_text().into_owned(),
            keyboard.letter_pending().to_string(),
        )
    });
    for (label, value) in [(TEXT, text), (SHOWN, shown), (PENDING, pending)] {
        let id = ui.id().with(label);
        ui.interact(ui.min_rect(), id, Sense::hover());
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_role(egui::accesskit::Role::TextInput);
            node.set_label(label);
            node.set_value(value);
        });
    }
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

/// Wait for the keyboard's text to be `text`.
fn expect_typed(p: &mut Play, text: &str) -> PlayResult {
    p.expect(TEXT).to_have_value(text.to_owned())
}

/// Wait for the field to show `masks` stars, then `revealed` as typed.
fn expect_shown(p: &mut Play, masks: usize, revealed: &str) -> PlayResult {
    p.expect(SHOWN)
        .to_have_value(format!("{}{revealed}", MASK.repeat(masks)))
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
fn a_masked_field_shows_each_letter_until_the_next(p: &mut Play) -> PlayResult {
    p.set_knob("Kind", "Password");
    p.set_pace(Pace::showcase());
    p.step("type a password, each letter shown until the next", |p| {
        type_text(p, "secret")?;
        expect_typed(p, "secret")?;
        expect_shown(p, 5, "t")
    })?;
    p.step("leave it, and its last letter turns into a star", |p| {
        p.idle(120)?;
        expect_shown(p, 6, "")
    })
}

#[play(typing)]
fn the_eye_shows_a_password_and_hides_it_again(p: &mut Play) -> PlayResult {
    p.set_knob("Kind", "Password");
    p.set_pace(Pace::showcase());
    p.step("type a password, which stays masked", |p| {
        type_text(p, "secret")?;
        p.idle(120)?;
        expect_shown(p, 6, "")
    })?;
    p.step("tap the eye to read it", |p| {
        p.click("kb::show")?;
        expect_shown(p, 0, "secret")?;
        p.idle(60)
    })?;
    p.step("tap it again to mask it", |p| {
        p.click("kb::show")?;
        expect_shown(p, 6, "")
    })
}

/// Tap the number pad's key that types `code`.
fn tap_pad(p: &mut Play, code: KeyCode) -> PlayResult {
    let key = number_pad_touch_key(|on_key| on_key == code)
        .expect("BUG: the number pad has every digit and Backspace");
    p.click(key.as_str())
}

fn type_digits(p: &mut Play, digits: &str) -> PlayResult {
    for digit in digits.chars() {
        tap_pad(p, KeyCode::Char(digit))?;
    }
    Ok(())
}

/// Press the phone pad key of `digit` `times` times in quick succession.
fn press_phone(p: &mut Play, digit: PhoneDigit, times: usize) -> PlayResult {
    let key = multi_tap_touch_key(|on_key| on_key == KeyCode::MultiTap(digit))
        .expect("BUG: the phone pad has every digit");
    for _ in 0..times {
        p.click(key.as_str())?;
    }
    Ok(())
}

/// Spell `word` on the phone pad as a person would: Shift before a capital,
/// each letter by its key's presses, and a wait for the letter before
/// to be typed for good where two follow on one key.
fn type_on_phone(p: &mut Play, word: &str) -> PlayResult {
    let shift = multi_tap_touch_key(|on_key| on_key == KeyCode::Shift)
        .expect("BUG: the phone pad has a Shift key");
    let mut last_digit = None;
    for ch in word.chars() {
        let letter = ch.to_ascii_lowercase();
        let (digit, presses) = ('0'..='9')
            .filter_map(PhoneDigit::from_char)
            .find_map(|digit| {
                digit
                    .cycle()
                    .chars()
                    .position(|on_key| on_key == letter)
                    .map(|at| (digit, at + 1))
            })
            .expect("BUG: the word is spelled from the phone pad's letters");
        if last_digit == Some(digit) {
            p.expect(PENDING).to_have_value("false".to_owned())?;
        }
        if ch.is_uppercase() {
            p.click(shift.as_str())?;
        }
        press_phone(p, digit, presses)?;
        last_digit = Some(digit);
    }
    Ok(())
}

#[play(phone_pad)]
fn office_is_typed_with_a_capital_and_its_double_f_waited_out(p: &mut Play) -> PlayResult {
    p.set_pace(Pace::showcase());
    // Room for the commit's 1.5 s at the test's
    // frame time, not only the recording's.
    p.set_wait_frames(150);
    p.step(
        "type Office, waiting out the first f before the second",
        |p| {
            type_on_phone(p, "Office")?;
            expect_typed(p, "Office")
        },
    )?;
    p.step("leave it, and the e is typed for good", typed_for_good)
}

#[play(phone_pad)]
fn a_long_press_wraps_a_phone_keys_accents_onto_rows(p: &mut Play) -> PlayResult {
    // A drag slow enough to outlast the long press,
    // so the bar opens under the finger.
    p.set_pace(Pace {
        drag_frames: 45,
        ..Pace::showcase()
    });
    let two = multi_tap_touch_key(|on_key| on_key == KeyCode::MultiTap(PhoneDigit::Two))
        .expect("BUG: the phone pad has a 2");
    p.step(
        "hold 2 until its letters and accents show in rows, then slide to one",
        |p| p.drag(two.as_str(), [60.0, 0.0]),
    )?;
    p.step("let go, and the à slid to is typed", |p| {
        expect_typed(p, "à")?;
        p.idle(15)
    })
}

/// Wait for the pending phone pad letter to be typed for good,
/// then hold a beat on the field without its box.
fn typed_for_good(p: &mut Play) -> PlayResult {
    p.expect(PENDING).to_have_value("false".to_owned())?;
    p.idle(15)
}

#[play(number_pad)]
fn a_pin_is_typed_masked_and_its_slip_fixed(p: &mut Play) -> PlayResult {
    p.set_knob("Kind", "PIN");
    p.set_pace(Pace::showcase());
    p.step("type a PIN, slipping on its last digit", |p| {
        type_digits(p, "2581")?;
        expect_typed(p, "2581")?;
        expect_shown(p, 3, "1")
    })?;
    p.step("erase the slip and type the right digit", |p| {
        tap_pad(p, KeyCode::Backspace)?;
        type_digits(p, "0")?;
        expect_typed(p, "2580")?;
        expect_shown(p, 3, "0")
    })?;
    p.step("leave it, and its last digit turns into a star", |p| {
        p.idle(120)?;
        expect_shown(p, 4, "")
    })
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
