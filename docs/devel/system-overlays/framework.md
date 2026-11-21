# System Overlay Framework

The `bmc-system-overlay` crate is the shared plumbing every overlay builds on. It owns the layer-shell client, the
double-buffered DMA-BUF render target, the GPU-fence handoff, the declarative tree UI, the connectivity prober, and both
run-mode entrypoints. A concrete overlay is a small crate that implements one trait and ships a `main.rs` calling
`run_standalone`.

For where overlays sit in the system and how the two run modes differ, see [`README.md`](README.md).

## The `SystemOverlay` trait

An overlay implements `SystemOverlay` (`system-overlays/bmc-system-overlay/src/overlay.rs`). Only three methods are
required; the rest have defaults so a passive overlay stays small.

| Method                                                                                                     | Required | Purpose                                                                                                                                                                                                                                                |
| ---------------------------------------------------------------------------------------------------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `layer_config`                                                                                             | yes      | Static placement and input policy (layer, anchor, size, margins, namespace, input region).                                                                                                                                                             |
| `tick(now) -> TickOutcome`                                                                                 | yes      | Per-pass background work; reports whether it wants to be on-screen, wants a redraw, and when to wake next. Must not block.                                                                                                                             |
| `render(renderer, viewport, frame) -> RenderOutcome`                                                       | yes      | Draw the frame into the configured size, in the shape the viewport carries, replaying the last tree on an animation-only `frame`; report what the frame asks for next. The `&mut dyn Renderer` is valid only for this call.                            |
| `animation_frame_delay_ms()`                                                                               | no       | Least time between frames while the tree animates; the shared widget cadence (33 ms) by default.                                                                                                                                                       |
| `on_hidden()`                                                                                              | no       | The surface was unmapped; drop what only redraws it, such as the cached tree.                                                                                                                                                                          |
| `init`                                                                                                     | no       | Called once before the first render.                                                                                                                                                                                                                   |
| `prewarm(renderer, viewport)`                                                                              | no       | Pay one-time renderer setup (SVG icon decode, glyph atlas) at host startup, not on first reveal.                                                                                                                                                       |
| `on_touch(event)`                                                                                          | no       | Delivered only when the input region is not `None`.                                                                                                                                                                                                    |
| `screen_edge() -> Option`                                                                                  | no       | Opt in to edge swipe-reveal (`Top` or `Bottom`); `None` is a normal tick-driven overlay.                                                                                                                                                               |
| `on_reveal`                                                                                                | no       | Called once per reveal of an armed edge, before its first frame.                                                                                                                                                                                       |
| `uses_settings() -> bool`                                                                                  | no       | Whether to bind `deck_settings_v1`; gates the settings hooks below.                                                                                                                                                                                    |
| `on_brightness` / `on_volume` / `on_night_mode` / `on_wifi_ap` / `on_restart_declined` / `on_capabilities` | no       | Settings events from the compositor, delivered before `tick`.                                                                                                                                                                                          |
| `on_preempted(active)`                                                                                     | no       | A modal full-screen overlay took (or released) the screen; delivered over `deck_settings_v1`, before `tick`. A transient overlay retracts on `true`.                                                                                                   |
| `drain_settings_requests`                                                                                  | no       | Control requests to send this pass, drained after `render`.                                                                                                                                                                                            |
| `uses_alarm() -> bool`                                                                                     | no       | Whether to bind `deck_alarm_v1`; gates the alarm hooks below.                                                                                                                                                                                          |
| `on_alarm_ring(time, label, snooze_allowed)` / `on_alarm_stop`                                             | no       | Firing-alarm events from the compositor, delivered before `tick`.                                                                                                                                                                                      |
| `drain_alarm_requests`                                                                                     | no       | Alarm control requests (dismiss/snooze) to send this pass, drained after `render`.                                                                                                                                                                     |
| `uses_upgrade() -> bool`                                                                                   | no       | Whether to bind `deck_upgrade_v1`; gates the upgrade hooks below.                                                                                                                                                                                      |
| `on_upgrade_state(snapshot)`                                                                               | no       | A complete upgrade snapshot, delivered before `tick` once the framework has seen `snapshot_done`. There is no return path.                                                                                                                             |
| `on_upgrade_cleared`                                                                                       | no       | Clears the upgrade presentation before `tick`; delivered under the same `uses_upgrade()` gate.                                                                                                                                                         |
| `uses_device_info() -> bool`                                                                               | no       | Whether to bind `deck_device_info_v1`; gates the device-info hooks below.                                                                                                                                                                              |
| `on_device_state` / `on_setup_progress` / `on_access_point`                                                | no       | Device lifecycle, setup-flow, and setup-AP events, delivered before `tick`. One latest-wins slot per event kind (the bind replay sends all three). `on_device_state` also reports whether a once-per-session boot sequence has already been delivered. |
| `on_report_ip`                                                                                             | no       | The user pressed the IP-report button and wants the device address on screen. Delivered last of the device-info hooks, so a press arriving alongside a lifecycle change lands on the screen that change selected. Never replayed on bind.              |
| `uses_platform() -> bool`                                                                                  | no       | Whether to receive the two `deck_platform_v1` hooks below. The framework binds the protocol either way, for the viewport's shape.                                                                                                                      |
| `on_platform_capabilities(caps)`                                                                           | no       | The hardware platform's capability set, delivered once before the first `tick` after the bind. An overlay gates a function on it (the corner status starts polling the miner only where `mining` is set).                                              |
| `on_platform_product_name(name)`                                                                           | no       | The product's display name ("Braiins Deck", "Braiins Mini Miner"), delivered once right after the capabilities; a v1 compositor never sends it. Copy addresses the user by it; behaviour is gated on the capabilities, never on this string.           |
| `can_reuse_content(now)` / `layer_shell_offset(now, viewport)` / dirty-content hooks                       | no       | Hooks for compositor-positioned slides (see below).                                                                                                                                                                                                    |

`TickOutcome` carries three fields: `visible` (want to be on-screen — when `false` the framework unmaps the surface and
frees its buffers), `wants_render` (content changed; ignored while `!visible`), and `next_wake` (earliest instant to
tick again; `None` means "only on external events").

`LayerConfig` has two constructors that cover the common shapes: `LayerConfig::fullscreen(namespace)` (all four anchors,
`Layer::Top`, full input) and `LayerConfig::bottom_right(namespace, size)` (`Layer::Background`, bottom-right anchor,
**no** input region so passive corner content does not eat touches). The settings tray builds a `LayerConfig` by hand
because it wants `Layer::Overlay`, and the package-upgrade card because it wants a bottom-right surface on `Bottom`
rather than `Background`. `InputRegion` is just `Full` or `None`; the layer-shell default (whole surface accepts input)
is the wrong default for a passive indicator, so it is always set explicitly.

The trait re-exports the layer-shell `Layer` and `Anchor` enums from the crate root, so an overlay never depends on the
`wayland-protocols-wlr` crate directly.

## Rendering: the declarative tree

Overlays draw with the same `bmc-render` tree pipeline the WASM widgets use — `col`/`row`/`text`/`button`/`canvas`, laid
out host-side with Taffy and drawn with femtovg — but build the `Node` structs directly in Rust, with no WASM
serialization step. `TreeUi` (`src/tree.rs`) holds the persistent interaction, animation, and layout caches so an
overlay can call `TreeUi::render(frame, size, delta_ms, renderer, build)` each frame without threading that state by
hand. Touch is fed in with `push_touch`. An overlay that calls `resolve_input` before it builds gets the click and the
held element, keyed by `touch_key` and hit-tested against the frame on screen, and acts on them in the frame that shows
the result. Without it, the returned `TreeFrame` reports them in its `TreeResult` once the frame is drawn, a frame late,
as the WASM host does. `is_pressed(key)` backs the hold-to-confirm buttons.

### Animation frames

Each driver keeps a small frame schedule per overlay, so a tree that animates is woken the way a widget's is:

- **Two kinds of frame.** A frame is *fresh* when the overlay's `tick` asked for it, a reveal or configure did, the
  surface is not mapped yet, or the last render asked for a rebuild; it is *animation-only* when the last render asked
  for a replay or a time-node boundary came up. The driver decides before rendering and passes the `FrameKind` to
  `render`.
- **Replay.** `TreeUi` keeps the last tree it rendered and its size. An animation-only frame replays it without calling
  `build`; a fresh frame, a size change or pending touches build a new one. Renderer animations, transitions and
  indeterminate progress bars therefore keep moving while the overlay's state stands still. A replay still lays the tree
  out, but repaints only what moved when the driver kept its buffer (see below).
- **What a frame asks for.** `render` returns a `RenderOutcome`: a `NextFrame` (`Idle`, `Replay` or `Rebuild`) and the
  next boundary of a time node. `TreeUi` reports `Replay` while anything in the tree moves and `Idle` otherwise. The
  clicks and drags a frame hit-tests come back from that same `render`, so an overlay whose handling of them changes
  what it draws asks for `Rebuild` itself; the tray does for a slider move, a step and a press. Nothing asks for a
  rebuild just because a finger is down, so a finger resting on a held button leaves the hold replaying. An animation
  keeps going because `TreeUi` reports `Replay` for as long as it runs, not because the overlay remembers to ask. The
  schedule stops waking once a render reports `Idle`.
- **Cadence.** `animation_frame_delay_ms()` sets the overlay's cadence. A `Replay` or `Rebuild` is due one cadence after
  the start of the frame that asked for it, so a frame slower than the cadence leaves the next one due at once; a frame
  the loop renders sooner for another reason takes it up early.
- **Hide and teardown** clear the schedule and call `on_hidden`, where every `TreeUi` overlay drops its cached tree. A
  failure clears the schedule at once; the teardown that follows it drops the tree.

Motion that a tree cannot express, such as the settings tray's layer-shell slide, stays the overlay's own: it asks for
its frames from `tick`, at its animation cadence.

The `canvas` immediate-mode element remains the escape hatch for gesture-driven or custom visuals.

## The hosted driver

`HostedOverlay` (`src/hosted.rs`) wraps one `SystemOverlay` for execution inside another process. It owns the overlay's
Wayland connection and export buffers but borrows the host's renderer and GPU stack for the actual frame, which the host
orchestrates. `HostedOverlay::connect` opens the layer-shell client, allocates the render target from the host's EGL
context, runs `init`, and arms the screen edge if the overlay opted in.

Each host loop pass touches every overlay in a fixed order (`bmc-wasm-host/src/main_loop.rs`):

1. `dispatch(egl)` — drain Wayland events: deliver touch, pick up reveal/hide, settings events (including preemption),
   and alarm ring/stop events, translate `wl_buffer.release` into freed export slots, and react to a configure-driven
   resize.
2. `tick(now)` — run the overlay's background work and recompute visibility. For a screen-edge overlay, visible means
   *revealed by the compositor* **and** the overlay's own `tick` says it wants to be on screen.
3. `needs_hide()` → `hide(egl)` — if mapped but no longer visible, attach a NULL buffer, round-trip the unmap, free the
   export buffers, and (for an edge overlay) re-arm the edge.
4. `needs_render(now)` → `render_hosted_overlay(...)` — if it should draw this pass, render through the shared renderer
   and submit to the overlay's own layer surface.
5. `forward_settings_requests()` / `forward_alarm_requests()` — drain and send any `deck_settings_v1` / `deck_alarm_v1`
   requests the overlay produced (a brightness drag or a Stop/Snooze tap is read during `render`, so this runs *after*
   render so the request goes out the same pass).

A failed or disconnected overlay is shut down (freeing its GPU resources) and dropped from the list; a `retain` would
skip `shutdown(egl)` and leak, because the render target does not free on `Drop`.

### Render and wake gates

The render decision is pure logic, unit-tested in `overlay.rs`. `overlay_needs_render` requires: not failed, visible,
the overlay wants a frame (a first show — visible but not yet mapped — always renders even without `wants_render`), the
8 ms inter-frame floor (`MIN_INTER_FRAME`) has elapsed, the layer-shell client is running, and a free export slot is
available. `overlay_needs_hide` is simply *mapped and not visible*.

The poll timeout (`overlay_poll_timeout`) must agree with the render gate: while invisible or otherwise non-rendering, a
latched `wants_render` must **not** request an immediate wake, or the host busy-spins on a frame that never renders. A
renderable overlay polls immediately (`Duration::ZERO`); a throttled one waits out the frame floor; otherwise the host
sleeps until the earlier of the tick-requested `next_wake` and the frame schedule's deadline. Only a visible overlay's
schedule counts, in the wake and in the render gate alike.

## Buffers while hidden

A hidden overlay must not hold a full-screen buffer. Hiding is a two-step commit: attach a NULL buffer (which unmaps the
surface) and free the export DMA-BUFs. `OverlayRenderTarget::free_for_hide` (`src/gpu.rs`) tears down the GBM/GL buffers
and the cached `wl_buffer`s but keeps the target reusable — a later `paint` reallocates lazily. This is distinct from
`destroy`, which is terminal and called only at shutdown.

The ordering in `hide` is load-bearing: the NULL attach is flushed *before* the exported buffers are destroyed, so the
compositor observes the unmap first. After a NULL-buffer unmap, layer-shell state is reset, so before the next real
buffer attach the client reapplies its layer/anchor/size/margins/input-region state via `ensure_ready_for_buffer_attach`
(`src/surface.rs`). Some compositor flows report a placeholder configure while unmapped (observed as a `1×200`
full-width top strip); that event is drained for protocol correctness but must not resize the reusable render target.

The compositor must reclaim its side too — drop the imported texture and release the buffer on the NULL-buffer unmap.
That half is in [`compositor-integration.md`](compositor-integration.md).

## GPU fence discipline

The GPU is an etnaviv Vivante part on MMUv2 with per-context address spaces; cross-context in-flight job interleaving
causes scene-freeze MMU faults, worked around by the cross-process lock at `/run/bmc-gpu-render.lock` and by waiting on
a GL fence before handing a buffer to the compositor. Overlays fit the existing discipline rather than open a new hole:

- **Hosted** overlays render inside the host's existing GL context and render loop. They add no new GPU context and ride
  the host's serialization and fence handoff — an overlay's buffer is published under the same GL-fence-before-handoff
  rule as a widget's. `render_hosted_overlay` stages the frame under the GPU lock, then exports.
- **Standalone** overlays are separate processes with their own GL context — exactly the cross-context client the lock
  exists for. `run_standalone` acquires `/run/bmc-gpu-render.lock` (via `GpuRenderLock::from_env`) and `wait_for_gpu`
  waits on an EGL fence (falling back to `glFinish`) around the submit.

`OverlayRenderTarget` is a double-buffered DMA-BUF target with `wl_buffer.release` tracking: it pairs two
lazily-allocated export buffers with a cache of minted `wl_buffer`s so a compositor release frees the matching slot for
reuse. It exports `ExportFormat::Alpha` (transparent overlays composite over the live scene), with depth disabled.

Both drivers paint a frame through `OverlayRenderTarget::paint`, which paints straight into the current export buffer,
bound through the same `SharedRenderScratch::bind_export_buffer` widget slots use, rather than into a scratch that is
then copied over. Its steps are `paint_surface_frame`, which the GL checks drive too. Before it clears, it asks the
overlay's `TreeUi` through `prepare_target` whether the frame may keep the buffer: a replay over a static layer it holds
or is about to capture, with the regions of the last two walks under the `BMC_DAMAGE_MAX_PCT` cap, does. Two walks,
because the buffer a frame paints was last painted two frames before. Such a frame blits the static layer back and
repaints only those regions. A new tree keeps the buffer too while the held layer can be patched: the tree is not built
yet, so the frame decides once it is. It clears the buffer when it can neither reuse nor patch the layer, and repaints
all of it when a patch has to capture the layer whole after all.

A patch diffs the new tree against the nodes the layer was drawn from (`bmc_render::partition::subtree`): per-node
hashes of the static bytes, the laid-out box and the ink each node can reach. It re-renders only the changed nodes' inks
in the layer, each rect cleared and walked on its own, scissored to it, and over a kept buffer blits only those rects
and the damage. Past half the surface, past four rects, when a node outside the damage changed bands, or when the walk
clamped a scroll offset to content that shrank, it captures the layer whole. The patched rects join the frame's damage,
so the other buffer gets them on its turn. Any other static change owes the other buffer a full repaint, and a hide or a
render error owes both. A frame the overlay draws no tree into owes both too, and a kept one is cleared after all. A
freshly allocated buffer the frame keeps is seeded from its sibling. The bookkeeping is `bmc_render::repaint`'s
`DamageHistory`, shared with the WASM runtime.

femtovg writes a framebuffer bottom row first, so these buffers arrive upside down; the compositor row-flips every
DMA-BUF layer buffer and leaves SHM ones, which clients write top-down, as they are.

## Compositor-positioned reveal animation

A hosted reveal/dismiss slide moves the attached buffer through standard layer-shell margins. Opposing top/bottom margin
changes preserve the stretched surface size; no custom placement protocol is required.

- On opening or a content change, paint current content and submit an unshifted buffer at the current surface offset.
- While `can_reuse_content(now)` is true and the surface is mapped, commit only changed placement. Skip client-side
  layout, painting, GPU copies, fence waits, and buffer export.
- Keep asset prewarming at startup, but no separate panel-image cache or hidden refresh work. Hiding releases the export
  buffers; the next opening paints again.

`layer_shell_offset(now, viewport)` reports placement independently of content changes, so a dirty frame cannot snap the
slide to its settled position. An unchanged integer offset needs no commit. Standalone rendering ignores these hooks and
continues to paint each frame without the slide.

## Connectivity prober

`connectivity.rs` runs one process-global background thread (`connectivity-prober`, 128 KiB stack, spawned on first use)
that probes network state once per second — one `getifaddrs(3)` walk, one `uci -q show wireless` spawn, one
`/proc/net/wireless` read — and publishes a `Snapshot { ipv4, station_ssid, wifi_signal_dbm }`. Overlays read it with
`snapshot_if_changed(seen: Option<SnapshotVersion>) -> Option<VersionedSnapshot>`: the prober bumps an internal version
only when the published content actually differs, and a reader passing back the version it last folded in gets `None` —
a single lock-free atomic load, no lock, no allocation — while nothing changed, so the read is safe on a per-frame
animation tick. The changed case is a value-swap mutex read that never blocks, so a WiFi-driver stall holding the
kernel's rtnl lock can no longer freeze the host render loop. `None` with `seen: None` means the prober has not
published yet; `Snapshot { ipv4: None, .. }` means genuinely offline.

"Online" is defined as *at least one non-loopback interface holds a routable IPv4 address* (loopback, link-local
`169.254/16`, and unspecified excluded); the device is WiFi-centric and there is no separate ethernet-carrier probe. The
IPv4 pick prefers WiFi station interfaces (kernel `wlan*` prefix, since the trailing index is not stable across boots),
sorts AP-mode interfaces last so a coexisting setup AP does not shadow the real uplink, then falls back to lexicographic
name order for determinism. The station SSID comes from OpenWrt's `uci` CLI; the probe is purely observational and never
starts, retries, or reconfigures WiFi.

## Adding an overlay

1. Create a crate under `system-overlays/` with a type implementing `SystemOverlay` and a `main.rs` that calls
   `bmc_system_overlay::run_standalone(Box::new(...))`.
2. To host it in `bmc-wasm-host`: add it as an optional dependency behind a Cargo feature, add the feature to `default`,
   and add one `register_overlay!` line in `build_overlays` (`bmc-wasm-host/src/overlays.rs`). That single line is the
   source of truth for the feature gate, the runtime name (env-var lookup and logging), and the constructor.
