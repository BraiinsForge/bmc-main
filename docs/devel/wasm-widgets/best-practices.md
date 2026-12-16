# WASM Widget Best Practices

Read this before writing or changing a WASM widget. It collects the conventions and the easy-to-miss host behaviors
every widget under `widgets-wasm/` (and the SDK examples) should follow. The other pages in [WASM Widgets](README.md) go
deeper on individual topics. What a widget must not and should not do is in [Boundaries](boundaries.md).

## Write the widget as a struct

A widget is a struct implementing `Widget`, with `#[widget]` on the impl block. Its state lives in fields, and its hooks
and SDK callbacks are its methods: `Timer::start(self, period_ms, Self::tick)`,
`Poll::register(me, Self::build, Self::on_reply, config)` in `init`. See [Widget Struct](widget-struct.md).

Give a sub-object its own `Part<T>` when its callbacks touch only its own state, such as a list row that polls its own
price or a loader that chains a fetch into a decode. When the widget should react to the part, the part tells it through
a `Notify` ([A Part That Tells the Widget](widget-struct.md#a-part-that-tells-the-widget)) and leaves `request_frame()`
to the widget. A sub-object whose callbacks write the widget's state stays a plain struct, driven from the widget's own
methods.

Hand-written `#[unsafe(no_mangle)] pub extern "C"` exports and state in `thread_local!` cells are obsolete. The
free-function forms (`timer::start`, `register_poll`, `request.send`, …) stay only so that a widget not yet ported still
builds.

## Split pure logic from the wasm boundary

Keep formatting, layout decisions, data models, and payload parsing in plain functions that take values and return
values. Gate behind `#[cfg(target_arch = "wasm32")]` only the code that calls what the SDK offers on `wasm32` alone.

A plain function is what a `#[wasm_test]` covers cheaply: the test hands it values, with no widget state or host traffic
to set up. When a host-bound helper has to feed such logic, split it so the pure part — sign, currency symbol, unit
assembly, "unavailable" handling — stays a plain function and only the host's result crosses the boundary. See
[Unit Testing](unit-testing.md) for writing and running the tests.

## Ask the host for figures

Do not hand-roll digits or grouping, and do not join a number to its unit yourself. Hand the host a figure.

- The digits follow the owner's number format, or the device language under *Follow the language*.
- The language places a unit and its plural, and joins a range.

```rust
use bmc_wasm_sdk::figure::{Digits, Figure};
use bmc_wasm_sdk::prelude::*;
use bmc_wasm_sdk::types::Ratio;

let workers = Figure::number(10_312.0, Digits::Decimals(0)).format_text(); // Some("10,312")
let change = Ratio::from_percent(2.81).figure(2).format_text(); //            Some("2.81%")
```

- The figure types are in `bmc_wasm_sdk::figure` and `bmc_wasm_sdk::types`.
- To style the unit apart from the digits, draw the figure's `format()` with its `spans`.
- To colour a change as a rise or a fall, write it with `format_change` and match its `trend`. A change that rounds to
  `0.00%` has no sign, and its trend is `Flat`.
- `None` means the language cannot write the figure, so show a placeholder.

## Ask the host for dates and times by shape

Do not build a date or a time with `strftime` or branch on the date layout. Ask the host for the shape the place needs.
It writes it by the owner's settings, in the device language under *Follow the language*.

```rust
use bmc_wasm_sdk::prelude::*;

let day = now.format_date(tz, DateShape::WeekdayDayMonth, NameWidth::Abbreviated); // Some("Wed 24 Dec")
let clock = now.format_time(tz, TimePrecision::Minute); //                            Some("9:41 PM")
```

`None` means the calendar or the clock does not hold that moment, so show a placeholder.

Under a fixed layout, a date with names puts the day before the month, even where the layout leads with the year; only
`M/D/YYYY` puts the month first. A day's `format_range` writes a range in the same order. For a shape with no range
written yet, it returns `None`, and the widget joins two formatted days. A date and a time shown as one text come from a
`LocalDateTime`'s `format`, which joins them as the language does; do not join a date and a time by hand. For "5 minutes
ago" kept current by the host, use `relative_time_live`.

## Read system settings and react to changes

Read `system::current()` on the render path. Because values are formatted from raw state on each frame, a setting change
shows on the next frame. Implement the `on_system_update` hook and call `request_frame()` from it when a change should
appear immediately instead of waiting for the next data tick. See [System Settings](system-settings.md).

## Align both axes CSS-style

The layout engine mirrors CSS flexbox on both axes: `cross_align` (`CrossAlign`) across the container, and
`justify_content` (`Justify::Start`/`Center`/`End`/`SpaceBetween`) along it — e.g.
`props!(justify_content: Justify::Center)` vertically centers a column's content.

`flex` and `spacer(...)` still compose well where a single stretching cell reads better than container-level
distribution:

- Right-align a value in a label/value row: give the label `flex: 1.0` and set the value's `align: TextAlign::Right`.
  The label grows and pushes the value to the trailing edge. On a text, `flex` only grows it — unlike a container's, it
  keeps the text's own width as its basis — so it does not decide which side gives way when the row runs out. See
  [Let the renderer cut server strings](#let-the-renderer-cut-server-strings).
- Push one row of many to the bottom: a single `spacer(1.0)` above it, where `SpaceBetween` would spread all rows.

```rust
row(props!(cross_align: CrossAlign::Center), [
    text(label, style!(color: TITLE, flex: 1.0)),
    text(value, style!(weight: FontWeight::BOLD, align: TextAlign::Right)),
])
```

## Keep typography stable

Do not scale font sizes by viewport width. Pick layout bands — column count, spacing, which fields are visible — from
the actual width and height, but hold font sizes fixed. When space runs out, hide secondary fields rather than shrinking
or overlapping text.

A heading or message that wraps reads better with `text_overflow: TextOverflow::Balance`, which keeps its line count but
evens the lines out rather than leaving the last one short. A host that predates it wraps the text as `Wrap` does.

## Let the renderer cut server strings

Never budget a string by counting its characters: in a proportional font the glyph mix, not the count, decides what
fits. Set `text_overflow` on the text instead, and the renderer cuts it at its box.

- `TextOverflow::Ellipsis` keeps the text on one line and ends it in a shaped `…` where the box runs out. Prefer it for
  right-aligned text: once cut, the line fits its box, so it stays right-aligned.
- `TextOverflow::Clip` keeps the text on one line and cuts it at the box's inline edge. An overflowing line starts at
  the box's left edge whatever its `align`, as in CSS, so right-aligned text loses its tail.
- Neither mode soft-wraps. Hard line breaks still break, and `max_width` still caps the box.
- The `…` takes the first span's style.
- Canvas text (`Draw::text`, `Draw::autofit_text`) ignores `text_overflow`.

Both modes shrink in a flex row — to nothing under `Clip`, to the `…` under `Ellipsis` — and so do the containers around
them. Whether a text gets a box narrower than itself depends on where it sits:

- A direct child of a column is bounded by the column's width.
- An auto-width row whose parent does not stretch it (a `cross_align` other than `Stretch`, or a `center`) sizes to its
  content, so nothing in it is ever cut.
- A row that overflows shrinks every child that can shrink, in proportion to its width. Multi-word `Wrap` text wraps to
  its widest word, and an empty fixed-size box — an image placeholder — shrinks to nothing. Only a canvas with an
  explicit size, a single word, and a box around a fixed-size child keep their width.

Three tools decide who gives way:

- **Yielding run**: put the text that should give way in `row(props!(flex: 1.0), [...])`. A container with `flex` starts
  from zero and grows into what its siblings leave, so only the run is cut.
- **Cap**: `max_width` in the text's style bounds it even where its parent offers more.
- **Fixed text**: pass a label that must keep its width through `typography::unbroken`. It can no longer wrap, so the
  row takes its overrun out of the text beside it.

```rust
row(props!(cross_align: CrossAlign::Center, justify_content: Justify::SpaceBetween), [
    text(typography::unbroken(label), style!(color: TITLE)),
    text(value, style!(weight: FontWeight::BOLD, align: TextAlign::Right, text_overflow: TextOverflow::Ellipsis)),
])
```

## Put what changes in nodes of its own

The host re-renders only the nodes whose bytes changed since the last tree, as long as they cover less than half the
widget in at most four rects; past that it renders the widget whole. A canvas is one node, so a canvas that draws the
whole widget is re-rendered whole whenever any of its draws changes. Split a widget into a canvas per part that changes
on its own, such as one per card of a flip clock, and a change re-renders only that part. Position each part on whole
pixels: layout snaps a node there, so move a fractional offset into its draws to keep the pixels as they were.

## Model missing data explicitly

Represent each field as available-or-not (an `Availability`/`Option`-style type), never a sentinel like `0` or an empty
string. Render a clear placeholder (`N/A`) for any value that is unavailable, whether it is not yet loaded or its source
failed. Keep independent data sources independent: one source failing must not blank fields owned by another.

## Do not panic on expected failures

Network, API, and auth failures are normal operating conditions. Log a warning and keep the last good data; never panic.
Reserve `expect("BUG: ...")` for genuine internal invariants.

## Keep stack use bounded

Use `Vec<T>`, `String`, or `Box<[T]>` for large and runtime-sized values. Their small descriptors live on the stack,
while their payloads live on the guest heap. Avoid large local arrays and large structs composed of inline arrays;
`Box::new([value; N])` can still construct the array on the stack before moving it, so build large buffers with `Vec`
and convert to a boxed slice when fixed ownership is useful.

Do not recurse to a depth controlled by fetched data, params, collection length, or UI input. Use an explicit
heap-backed worklist for tree and graph traversal. Keep UI trees shallow as well as bounded: sibling nodes collected in
a `Vec<Node>` do not add recursive depth, but nested containers deepen the SDK's recursive tree serialization.

See [Memory](memory.md) for the 64 KiB stack budget, measured high-water marks, and scaling implications.

## Work sequentially

The host gives each widget a small, fixed set of background resources, listed with their defaults in
[`RuntimeResourceLimits`](../../../bmc-wasm-runtime/src/runtime_limits.rs). The tightest is image decoding: one decode
in flight per widget. A request past a limit is refused, not queued: a receiver form such as `set_fit_on` or `send_on`
returns `Err(RegisterError)`, holding the body for `set_fit_ref_on`, or `Err(HandleError::Register)` through a
`PartHandle`.

Do not fan work out in parallel. Keep the waiting work in a queue inside the widget, and start the next decode from the
callback that reports the previous one. The device also runs one decode at a time across all widgets, so parallel
requests only buffer more data while they wait. The timer limits are in [Timers](timers.md#limits).

## Keep a fetched picture in a slot or a `Picture`

A fetched image decodes in one of two ways:

- `BitmapSlot::set_fit_ref_on` writes the decoded pixels to the widget's flash cache, so the host restores the picture
  after sleep without a fetch. Use it for a picture that changes rarely, such as a picture of the day.
- `Picture::decode` writes nothing to flash. The widget owns the `Picture`, and dropping it frees the texture. The host
  frees it as well while the widget sleeps: `Picture::id` then returns `None`, and the widget decodes again after
  `on_wake`. Use it for a picture refreshed every few seconds, such as a camera snapshot, which a slot would write to
  flash on every refresh.

To replace a `Picture`, keep the old one until the new decode reports `PictureOutcome::Ready`, then store the new one;
dropping the old one frees its texture. See [Unsaved picture](../wasm-host/renderer-assets.md#unsaved-picture).

## Build strings with the SDK macro

Use the SDK `fmt!` macro, not `std`'s `format!`/`write!`. The `no-fmt-in-wasm` ast-grep rule rejects the allocating
`std` formatting macros in widget code.

## Match the source design

When porting an existing screen, take field sets, labels, units, and spacing structure from the reference design — for
the BMM screens that is the BOSer Slint source, not a browser mockup. Consistency with the shipped product beats local
taste.

## Verify before committing

Run `just validate`. After a change to what a widget draws, also run `just wasm::verify <widget>`; see
[Regression Testing](regression-testing.md).
