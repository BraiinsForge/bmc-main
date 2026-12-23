# Compositor Integration

This document describes the compositor-side support for system overlays: advertising `wlr-layer-shell`, compositing
layer surfaces above the active scene, tracking and reclaiming their buffers, hit-testing touch, suppressing scene
navigation while an overlay is up, preempting the settings tray for a modal overlay, recognizing the edge-reveal
gesture, and relaying the alarm, scene management, upgrade progress and Wi-Fi setup. The protocols are covered in
[`protocols.md`](protocols.md), and the client side is in [`framework.md`](framework.md).

All of this lives under `bmc-openwrt/src/compositor/`.

## Advertising layer-shell

Layer-shell is enabled with Smithay's server support: `WlrLayerShellState::new::<Self>(...)` at compositor init, the
`delegate_layer_shell!(CompositorState)` macro, and a `WlrLayerShellHandler` impl on `CompositorState`. A new layer
surface is recorded as a `LayerEntry` in `CompositorState::layer_surfaces`, a `Vec` parallel to the widget bookkeeping;
creating one marks full-output damage.

Surface commits route through `CompositorState::commit`, which checks `commit_layer_surface` first and short-circuits
the widget path when the surface is a layer surface.

## Layers and compositing order

Layer surfaces paint **after** the active scene, alpha-blended, so a transparent panel shows the live scene behind it.
This is deliberate: unlike the standard wlroots convention, all layer ranks paint above the scene here, not just the top
ones.

`layer_rank` (`layer_surface.rs`) maps the ranks `Background → 0`, `Bottom → 1`, `Top → 2`, `Overlay → 3`, and
`paint_order` is a stable sort by rank so later-registered surfaces of the same rank paint on top. The concrete overlays
use this: the offline indicator on `Background`, the startup overlay and the package-upgrade card on `Bottom`, the alarm
and the firmware-upgrade blocker on `Top`, and the swipe panel on `Overlay`. Stacking across ranks is purely by rank,
independent of the order overlays start in.

Within a rank it is not, so `overlay_specs()` in `bmc-wasm-host/src/overlays.rs` is an ordered list and its order is
load-bearing in one place: the firmware blocker registers before the alarm so a firing alarm paints above it. The
startup screen and the package card share `Bottom` too, and the startup screen (registered later) would cover the card —
accepted, because the two cannot realistically be up at once; the reasoning is in [`overlays.md`](overlays.md).

`is_fullscreen_blocker(layer, geo, output)` returns true when a layer surface is above `Background` *and* its geometry
covers the whole output. It is the predicate behind three policies (below): suppressing scene-drag, demoting scene
neighbors, and preempting the settings tray. It keys on *any* full-screen layer surface above background, not a specific
layer, so the full-screen boot screen on `Bottom` blocks scene swipes just as an `Overlay` surface would. `Background`
surfaces are excluded on purpose: they paint above the scene but are passive and must not block scene gestures.

## Layer-surface buffer tracking

The compositor already recorded committed buffers only when it could map a surface to a widget `InstanceId`; layer
surfaces have no `InstanceId`, so they need their own registry. Each `LayerEntry` holds the surface, its layer, the
currently-committed buffer (`Option`), the buffer's `ObjectId`, and the last geometry.

At commit time `commit_layer_surface` processes the buffer assignment:

- **New buffer** — record the new geometry, enqueue the *old* buffer for `wl_buffer.release` and its `ObjectId` for
  texture invalidation, and mark the new buffer's `ObjectId` dirty for import.
- **NULL buffer (unmap)** — release the old buffer and invalidate its texture; **`last_geometry` is left in place** (it
  still backs touch hit-testing). Repainting the vacated region is covered by the full-output damage an unmap forces,
  below.

The retained `buffer_id` is what makes NULL-buffer eviction possible: an unmap commit carries no buffer object, so
without the stored `ObjectId` there would be nothing to match against the renderer's `texture_cache`. This is the
concrete backing for the framework's "buffers while hidden" guarantee — see [`framework.md`](framework.md). Previously
the compositor invalidated a cached import only on buffer-*destroy*; the unmap path extends that so the DMA-BUF is
reclaimed on both sides.

Hiding an overlay must repaint where it was. A map, an unmap, or a change of geometry or opacity forces full-output
damage, so the scene shows again with no stale overlay pixels. The partial bottom-right indicator is the sharp case:
hiding it must repaint its corner, not merely stop drawing it. A commit that only swaps pixels owes the next render just
the regions its buffer damage names, as a widget's commit does.

## Touch hit-testing

`touch_focus_at(x, y)` checks layer surfaces before scene widgets. It walks the mapped layer entries topmost-first
(reverse of `paint_order`) and, for each, requires the point to be inside `last_geometry`, the surface to be alive, and
the point to fall inside the surface's input region. The layer-shell input-region semantics are honored directly: an
unset region accepts all input, an explicitly empty region accepts none (touches fall through to whatever is behind it —
this is what makes the offline indicator passive). Only if no layer surface claims the point does it fall through to the
active scene's widgets. While any screen edge is revealed, that widget fallback is skipped and the touch is dropped; the
exposed strip below a sliding tray cannot activate a widget until the tray unmaps and re-arms.

## Suppressing scene navigation

While a full-screen overlay or a revealed edge panel is up, horizontal scene-swipe must not run, and the scene's swipe
neighbors should release their buffers rather than stay pre-rendered. Both are driven by one predicate: scene navigation
is blocked when a full-screen blocker is active **or** any screen edge is currently revealed. On that condition the
compositor demotes the would-be `Prepared` neighbors to `Dormant`, freeing their buffers since swiping is disabled
anyway.

A mapped layer whose opaque region covers the whole output hides the scene, which the compositor then neither draws nor
animates: it parks the `Visible` widgets in `Prepared` after demoting the neighbors, so they render nothing and get no
frame callbacks, and keep their last buffer to show the moment the layer unmaps or turns translucent. Any client can
cover the scene this way, in the widget host's process or not.

## Modal-overlay preemption

The settings tray sits on the top (`Overlay`) layer, painted above everything so the user can pull it down over any
content — but it must *yield* when a modal full-screen overlay takes the screen (a firing alarm; the startup screen).
The compositor owns this because it is the single source of truth for the layer stack.

`modal_overlays()` lists them: each mapped `is_fullscreen_blocker` on a layer *below* `Overlay` (so the tray never
counts itself). This is purely geometric — any full-screen overlay below the tray qualifies, so a new modal overlay
needs no wiring here and the tray needs no per-feature knowledge. Today the alarm, the startup screen, and the
firmware-upgrade blocker match. The startup screen also stays up through a Wi-Fi reconfiguration, and the tray can be
pulled down over it. The firmware blocker is the payoff for keeping this geometric: it preempts the tray without a line
of upgrade-specific code here or in the tray. The package card does not qualify: it is a corner surface that
deliberately leaves the scene usable. On the BMM100 the package surface takes the whole display and does qualify, which
costs nothing there — the board has no touchscreen, so there is no tray to preempt and no scene drag to suppress (see
[`overlays.md`](overlays.md)).

Like the neighbor-suppression check, a modal map/unmap happens during dispatch, not on a scene command, so the main loop
compares `modal_overlays()` against its last value each iteration (`preemption_change`). It emits `deck_settings_v1`'s
`preempted(1)` whenever an overlay is new, also while another is already up, so an alarm mapping over the startup screen
still retracts a tray pulled down over that screen, and `preempted(0)` once the last one goes. The tray retracts on
`preempted(1)` (see [`overlays.md`](overlays.md)). The signal is not cached for bind replay: the tray binds at startup
before any modal maps, and a preemption while the tray is hidden is harmless (a screen-edge overlay stays unmapped
unless revealed). Deliberately *not* used for this: tying it to the alarm specifically — that would make every future
modal overlay re-plumb the tray.

## Edge-reveal gesture

The swipe-from-edge reveal needs compositor-owned gesture detection. The gesture state (`touch_gesture.rs`) gains a
top/bottom edge candidate distinct from the horizontal scene drag. Its tuning constants:

| Constant                 | Value | Meaning                                                                    |
| ------------------------ | ----- | -------------------------------------------------------------------------- |
| `EDGE_HOT_ZONE_FRACTION` | 0.20  | The touch-down must start within the top (or bottom) 20% of the screen.    |
| `EDGE_ACTIVATION_DY`     | 40.0  | Downward (top) / upward (bottom) travel, in px, that activates the reveal. |
| `EDGE_MAX_X_DEVIATION`   | 150.0 | Horizontal drift budget; a diagonal swipe past this is not an edge reveal. |

Unlike the scene drag, which can begin anywhere on the screen, the edge gesture is deliberately edge-anchored so it does
not conflict with normal scene interaction. The recognizer checks the edge candidate **before** horizontal drag, so a
sufficiently vertical top-edge swipe wins even when its horizontal drift exceeds the scene-drag dead zone
(`DRAG_DEAD_ZONE = 15.0`); a mostly horizontal swipe in the top band still navigates scenes.

### Forward-then-cancel arbitration

The compositor reuses the exact touch arbitration the scene drag already uses. A touch-down inside the hot zone is still
forwarded immediately to the focused surface while the recognizer evaluates the candidate. If a reveal activates, the
compositor triggers the armed edge, latches the reveal, and sends `wl_touch.cancel` to the surface that had the
sequence, then owns the gesture (it simply reveals the panel — there is no finger-tracking). If the trigger fails or the
gesture does not activate, the edge candidate is rejected and the surface keeps the sequence as a normal touch. A
touch-down outside the hot zone never participates in the reveal. This keeps a single defined owner of the touch at
every moment and adds no separate input path.

A touch-down that lands scenes still moving on screen, an automatic slide or fade or a released swipe settling, reveals
no edge, and it reaches no widget, since the moving scenes may have carried one under the finger. An overlay that
appeared meanwhile, such as a ringing alarm, still takes it.

## `deck_screen_edge_v1` dispatch

The compositor creates the `deck_screen_edge_v1` global and tracks sessions. `get_auto_hide_screen_edge` validates that
the surface already has the layer-surface role (else `invalid_role`) and rejects a second registration for the same
surface (else `already_constructed`). Each session carries an `EdgeFlags { border, armed, revealed }`:

- `activate()` arms the edge and requests hide — sets `armed`, clears `revealed`, emits `hidden`.
- `deactivate()` shows the surface explicitly — clears `armed`, sets `revealed`, emits `revealed`, and damages the
  output.
- An edge gesture calls `try_trigger(border)`, which fires only when the border matches and the edge is armed; it then
  spends the arming (`armed = false`, `revealed = true`) and emits `revealed`. A spent edge must be re-armed with
  `activate()`.

## `deck_settings_v1` dispatch

The compositor creates the `deck_settings_v1` global and relays between the settings-tray overlay and bmc. Incoming
requests are queued and drained each loop pass into `SettingsCommand`s sent to bmc over the existing action channel:
`set_brightness(value)` is clamped to 0–100 first; `reconfigure_wifi` is forwarded as-is. Outgoing events
`brightness(value)` and `wifi_ap(ssid)` are emitted whenever bmc broadcasts a change, and the last value of each is
cached so a late-binding overlay receives the current state immediately on bind. Brightness is intentionally cached only
once a real value exists, so a cold cache does not snap the overlay's slider to 0 on bind; the WiFi-AP value is replayed
unconditionally (empty string when setup mode is inactive). The protocol shape and the reason bmc — not the overlay —
owns brightness are in [`protocols.md`](protocols.md).

The `preempted` event does not come from bmc: `set_preempted(active)` is called from the loop's modal-preemption check
(above) whenever `preemption_change` reports one, and fans out to bound v3 resources. It is not cached — see the
modal-preemption section for why a preemption needs no replay.

## `deck_alarm_v1` dispatch

The compositor creates the `deck_alarm_v1` global and relays between bmc's alarm domain and the alarm overlay, mirroring
the settings dispatch. `AlarmState` tracks the bound overlay resources, a `pending_actions` buffer, and a `ringing`
flag:

- Outgoing: `AlarmState::ring(time, period, label, snooze_allowed)` fans out `alarm_ringing` to every live resource and
  sets `ringing`; `stop()` fans out `alarm_stopped` and clears it. Both prune dead resources first, so a client that
  vanished without `destroy` is reaped on the next emit.
- Incoming: `snooze_alarm` / `dismiss_alarm` requests are buffered as `AlarmAction`s and drained each loop pass into
  lossless `AlarmCommand`s on a dedicated mpsc channel to bmc (not the lossy broadcast). `destroy` removes the session
  by resource identity.

bmc drives `ring` / `stop` through the `Compositor::broadcast_alarm_ring` / `broadcast_alarm_stop` trait methods (a
`bmc` startup task bridges `AlarmBus` events and the overlay); the drained commands flow back as `AlarmCommand::Dismiss`
/ `Snooze`. See [`protocols.md`](protocols.md) for the responsibility split.

### No-overlay / crash fallback

An alarm must never ring with no way to silence it, even if no overlay is bound at fire time or the overlay client dies
mid-ring. When `ring` fires the loop arms a watchdog (`arm_alarm_fallback`): it seeds a "no live overlay since" instant
if none is bound, then polls every `ALARM_FALLBACK_POLL` (1 s). `AlarmState::has_live_overlay()` reports whether any
bound resource is still alive; with none for `ALARM_FALLBACK_GRACE` (2 s) the compositor auto-dismisses (queues a
`Dismiss` as if the overlay had requested it). Independently, while an alarm is ringing with no live overlay, *any*
touch dismisses it immediately (and is consumed, not routed into gestures). `stop` / dismissal cancels the watchdog.
This is why only the alarm overlay binds `deck_alarm_v1`: `has_live_overlay()` counts bound resources, so a passive
listener binding the protocol would mask a real crash — the settings tray instead learns about a firing alarm through
the generic `deck_settings_v1` preemption above, not by binding `deck_alarm_v1`.

## `deck_device_info_v1` dispatch

The compositor creates the `deck_device_info_v1` global and fans bmc's device lifecycle out to every bound client
(`device_info.rs`). Its one incoming request, `finish_setup`, is queued as a `DeviceInfoCommand` for bmc; otherwise bmc
owns the lifecycle and its recovery policies, and the overlay only renders. Its Wi-Fi requests go over
`deck_wifi_setup_v1`, below.

bmc pushes state through three `Compositor` trait methods — `broadcast_device_state`, `broadcast_setup_progress`, and
`broadcast_access_point` — which arrive as `CompositorCommand`s and land in `DeviceInfoState`. The last value of each
event is cached and replayed on bind (the `device_state` only once bmc has reported one, so an early-bound overlay waits
instead of guessing). `broadcast_report_ip` is the fourth and the exception: an IP-report button press fans straight out
to the live v2 clients and is stored nowhere. `broadcast_finish_setup_failed` answers a `finish_setup` bmc refused or
failed the same way, to the live v3 clients. Two things the cache does beyond storing the latest value, both so a
*restarted* overlay is not handed a past moment as if it were current: the `setup_progress` replay downgrades
announcement steps to `idle`, and `device_state` carries a `boot_flow_delivered` flag that latches once an operational
state has reached a client. See [`protocols.md`](protocols.md) for the reasoning. The events are fed by the device-info
listener in `bmc/src/startup.rs`, which mirrors the `BmcState`, forwards `InitialSetup` transitions the moment they
happen, resolves the setup-AP SSID/URL when the AP watch flips, and carries the stable-26.02 recovery policies —
broadcasting `unexpected_error` before acting, flagged with whether it is about to restart the device. Resolving the AP
runs in its own task: the SSID and address waits together run to half a minute, and the listener has to keep forwarding
setup transitions while they do.

## `deck_upgrade_v1` dispatch

The compositor creates the `deck_upgrade_v1` global and fans bmc's upgrade display projection out to every bound client.
It carries no incoming requests: bmc owns upgrade decisions, and the overlays only render.

bmc pushes state through the `Compositor::set_upgrade_state(UpgradeRunSnapshot)` trait method, which arrives as a
`CompositorCommand::SetUpgradeState` and lands in `UpgradeState::set`. Each snapshot wholly replaces the previous one —
there is no incremental update path, which is what lets a client discard a malformed sequence and keep its last coherent
view.

When the display watch has no snapshot, bmc calls `Compositor::clear_upgrade_state`. `Compositor::clear_upgrade_state`
arrives as a `CompositorCommand::ClearUpgradeState` and lands in `UpgradeState::clear`. The compositor discards the
cached current snapshot and sends `cleared` only to clients bound at protocol version 2, so a version 1 client keeps its
last view.

`UpgradeState` splits into a pure `UpgradeCache` (snapshot plus deadline, unit-testable without Wayland resources) and
the resource list. Two behaviors live in the cache:

- **Bind replay.** The current snapshot is cached and replayed to each newly bound resource. This is the opposite of
  `deck_settings_v1`'s `preempted`, which is deliberately not replayed: the tray is guaranteed to be bound before any
  modal maps, whereas upgrade overlays and the startup screen bind at their own times and must be able to learn about a
  run already in progress.
- **Deadline ownership.** A terminal snapshot gets a deadline of `now + TERMINAL_LIFETIME` on first arrival, and a later
  snapshot of the *same* `generation` reuses it rather than restarting it, so a coalesced re-send cannot extend the
  screen. Each replay recomputes `remaining_ms` against that deadline; once it has passed, `events()` yields nothing and
  the terminal state is simply not replayed.

`generation` is what distinguishes a re-send of the current run from a genuinely new one: a new generation replaces an
expired terminal snapshot, and a new *running* generation replaces a terminal snapshot without emitting terminal events
for it.

Snapshots are serialized into a `WireEvent` list bracketed by `started` / `snapshot_done` (see
[`protocols.md`](protocols.md)) and emitted to each live resource, pruning dead ones first, as the alarm dispatch does.

## `deck_platform_v1` dispatch

The compositor creates the `deck_platform_v1` global at version 5 and answers every bind with one `capabilities` event,
without the `cable_parks_setup_ap` bit below v4, followed on a v2 resource by one `product_name` event, on a v3 resource
by one `display_info` event and on a v5 one by `system_version` and `packages_version` (`platform.rs`). `main.rs` reads
the system version and hands it over before the compositor starts (`EglCompositor::with_system_version`). bmc hands over
the packages version at start and again after each package upgrade (`Compositor::broadcast_packages_version`), and the
compositor tells every bound v5 resource when it changes. The rest is computed once, in `CompositorState::new`, from the
profile the compositor was started with — the `HardwareCapabilities` that `Compositor::hardware_capabilities` also
reports to bmc, `Product::display_name`, and the profile's logical display size and shape — so a product gains a
capability, a name or a display in `bmc-platform` and nowhere else. There is no incoming request beyond `destroy`, and
apart from the packages version nothing in it changes; the bound resources are kept, and pruned of dead ones, only to
tell them a new packages version. See [`protocols.md`](protocols.md) for the bit layout.

## `deck_localization_v1` dispatch

`localization.rs` takes its share of the settings bmc broadcasts to the widgets (`LocalizationState::on_setting`): the
languages and the language, the clock, the first day of the week and the time zone. It caches each and replays it on
bind. bmc broadcasts the languages only on a device with the i18n marker, and until it has, a `set_language` is dropped
here, since bmc itself checks a tag only against the language packs it loaded.

## `deck_alarm_management_v1` dispatch

The compositor creates the `deck_alarm_management_v1` global where the hardware's `alarm_supported` is set, the flag
that decides whether bmc runs its alarm backend at all (`alarm_management/`). It mirrors the Wi-Fi setup dispatch:

- Incoming: the requests are buffered as `AlarmManagementCommand`s and drained each loop pass into a dedicated mpsc
  channel to bmc. Each carries a ticket of the compositor's own, under which it remembers which resource asked with
  which serial.
- Outgoing: bmc hands the ticket back with `answer_alarm_edit` or `answer_draft_ring`, so the answer goes to the client
  that asked and bmc never sees a Wayland object. A client that has gone by then gets nothing. A request the compositor
  could not hand to bmc is answered here, an edit as `failed` and a question with no ring.

`broadcast_alarms` is cached and replayed on bind. On bmc's side one task (`bmc/src/alarm_management/`) follows the
alarm list watch and carries out the requests, so the list that shows a change always goes out before its answer, and
lists never overtake each other.

## `deck_scene_management_v1` dispatch

The compositor creates the `deck_scene_management_v1` global where the hardware has a `slot_grid`, and sends that grid
first on bind. It mirrors the alarm management dispatch:

- Incoming: the requests are buffered as `SceneManagementCommand`s and drained each loop pass into a dedicated mpsc
  channel to bmc, each under a ticket of the compositor's own. A `save_scene` carries the widgets its
  `deck_scene_layout_v1` held when the save was sent; the layout object itself never reaches bmc.
- Outgoing: bmc hands the ticket back with `answer_scene_request`, so the answer goes to the client that asked. A
  request the compositor could not hand to bmc is answered here as `failed`.

`broadcast_installed_widgets` and `broadcast_scenes` are cached and replayed on bind. On bmc's side one task
(`bmc/src/scene_management/`), spawned only where the display has a slot grid, sends both lists after every change to
the scenes or the installed widgets and whenever the scene on screen changes, and carries out the requests through the
scene controller the web app shares, so the list that shows a change always goes out before its answer.

## `deck_wifi_setup_v1` dispatch

The compositor creates the `deck_wifi_setup_v1` global only on the Deck, and relays between the device-info overlay and
bmc (`wifi_setup.rs`). It mirrors the alarm dispatch:

- Incoming: `scan`, `connect(join, id, password)` and `connect_hidden(join, ssid, encryption, password)` are buffered as
  `WifiSetupCommand`s and drained each loop pass into a dedicated mpsc channel to bmc. Each join's `deck_wifi_join_v1`
  object is held under a `WifiJoinId` the command carries, until bmc answers it. `connect_hidden`'s encryption is mapped
  to bmc's `EncryptionType` here, and one outside the enum posts `invalid_encryption`. An unknown request is logged by
  opcode, since a later request's arguments may hold a password, and `WifiSetupCommand`'s `Debug` redacts the passwords
  the connects carry.
- Outgoing: bmc calls `broadcast_wifi_scan` and `answer_wifi_join`, which arrive as `CompositorCommand`s. A scan goes
  out to every live resource as its `network` events and one `scan_done`, or as one `scan_failed`, after pruning dead
  resources. bmc answers every join, as `started` or `declined`, on the one object its `WifiJoinId` names. A connect the
  compositor could not hand to bmc is declined there as `unavailable`, so no join waits for an answer that cannot come.

Only `setup_client` is cached: it is replayed on bind and sent again only when it changes. A scan is a one-shot answer,
stale by the time a later client binds, so it is not cached. bmc's setup-screen refresh calls
`broadcast_wifi_setup_client` with its first known reading, then whenever a client joins or leaves the AP. bmc's
device-info listener sends `false` when the setup ends, so a client that was on the AP is not replayed into the next
setup.

bmc's side is `bmc/src/wifi_setup.rs`, a task started from `bmc/src/startup.rs` that answers each command in turn. It
reads the device state afresh for every command, hands out the network ids, and starts a join through
`InitialSetup::connect_to_wifi`, the web wizard's own. See [`protocols.md`](protocols.md) for the responsibility split.
