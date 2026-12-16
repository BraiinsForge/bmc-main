# WASM Widget System Settings

System settings are host-defined deck-wide values. They are not declared per widget and they are not generated from
`manifest.json`. Every WASM widget reads the same fixed system snapshot through `bmc_wasm_sdk::system`.

Use system settings when the operator expects one global value to affect all widgets. Use [params](params.md) only when
each widget instance should be configurable independently.

## Available Settings

The SDK exposes these fields on `system::Snapshot`:

| Accessor              | Type                                | Meaning                                                |
| --------------------- | ----------------------------------- | ------------------------------------------------------ |
| `timezone()`          | `Option<&str>`                      | IANA timezone identifier, for example `Europe/Prague`. |
| `time_format()`       | `Option<system::TimeFormat>`        | `Hour12` or `Hour24`.                                  |
| `date_layout()`       | `Option<system::DateLayout>`        | A fixed date layout, or `FollowLanguage`.              |
| `number_style()`      | `Option<system::NumberStyle>`       | A fixed digit format, or `FollowLanguage`.             |
| `first_day_of_week()` | `Option<system::Weekday>`           | First day used by calendar-like widgets.               |
| `temperature_unit()`  | `Option<system::TemperatureUnit>`   | `Celsius` or `Fahrenheit`.                             |
| `unit_system()`       | `Option<system::UnitSystem>`        | `Metric` or `Imperial` for non-temperature units.      |
| `next_alarm()`        | `Option<system::NextAlarmView<'_>>` | Host-resolved next-to-fire alarm, if any.              |
| `night_mode()`        | `Option<bool>`                      | Resolved deck-wide night-mode state.                   |
| `language()`          | `Option<&str>`                      | Device language, a BCP 47 tag such as `en-GB`.         |

Under `FollowLanguage`, dates and numbers are written as the device language writes them. `date_format()` and
`number_format()` are deprecated: they answer the fixed value only, and `None` under Follow.

Except for `next_alarm()`, these are expected to be present on a real device after the initial host delivery. They
return `Option` because the SDK decodes a host-provided byte snapshot defensively: a native test may have an empty
snapshot, a host bug could send malformed bytes, or a future protocol transition could omit a field temporarily. Treat
`None` as "the snapshot did not contain a usable value", not as "this setting is optional per widget".

`next_alarm()` returns the soonest scheduled alarm after host-side resolution. Its `fire_at_utc_ms` field is UTC
milliseconds since the Unix epoch. The date and time helpers write such an instant in the device's timezone when given
no other.

`night_mode()` is already resolved by the host from the operator settings and the wall clock. Widgets only see the
active/inactive boolean.

## The Device Language

The language is a field of the snapshot like the others: compare `system::previous().language()` with
`system::current().language()` in `on_system_update` to react to a change.

A widget built against an SDK older than protocol 0.13 cannot read Follow. The host hands it the fixed layout and format
nearest the device language instead, and hands them again when the language changes.

## Read Settings In A Widget

Read `system::current()` from `init`, `render`, or `on_system_update`.

```rust
use bmc_wasm_sdk::system;
use bmc_wasm_sdk::*;

struct Status;

#[widget]
impl Widget for Status {
    fn init(_: &Building<Self>) -> Self {
        Self
    }

    fn render(&mut self, _delta_ms: u32) {
        let sys = system::current();
        let viewport = widget_viewport();

        let timezone = sys.timezone().unwrap_or("UTC");
        let mode = if sys.night_mode().unwrap_or(false) {
            "night"
        } else {
            "day"
        };

        render_ui(
            viewport.width,
            viewport.height,
            col(props!(padding: 16.0, gap: 8.0), [
                text(timezone, style!(size: 22)),
                text(mode, style!(size: 18)),
            ]),
        );
        request_frame_after(1_000);
    }
}
```

Keep fallbacks local to the rendering decision rather than encoding sentinel values in widget state.

## React To Updates

`on_system_update` fires after the initial snapshot when the host delivers a new deck-wide snapshot. It is separate from
`on_params_update`; params changes do not rotate `system::previous()`, and system changes do not rotate
`params::previous()`.

Delivery updates the snapshot and invokes the optional hook, but does not itself schedule a render. Call
`request_frame()` or `request_frame_after()` when the change should repaint; otherwise the new snapshot is observed on
the next naturally scheduled render.

Use the hook when the widget needs to update cached state or start work in response to a setting. Request a frame from
the hook only when the update changes visible output; otherwise the cached work can complete without repainting.

For example, this clock repaints only when one of the system fields its output depends on has changed. Any text the host
writes depends on `language()`. A date depends on `date_layout()` too, and a figure on `number_style()` and, for a
converted quantity, its unit setting.

```rust
use bmc_wasm_sdk::{Widget, request_frame, system, widget};

#[widget]
impl Widget for Clock {
    // init, render, …

    fn on_system_update(&mut self) {
        let current = system::current();
        let previous = system::previous();

        let visible_output_changed = current.timezone() != previous.timezone()
            || current.time_format() != previous.time_format()
            || current.language() != previous.language()
            || current.night_mode() != previous.night_mode();
        if visible_output_changed {
            request_frame();
        }
    }
}
```

The initial system snapshot is available before `init` runs. The initial delivery does not call `on_system_update`.

## Formatting Choices

Do not read a setting to write text with it. Ask the host for the text, and it applies the owner's clock, date layout,
number format and language: see
[Ask the host for dates and times by shape](best-practices.md#ask-the-host-for-dates-and-times-by-shape) and
[Ask the host for figures](best-practices.md#ask-the-host-for-figures). For the owner's units, start from a quantity: a
`Temperature`'s `figure` comes in their degrees, and a `Speed`'s in kilometres or miles per hour.

Read a setting directly where it decides something other than text, such as the first column of a calendar's weeks by
`first_day_of_week()`, or a smaller font for the wider Fahrenheit figures by `temperature_unit()`. Fall back to a plain
default where the value is missing:

```rust
let first_day = system::current()
    .first_day_of_week()
    .unwrap_or(system::Weekday::Monday);
```

## Use The Testbed

The WASM testbed always shows a System panel in the right sidebar. It is below the Params panel and applies to every
previewed size because system settings are global.

The panel contains controls for the fixed system snapshot, and for the device language beside it:

- `language`, from the profile's packs and the pseudo-locale's
- `timezone`
- `time_format`
- `date_format`, with "Follow the language" ahead of the fixed layouts
- `number_format`, with "Follow the language" ahead of the fixed formats
- `first_day_of_week`
- `temperature_unit`
- `unit_system`
- `next_alarm`
- `night_mode`

Run a widget in the testbed from `bmc-wasm-runtime/`:

```bash
just dev <widget-name>
```

From the repository root, use the namespaced recipe:

```bash
just wasm::dev <widget-name>
```

On branches with production WASM widgets under `widgets-wasm/` (the BDK-293 layout), the same recipe accepts either an
SDK example widget or a production widget. The recipe resolves the widget's workspace, builds the widget for
`wasm32-unknown-unknown`, starts the testbed, and watches the widget crate for rebuilds:

```bash
just wasm::dev <production-widget-name>
```

Use the release-built variant when hot reload is not needed:

```bash
just wasm::run <production-widget-name>
```

If the local branch does not have the multi-root recipe yet, build the production widget and run the testbed directly
with the built `.wasm` file and the widget manifest. Cargo writes hyphenated package names with underscores in the wasm
filename:

```bash
cargo build --manifest-path widgets-wasm/Cargo.toml \
  -p <widget-name> --target wasm32-unknown-unknown

cargo run --features testbed --bin testbed \
  --manifest-path bmc-wasm-runtime/Cargo.toml -- \
  widgets-wasm/target/wasm32-unknown-unknown/debug/<widget_binary>.wasm \
  --manifest=widgets-wasm/<widget-name>/manifest.json
```

Changing a System control calls `deliver_system_update` for every previewed size and immediately invokes an exported
`on_system_update` hook. Visible changes repaint immediately only when the hook requests a frame. The `params-demo`
example renders system fields next to params and highlights changed system rows, so it is also the reference example for
system-setting update behavior.
