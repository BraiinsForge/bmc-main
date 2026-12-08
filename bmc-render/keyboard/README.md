# bmc-render-keyboard

Modal on-screen keyboard, built as a `bmc-render` node tree the host renders. Tap-based text input with multiple layouts
(QWERTY, QWERTZ, AZERTY, Nordic); layout data derived from AOSP LatinIME (Apache 2.0), keypress sounds taken from AOSP
`frameworks/base` (Apache 2.0, see `assets/sounds/LICENSE-AOSP`). When active the keyboard takes over the entire screen,
and the host receives the completed string.

## Usage

The host owns a `TreeUi` (`bmc-system-overlay`), feeds it the touches, and renders the keyboard's tree through it:

```rust
use bmc_render_keyboard::layout::QWERTY_US;
use bmc_render_keyboard::sound::SilentSink;
use bmc_render_keyboard::{
    KeySet, KeyboardIcons, KeyboardInput, KeyboardResult, KeyboardState, KeyboardTheme,
    KeyboardTree,
};

let mut state = KeyboardState::for_password("", "Wi-Fi Password", "");
let keyboard = KeyboardTree {
    layout: &QWERTY_US,
    key_set: KeySet::Full,
    theme: &KeyboardTheme::CARBON_DARK,
    icons: KeyboardIcons::register(&mut renderer),
    width,
    height,
};
// Per frame: act on the touches first, so the frame built next already shows them.
let touches = tree.resolve_input();
let input = KeyboardInput {
    click: touches.click.as_ref().map(|(key, hit)| (key.as_str(), *hit)),
    held: touches.held.as_ref().map(|(key, hit)| (key.as_str(), *hit)),
    strokes: &touches.strokes,
};
let applied = keyboard.apply_at(&mut state, input, now, &mut SilentSink, &mut renderer);
match applied.result {
    KeyboardResult::Editing => {}
    KeyboardResult::Confirmed(text) => { /* commit */ }
    KeyboardResult::Cancelled => { /* dismiss */ }
}
// A frame after a change builds the tree rather than replaying the one on screen.
if applied.redraw {
    overlay_frame.kind = FrameKind::Fresh;
}
let held = touches.held.map(|(key, _)| key);
tree.render(overlay_frame, size, &mut renderer, &intl, || {
    keyboard.build(&state, held.as_deref())
})?;
// The next frame comes due by `applied.next_change_in_ms`.
//
// Every finger move must bring a frame too:
// it alone moves the long-press bar's selection.
```

## Public API

- `KeyboardState` — persistent session state (text, cursor, layer, shift, symbols page, clock), read and replaced by the
  host through `text` and `set_text`, and the bar's wording: `with_confirm_label` ("OK" by default) and
  `with_cancel_label` ("Cancel" by default) let the host translate them. Its constructor names what it types, and that
  decides the rest: `for_text` confirms from the Enter slot, `for_password` masks the field with `MASK`, and
  `for_number` and `for_pin` type on the number pad, the PIN masked.
- `KeyboardTree` — builds the keyboard's node tree and folds the touches into the state before each build. Its `KeySet`
  picks the keys a text kind types on: the full layout, or the multi-tap phone pad a small screen gets.
- `KeyboardInput` — a frame's click, held key and strokes, resolved against the keys on screen.
- `letters_touch_key`, `number_pad_touch_key`, `multi_tap_touch_key` — a key's touch key, for driving the keyboard by
  touch from a test or a gallery play.
- `Applied` — what `apply` or `apply_at` made of them: the `KeyboardResult`, whether the tree must be built again, and
  how long until the keyboard next changes on its own. `apply_at` times the frame from the last one, and `apply` takes
  the time that passed.
- `KeyboardIcons` — the key icons, registered with the renderer ahead of the builds.
- `KeyboardResult` — `Editing` / `Confirmed(String)` / `Cancelled`.
- `KeyboardTheme`, `KeyDefaults`, `KeyOverride`, `KeyStyle`, `InputStyle`, `PopupStyle` — skinning surface.
- `AudioSink` + `SilentSink`, `SoundTag`, `KeySound` — host-provided audio playback.
- `KeyboardLayout`, `LayerId`, `Key`, `KeyCode`, `layout::PhoneDigit` — layout types.

## Theming & skinning

Per-key style resolves through a cascade: explicit `KeyOverride` → group default (letter / number / function / action) →
palette lookup. `KeyOverride::Char` matches case-insensitively for ASCII letters only; non-ASCII chars compare exactly.
Skin assets bind through `Renderer::register_icon`/`register_font` by stable \[`SoundTag`\]-style string keys.

See [`docs/devlogs/BDK-296-keyboard/keyboard-skinning.md`](../../docs/devlogs/BDK-296-keyboard/keyboard-skinning.md) for
the design rationale and the font-fallback / theme cascade history.

## Layouts

Layouts are compiled from AOSP LatinIME XML at build time. The pipeline unconditionally surfaces the number row and
dedups the AOSP super/subscript keys that the Deck's small grid can't usefully render. Popup keys (long-press
alternates) are resolved at compile time and shifted into the variants the runtime renders.

See [`docs/devlogs/BDK-296-keyboard/layout-update.md`](../../docs/devlogs/BDK-296-keyboard/layout-update.md) for the XML
pipeline and the popup/dedup decisions.

## Device integration

A system overlay embeds the keyboard in its own layer surface, as device-info does for the Wi-Fi password, and routes
its touches to it while it is open. Text entry for widgets is not built yet: a widget cannot open the keyboard.

## Assumptions

Single-touch hardware (the Deck). `LongPressState` keys transitions off `(row, col)` rather than a touch identifier — on
multi-touch a lift-and-retouch on a different key could abort `Waiting` based on a stale signal. Revisit if the keyboard
ever ships on multi-touch hardware.
