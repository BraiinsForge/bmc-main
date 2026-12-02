# bmc-render-keyboard

Modal on-screen keyboard, built as a `bmc-render` node tree the host renders. Tap-based text input with multiple layouts
(QWERTY, QWERTZ, AZERTY, Nordic); layout data derived from AOSP LatinIME (Apache 2.0), keypress sounds taken from AOSP
`frameworks/base` (Apache 2.0, see `assets/sounds/LICENSE-AOSP`). When active the keyboard takes over the entire screen
— widgets request text input and receive the completed string, they never see the keyboard UI.

## Usage

The host owns a `TreeUi` (`bmc-system-overlay`), feeds it the touches, and renders the keyboard's tree through it:

```rust
use bmc_render_keyboard::layout::QWERTY_US;
use bmc_render_keyboard::sound::SilentSink;
use bmc_render_keyboard::{
    EnterBehavior, KeyboardIcons, KeyboardInput, KeyboardResult, KeyboardState, KeyboardTheme,
    KeyboardTree,
};

let mut state = KeyboardState::new("", "Wi-Fi Password", "")
    .with_enter(EnterBehavior::Confirm);
let keyboard = KeyboardTree {
    layout: &QWERTY_US,
    theme: &KeyboardTheme::CARBON_DARK,
    icons: KeyboardIcons::register(&mut renderer),
    width,
    height,
};
// Per frame: act on the touches first, so the frame built next already shows them.
let touches = tree.resolve_input();
let input = KeyboardInput {
    click: touches.click.as_ref().map(|(key, _)| key.as_str()),
    held: touches.held.as_ref().map(|(key, hit)| (key.as_str(), *hit)),
};
let applied = keyboard.apply(&mut state, input, delta_ms, &mut SilentSink);
match applied.result {
    KeyboardResult::Editing => {}
    KeyboardResult::Confirmed(text) => { /* commit */ }
    KeyboardResult::Cancelled => { /* dismiss */ }
}
tree.render(overlay_frame, size, &mut renderer, &intl, || {
    keyboard.build(&state, input.held.map(|(key, _)| key))
})?;
// The next frame builds the tree rather than replaying it when `applied.redraw`
// or `KeyboardTree::needs_rebuild` says so.
```

## Public API

- `KeyboardState` — persistent session state (text, cursor, layer, shift, symbols page, clock), and the bar's wording:
  `with_confirm_label` ("OK" by default) and `with_cancel_label` ("Cancel" by default) let the host translate them.
- `Shift` (off, one letter, locked) and `SymbolsPage` — the two states that pick a layer's page.
- `KeyboardTree` — builds the keyboard's node tree and folds the touches into the state before each build.
- `KeyboardInput` — a frame's click and held key, resolved against the keys on screen.
- `Applied` — what `apply` made of them: the `KeyboardResult`, and whether the tree must be built again.
- `KeyboardIcons` — the key icons, registered with the renderer ahead of the builds.
- `KeyboardResult` — `Editing` / `Confirmed(String)` / `Cancelled`.
- `EnterBehavior` — `Confirm` (default, the Enter slot is the confirm key) / `InsertNewline`.
- `KeyboardTheme`, `KeyDefaults`, `KeyOverride`, `KeyStyle`, `InputStyle`, `PopupStyle` — skinning surface.
- `AudioSink` + `SilentSink`, `SoundTag`, `KeySound` — host-provided audio playback.
- `KeyboardLayout`, `LayerId`, `Key`, `KeyCode` — layout types.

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

## Device integration (open work, tracked under BDK-296)

- **D1 — GL context sharing.** Compositor uses Smithay's `GlesRenderer`; the keyboard needs `FemtoVgRenderer`. Plan:
  build a `FemtoVgRenderer` in the compositor thread sharing the same EGL context, render to an offscreen target via
  `begin_frame_to_image()`, composite as a texture in `render_scene()`. Risk: GL state conflicts between FemtoVG and
  Smithay; fallback is DMA-BUF import.
- **D2 — Touch routing.** The keyboard is fully modal, so all touch events route to it while visible; the compositor's
  `SeatHandler` stays stubbed.
- **Stage 3 — Compositor overlay.** `KeyboardOverlay` owns the shared-context `FemtoVgRenderer`; while the overlay is
  visible the compositor skips widget compositing entirely and renders the keyboard texture directly.
- **Stage 4 — Widget text-input API.** `host_request_text_input()` host import + completion plumbing back to widgets.
  Blocked on Stage 3.

## Assumptions

Single-touch hardware (the Deck). `LongPressState` keys transitions off `(row, col)` rather than a touch identifier — on
multi-touch a lift-and-retouch on a different key could abort `Waiting` based on a stale signal. Revisit if the keyboard
ever ships on multi-touch hardware.
