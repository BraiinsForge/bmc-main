# Overlay Protocols

System overlays use small Wayland protocols beyond `wlr-layer-shell`, each its own crate at the workspace root
(`deck-screen-edge-v1/`, `deck-settings-v1/`, `deck-device-info-v1/`, `deck-alarm-v1/`, `deck-upgrade-v1/`,
`deck-platform-v1/`, `deck-wifi-setup-v1/`, `deck-alarm-management-v1/`, `deck-scene-management-v1/`,
`deck-localization-v1/`) beside `bmc-widget-protocol`. They are shared between the compositor and the overlay framework,
so they do not live under `system-overlays/`. Each crate carries the `.xml` and generates both server and client
bindings with `wayland_scanner` (`generate_server_code!` / `generate_client_code!`), matching the `bmc-widget-protocol`
convention.

The first two are forks with deliberately renamed interfaces. The device-info, alarm, alarm management, scene
management, upgrade, platform, localization and Wi-Fi setup protocols are Deck-owned. The `deck_` prefix follows the
`deck_widget` precedent of not impersonating someone else's protocol: the contracts differ from their upstreams, so
keeping the upstream interface names would mislead the next reader into assuming upstream semantics. The compositor-side
dispatch for each is in [`compositor-integration.md`](compositor-integration.md); the client-side binding is in
[`framework.md`](framework.md).

## `deck_screen_edge_v1`

Forked from `kde-screen-edge-v1`. It associates an auto-hide reveal action with a screen edge for a layer surface: the
surface is hidden, and the compositor reveals it on an edge swipe. KDE does the gesture detection in the compositor with
the client uninvolved in detection; this protocol adopts the same division.

**The fork's divergences from upstream:**

- The surface is **hidden by default and holds no buffer while hidden**. Upstream assumes the surface keeps its buffer
  so the compositor can reveal it instantly; this fork trades that instant reveal for zero allocation while hidden
  (allocate-on-reveal, free-on-hide).
- Two events, `revealed` and `hidden`, are **added** so the hosted overlay knows when to allocate/animate and when to
  free buffers — upstream un-hides silently.
- Left/right borders are **omitted**; only top and bottom are defined, because horizontal gestures conflict with scene
  navigation.

### `deck_screen_edge_manager_v1` (version 1)

Requests:

- `destroy` — Destructor. Does not destroy objects created with the manager.
- `get_auto_hide_screen_edge(id: new_id, border: uint (enum), surface: wl_surface)` — `invalid_border` for an
  out-of-range border; `invalid_role` unless `surface` already has the layer-surface role; `already_constructed` if
  `surface` already has an auto-hide screen edge.

The `border` enum is `top = 1`, `bottom = 2`. A top reveal is a downward gesture; a bottom reveal an upward one. The
`error` enum is `invalid_border` (border out of range), `invalid_role` (surface lacks the layer-surface role), and
`already_constructed` (the surface already has an auto-hide screen edge — per-surface uniqueness).

### `deck_auto_hide_screen_edge_v1` (version 1)

Requests:

- `destroy` — Destructor.
- `deactivate` — Disarm the edge and request the surface be shown; the compositor emits `revealed`.
- `activate` — Arm the edge and request the surface be hidden; the compositor emits `hidden`. A spent
  (already-triggered) edge is re-armed with this.

Events:

- `revealed` — The edge gesture fired (or `deactivate` was called). The client allocates, renders, and attaches a
  buffer. The arming is now spent.
- `hidden` — The client attaches a NULL buffer and frees its DMA-BUFs.

**Responsibility split.** Layer-shell owns *placement* — the layer surface's anchor/size/exclusive-zone fix where the
panel lives; the `wl_surface` argument to `get_auto_hide_screen_edge` is only an association. screen-edge owns
*visibility and the trigger* — arming, hiding, and reveal. This is why `get_auto_hide_screen_edge` raises `invalid_role`
unless the layer-surface role is already set.

## `deck_settings_v1`

Re-homed from the BDK-343 btc-prague branch, where it lived inside `bmc-widget-protocol` and was bound by a settings
*widget*. Here it is a standalone protocol bound only by the settings-tray layer-shell overlay. It is a lightweight
compositor-relayed IPC for system state the overlay must not touch directly: the target platform (OpenWrt/ARMv7) has no
D-Bus/PipeWire/UPower, and bmc owns the hardware drivers, so the overlay relays control through the compositor.

The BDK-343 `dismiss` request is **dropped** in the re-home: hide is owned by `deck_screen_edge_v1` (`activate()` →
`hidden`), so a compositor-driven dismiss is redundant.

### `deck_settings_v1` (version 4)

The main members; the `.xml` has the v2 controls (volume, night mode, restart, `capabilities`) and every detail.

| Member                            | Kind    | Since | Notes                                                               |
| --------------------------------- | ------- | ----- | ------------------------------------------------------------------- |
| `set_brightness(value)`           | request | 1     | 0–100; bmc applies it night-mode-aware                              |
| `reconfigure_wifi`                | request | 1     | Enter WiFi setup mode; progress via `wifi_ap`                       |
| `brightness(value)`               | event   | 1     | Effective 0–100; on bind and on change                              |
| `wifi_ap(ssid)`                   | event   | 1     | Setup-AP SSID, empty when inactive; on bind and on change           |
| `preempted(active)`               | event   | 3     | Modal overlay maps or the last one clears; tray retracts, no replay |
| `restart_declined_reason(reason)` | event   | 4     | Tray words it; below 4, `restart_declined` in English               |

**Responsibility split.** The overlay sends `set_brightness` / `reconfigure_wifi` (and the v2 controls); the compositor
forwards them to bmc over the existing action channel and emits `brightness` / `wifi_ap` (and the v2 events) back when
bmc broadcasts. The compositor caches the last brightness and SSID so a late-binding overlay receives current values
immediately on bind. Brightness is applied by bmc night-mode-aware — bmc owns the *effective* value — which is exactly
why the overlay routes through bmc rather than writing the backlight sysfs itself.

`preempted` is different in kind: it does not come from bmc but from the compositor's own view of the layer stack, and
it is *generic* — any full-screen modal overlay drives it, so the tray learns "something took the screen" without
binding that overlay's protocol. Only the settings-tray binds `deck_settings_v1`, so this compositor→tray signal rides
its existing channel rather than a new protocol. The modal-preemption policy (which surfaces count, and when it is
emitted) is in [`compositor-integration.md`](compositor-integration.md).

## `deck_device_info_v1`

New for the device-info overlay. bmc owns the device lifecycle (setup mode, WiFi provisioning) and its recovery
policies, and this interface mirrors that state to the overlay for display. The one thing the overlay asks of bmc on it
is `finish_setup`, which finishes the setup from the settings step's screen. The network list's scans and joins and a
language pick go over protocols of their own, and the rest of what the user can trigger from these screens is either
overlay-local (touch dismiss of the operational flow) or owned by bmc's own policy timers.

### `deck_device_info_v1` (version 3)

Version 2 adds `report_ip`, which the IP-report button drives. Version 3 adds `finish_setup` and `finish_setup_failed`,
which the settings step's *Continue with defaults* drives.

Requests:

- `destroy` — Destructor.
- `finish_setup` — Since v3. Finish the setup with the settings the device has. Success is the `device_setup_success`
  step of `setup_progress`; a refusal or a failure is `finish_setup_failed`. bmc refuses it outside the settings step
  and on a miner, which takes its pool on the settings page.

Events:

- `device_state(state: uint (enum), boot_flow_delivered: uint)` — bmc's `BmcState`; selects the flow. Emitted on bind
  and on change. See "Once-per-session" below.
- `setup_progress(state: uint (enum), wifi_ssid: string)` — Setup-flow transition (`InitSetupState` + an `idle` entry,
  with the two `unexpected_error` variants split into their own entries). SSID set only for `connecting_to_wifi`.
- `access_point(ssid: string, setup_url: string)` — Setup-AP SSID and wizard URL, e.g. `http://10.0.0.21/`. An empty
  SSID with the cable's URL where the wizard is reached over the cable. Both empty while neither is reachable.
- `report_ip` — Since v2. The user pressed the IP-report button. The overlay raises its operational connect-info screen.
  Edge-driven; not replayed on bind. See "The IP-report button" below.
- `finish_setup_failed` — Since v3. A `finish_setup` was refused or failed. Every v3 client gets it, not only the one
  that asked. Edge-driven; not replayed on bind.

**Replay-on-bind.** The last value of each of the three state events is cached compositor-side and replayed on bind, so
a late-binding overlay starts from the complete picture; `report_ip` and `finish_setup_failed` are not states and are
never replayed (see "The IP-report button" below). `device_state` is replayed only once known — an overlay bound before
bmc is up keeps waiting instead of acting on a guessed lifecycle state. `access_point` replays empty strings while the
AP is down (mirroring `wifi_ap`).

`setup_progress` is the one event that is **not** replayed verbatim, because it is the only one describing a
*transition* rather than a current condition. The replay carries only the steps a client cannot reconstruct from the
other events — both `unexpected_error` entries, since nothing else says the device is stuck, and `connecting_to_wifi`,
since mid-join the lifecycle state still reads `factory_default` and its screen advertises an access point the join has
already taken down. Everything else replays as `idle`: a finished setup or reconfiguration is an announcement, and
replaying it makes a client that binds later congratulate the user again long after the fact, while the screens the
remaining steps lead to are reached anyway from `device_state` plus the station address.

**Once-per-session boot screens.** `boot_flow_delivered` is nonzero once an operational lifecycle state has actually
reached a client in this compositor session. The operational connect screens (and the post-upgrade "Update Finished"
screen that opens them) are a boot sequence, not a standing condition — a restarted overlay binds with no memory, so
without this flag every restart would replay the whole sequence over the scenes, and would undo a dismissal that had
already sent it away. It is deliberately a property of the *feed*, not of the receiving client: it latches once and
rides every later `device_state` event, which is what makes it immune to the client-side latest-wins event slots (a
per-bind-only value could be overwritten by a live event arriving in the same dispatch round). Screens reflecting a
standing condition — the whole setup flow — ignore it and are re-derived on every bind. Latching is gated on a live
resource, so a broadcast that reaches nobody (bmc up before the overlay host) does not burn the sequence.

**Responsibility split.** bmc broadcasts through the `Compositor` trait (`broadcast_device_state` /
`broadcast_setup_progress` / `broadcast_access_point`), fed by the device-info listener in `bmc/src/startup.rs`; the
screen-hold timing lives entirely in the overlay — for the transitions it sees. `setup_progress` also carries a Wi-Fi
join made while operational (`SetWifi`): `connecting_to_wifi`, then `wifi_connection_success` or
`wifi_connection_failed`. The client slots are latest-wins, one per event kind (`surface.rs`), so two `setup_progress`
transitions landing in a single dispatch round collapse to the second and the first never gets a screen. That is a real
gap in "the overlay owns the hold", not a rounding error, but it costs a screen only where two steps are microseconds
apart: a join that fails on the spot rather than after trying. A queue would fix it and has not been needed. The
`access_point` event deliberately duplicates the settings protocol's `wifi_ap` (bmc broadcasts once, the compositor fans
out to both) so the device-info overlay does not bind `deck_settings_v1`, which carries tray semantics (preemption,
brightness). A retry/reconfigure control on the failure screens was considered and dropped — recovery lives in the
settings tray — and would be a version bump adding a request.

**The IP-report button.** `report_ip` is the one event that describes neither a condition nor a transition: it is bmc
asking for a screen on the user's behalf after a short press. Nothing caches it, nothing replays it, and it carries no
address; the event's description in the protocol XML has the reasoning for both. What the overlay shows in answer, and
when it declines, is in [`overlays.md`](overlays.md) under "IP-report button".

## `deck_alarm_v1`

New for the firing-alarm overlay (`bmc-overlay-alarm`). A lightweight compositor-relayed IPC that shows a ringing alarm
and returns the user's dismiss/snooze. Like `deck_settings_v1` it exists because bmc — not the overlay — owns the alarm
domain (the scheduler, snooze bookkeeping, and audio), so the overlay relays through the compositor's Wayland connection
rather than reaching into bmc directly.

### `deck_alarm_v1` (version 1)

Requests:

- `snooze_alarm` — Ask the compositor to snooze the ringing alarm.
- `dismiss_alarm` — Ask the compositor to stop (dismiss) the ringing alarm.
- `destroy` — Destructor.

Events:

- `alarm_ringing(time: string, period: string, label: string, snooze_allowed: snooze (enum))` — An alarm fired. Carries
  what the overlay renders: the scheduled time and its day period as the device language writes them (`7:30` with `am`,
  the period empty in 24-hour mode), the label (empty if unset), and whether the Snooze button is shown.
- `alarm_stopped` — The alarm stopped for a reason the overlay did not initiate (timeout, dismissal elsewhere, or bmc
  fallback). The overlay unmaps.

**Responsibility split.** The overlay sends `dismiss_alarm` / `snooze_alarm`; the compositor forwards them to bmc as
lossless `AlarmCommand`s (a dedicated mpsc channel, not the lossy broadcast used for scene events), and bmc's alarm
controller acts. bmc's `AlarmEvent`s are translated the other way into `alarm_ringing` / `alarm_stopped`.
`snooze_allowed` is computed by bmc — `not_allowed` when the alarm has no snooze options or its snooze count has reached
the configured limit — and the limit is *also* enforced in the controller, so the overlay's hidden button is UI, not the
sole guard. The compositor tracks a `ringing` flag and the set of bound overlay resources to drive its no-overlay/crash
fallback ([`compositor-integration.md`](compositor-integration.md)).

## `deck_upgrade_v1`

New for the upgrade-progress overlays (`bmc-overlay-upgrade`). It relays bmc's `UpgradeRunSnapshot` to whichever
overlays are bound. During a live run, that snapshot projects the local `UpgradeRunState` on self-managed products or
Boser's upgrade state on `boser_managed` products. On either product class, startup can also call
`RunStatusService::publish_post_reboot_success` after consuming the firmware or service upgrade marker
(`/etc/upgrade_result` for firmware). See [Managed Upgrades](../upgrades.md#managed-upgrades) for why the Boser
projection does not also present a retained completion. The interface is one-way — the overlays never drive an upgrade,
so it carries no request beyond the destructor.

Unlike the alarm, this is a *broadcast* protocol rather than a relay for one owning overlay: the two upgrade surfaces
and the startup screen all bind it, and each decides for itself what a snapshot means.

### `deck_upgrade_v1` (version 3)

Version 3 adds the `rebooting` phase: the run has handed the device over to its reboot, which is no longer the flashing
that can still fail. A client bound below version 3 is sent `firmware_applying` in its place.

Requests:

- `destroy` — Destructor.

Events:

- `started(kind: kind (enum))` — Opens a snapshot and fixes its presentation kind (`packages` or `firmware`).
- `phase(phase: phase (enum))` — The current stage. A new phase starts a new progress interval and clears any prior
  progress.
- `download_progress(downloaded_bytes_hi/lo: uint)` — Bytes downloaded with no known total — an indeterminate bar.
- `download_progress_with_total(downloaded_bytes_hi/lo: uint, total_bytes_hi/lo: uint)` — Bytes downloaded and the total
  — a determinate bar.
- `succeeded(remaining_ms: uint)` — Terminal success, with how long it still has on screen.
- `failed(remaining_ms: uint)` — Terminal failure, with how long it still has on screen.
- `snapshot_done` — Closes the snapshot; the client commits it.
- `cleared` — Since v2. Discards any staged candidate and hides the current presentation.

**Snapshot framing.** Wayland dispatch batches events, so a client that acted on each event as it arrived could paint a
phase from one snapshot with a byte count from the next. Every snapshot is therefore bracketed by `started` and
`snapshot_done`, and a client ignores anything outside that bracket and commits only on `snapshot_done`. A sequence with
an invalid enum value or bad ordering is discarded whole and the client keeps its last coherent view.

`cleared` is not snapshot-framed: a version 2 client acts on it immediately, discarding any unfinished candidate and its
current presentation. The compositor skips a version 1 client, which keeps its last snapshot.

**Byte counts.** Wayland has no 64-bit integer argument, so each byte count is split into two `uint` words (`_hi` /
`_lo`) rather than truncated to 32 bits.

**Responsibility split.** bmc owns every upgrade decision; the protocol carries presentation only. `remaining_ms` is one
consequence: how long a finished upgrade stays on screen is decided by bmc's display projection, and the compositor
recomputes the remainder against the cached deadline on each replay so a client binding late gets the time actually
left, not a fresh full interval.

## `deck_platform_v1`

New for the mining-status pickaxe, and generic on purpose: it carries the subset of the hardware platform's capability
set that system overlays consume, since version 2 the product's display name, since version 3 the display's size and
shape, since version 4 whether a plugged-in cable takes the setup AP down, and since version 5 the system and packages
versions. The capabilities come from `bmc_platform::HardwareCapabilities`, which bmc also serves to browsers as
`window.SYSTEM.capabilities`, so an overlay can gate a function on what the board supports without reading the product
name itself; the name is for copy that addresses the user ("Your Braiins Deck is connected!"), and no client branches on
it. A capability needed by an overlay goes here first, unless it comes with a protocol of its own, whose global is then
offered only where the board has it, as `deck_wifi_setup_v1` and `deck_alarm_management_v1` are (see the "Geometry
versus capability" rule in [`README.md`](README.md)); `deck_settings_v1`'s own `capabilities` bitfield predates it and
stays where it is because its bits describe controls the tray offers, not the board.

### `deck_platform_v1` (version 5)

Requests:

- `destroy` — Destructor.

Events:

- `capabilities(capabilities: uint (enum bitfield))` — Emitted exactly once per resource, as the first event on bind;
  static for the compositor's lifetime.
- `product_name(name: string)` — Since v2. The product's marketing name ("Braiins Deck", "Braiins Mini Miner"). Emitted
  exactly once per resource, right after `capabilities`; static for the compositor's lifetime. A label for copy, never a
  gate.
- `display_info(width: uint, height: uint, shape: uint (enum))` — Since v3. The panel's logical size and shape
  (`rectangular = 0`, `round = 1`). Emitted exactly once per resource, right after `product_name`; static for the
  compositor's lifetime.
- `system_version(version: string)` — Since v5. The version the web app shows as the system version. Emitted once per
  resource, right after `display_info`; static for the compositor's lifetime. Left out on a device that cannot tell its
  version.
- `packages_version(version: string)` — Since v5. The version the web app shows as the packages version, the BMC
  application's own. Sent right after `system_version`, and again whenever a package upgrade installs another. Left out
  on a device that cannot tell its version.

The `capability` bitfield is `wifi = 1`, `ethernet = 2`, `mining = 4` (the board mines, and a BOS API answers on the
local host), `boser_managed = 8` (boser owns the device configuration), and since v4 `cable_parks_setup_ap = 16` (a
plugged-in cable takes the setup AP down, the same fact bmc picks its setup AP owner from), which a resource bound below
v4 never sees. A client decodes unknown bits with `from_bits_truncate`, so a newer compositor adding a bit does not cost
the known ones.

**Responsibility split.** The compositor derives the bitfield and the name from the `HardwareProfile` it was started
with (`platform.rs`, `caps_wire` and `Product::display_name`), so there is no second per-product table to keep in step.
The system version is read before the compositor starts and handed to it; bmc hands over the packages version at start
and after each package upgrade, so the compositor keeps its bound resources to tell them when it changes. On the client
side the framework delivers the set through `SystemOverlay::on_platform_capabilities` and the name through
`SystemOverlay::on_platform_product_name`, both before any other protocol's events and before the first `tick`, gated on
`uses_platform`, the same way the tray receives `SettingsCaps`. The device-info overlay is the consumer of the name: it
addresses the user by it and picks its wording and artwork from the `wifi`, `ethernet` and `mining` bits. The settings
tray reads `cable_parks_setup_ap` to decide whether a cable hides its setup view. The framework binds the protocol for
every overlay and keeps `display_info` for itself: it becomes the `shape` of the `OverlayViewport` passed to `render`,
round only for a surface that covers the whole panel.

Anything else the board can tell an overlay about itself goes here as a version bump, not as a protocol of its own.

## `deck_wifi_setup_v1`

New for setting up Wi-Fi from the device's own screen: the device-info overlay scans, lists the networks and joins the
one the owner picks. Like `deck_alarm_v1` it is a relay, because bmc owns the Wi-Fi driver and the setup's join. Only
the device-info overlay binds it. That holds by construction rather than by a client filter, which no global has: a wasm
widget has no host call that reaches a Wayland global, and a native widget is first-party code, trusted as it is with
`deck_settings_v1`.

### `deck_wifi_setup_v1` (version 1)

Requests:

- `destroy` — Destructor.
- `scan` — Answered by `network` events and one `scan_done`, or by one `scan_failed`, sent to every bound client.
- `connect(join: new_id deck_wifi_join_v1, id: uint, password: string?)` — Join the network a `network` event named. The
  `join` object answers only this request, with `started` or `declined`. An open network ignores any password, and a
  secured one given none or an empty one is declined as `missing_password`.
- `connect_hidden(join: new_id deck_wifi_join_v1, ssid: string, encryption: encryption (enum), password: string?)` —
  Join a network by name, for one no scan lists. Answered like `connect`, and a blank name is declined as
  `missing_name`. The `encryption` entries are the web wizard's seven, `none` to `wpa2_wpa3`, and a value outside them
  is the `invalid_encryption` protocol error.

Events:

- `network(id: uint, ssid: string, signal_dbm: int, secured: uint)` — One entry of a scan. A name arrives once per
  encryption it is broadcast with.
- `scan_done` — Closes the entries that arrived since the last one.
- `setup_client(joined: uint)` — Whether a client has joined the setup AP. Emitted on bind and on each change.
- `scan_failed` — A scan that failed or was refused. Unlike a `scan_done` with no entries, it says nothing of which
  networks are around, so the last scan's list stands.

### `deck_wifi_join_v1` (version 1)

The answer to one `connect` or `connect_hidden`, like `wl_callback` for a sync. It has no requests, carries exactly one
of its two events, and the compositor destroys it after that event. Only the client that asked hears it, so neither
another client's join nor one from the web wizard can answer it.

Events:

- `started` — The join began. Its progress follows on `deck_device_info_v1`'s `setup_progress`.
- `declined(reason: decline_reason (enum))` — The join was refused before it began: `busy`, `unknown_network`,
  `not_in_setup`, `missing_password`, `missing_name`, or `unavailable` when the compositor could not hand the request to
  bmc.

**Ids, not names.** A `network` carries bmc's id for its name and encryption, and `connect` sends the id back. The
overlay handles an encryption type only for a network typed in by hand, and two entries with one name keep distinct ids.
An id keeps its value across scans for as long as bmc runs, so a list drawn from an older scan still joins the network
it shows.

**Responsibility split.** The compositor advertises the global only on the Deck, the one product whose setup was
designed to run on its screen. So a bound global is itself the answer: the framework tells the overlay through
`on_wifi_setup_offered` as it binds it. bmc scans only in the Wi-Fi setup, factory default or reconfiguration. A scan
that fails, or one asked for outside the setup, is answered with `scan_failed`, so the overlay's wait always ends. A
`connect` or `connect_hidden` goes through the same join the web wizard uses, so it reports its progress on
`deck_device_info_v1`'s `setup_progress`. It is declined as `busy` while another join, or a switch to the cable, is
under way. bmc leaves out entries with no signal, and the compositor sends a NUL in any name as U+FFFD, since the wire
cannot carry one. Which of the rest the list shows, one row per name and lock state at its strongest and without the
setup AP itself, is the overlay's call. bmc learns of a joined client by asking the driver for the AP's associated
clients (`iwinfo assoclist` on nl80211, once `iwinfo info` shows the radio serving as the AP) every two seconds. It asks
in factory default and reconfiguration, and only while the AP itself is up: an AP that goes down reads as no client. A
reading that fails, or takes longer than those two seconds, leaves the last one standing. The ESP32 backend cannot list
the clients, so there `setup_client` stays `false`.

## `deck_alarm_management_v1`

New for managing the device's alarms on its own screen: the settings tray lists them and adds, changes, switches and
deletes them. It is a relay like `deck_alarm_v1`, which stays the ringing screen's Stop and Snooze. The compositor
advertises the global only where the product has alarms, so binding it is the capability check.

### `deck_alarm_management_v1` (version 1)

| Member                                                                                                               | Kind    | Notes                                             |
| -------------------------------------------------------------------------------------------------------------------- | ------- | ------------------------------------------------- |
| `add_alarm`, `edit_alarm`, `set_alarm_enabled`, `remove_alarm`                                                       | request | Each carries a `serial`                           |
| `alarm_result(serial, outcome, id)`                                                                                  | event   | Exactly one per alarm request, to the asker       |
| `alarms_begin`, `alarm(id, hour, minute, days, enabled, next_ring_utc, next_ring_weekday, ring_kind)`, `alarms_done` | event   | One complete list; on bind and after every change |
| `query_draft_ring(serial, hour, minute, days)`                                                                       | request | When would this ring if saved now                 |
| `draft_ring(serial, next_ring_utc)`                                                                                  | event   | Exactly one per question, to the asker            |

The overlay lists and edits the alarms without a time zone of its own. bmc sends each alarm with its next ring, worked
out where the zone is: a UTC instant (Unix seconds; Wayland has no 64-bit integers) and the weekday the device's clock
shows then, 0 and `none` while the alarm is off or bmc has no ring worked out for it, and whether that ring is a pending
snooze (`ring_kind`). For a draft that bmc has not seen, the editor's "Rings in" line asks with `query_draft_ring`, and
bmc answers from the cron rule the alarm would be scheduled by, so the line holds across a DST switch too. The tray asks
again when the draft or the device's time zone (`deck_localization_v1`) changes, one question at a time. Days travel as
the `days` bitfield, and none set rings once.

Every alarm request carries a `serial` the overlay picks and gets exactly one `alarm_result` back with it, so a Save, a
switch flip or a delete knows how it ended and an add learns the new alarm's id. A change a request made is already in
the list sent before its answer. The outcome is a kind the overlay words itself, as `restart_declined_reason` is: `ok`,
`not_found`, or a refusal naming the step that failed, `not_saved` for storing the change and `not_scheduled` for
setting the alarm to ring or taking it off, with `failed` for any other. A request with no answer in time the tray takes
as refused, and says it took too long. An add it said that about must not ring later: if bmc adds the alarm after all,
the tray answers the late `ok` with a `remove_alarm`, so a second Save leaves one alarm. A late edit stands. The
new-alarm defaults (sound, snooze, enabled) are bmc's, shared with the web app; an edit changes the time and days and
turns the alarm on, since a time set for an alarm is one it is meant to ring at.

## `deck_scene_management_v1`

New for managing the device's scenes on its own screen: the settings tray lists them, switches them on and off, changes
their order, lays out their widgets and deletes them. It is a relay like `deck_alarm_management_v1`. The compositor
advertises the global only where the display has a slot grid, so binding it is the capability check, and the grid itself
is the first event a client hears.

### `deck_scene_management_v1` (version 1)

| Member                                                                                                  | Kind    | Notes                                                   |
| ------------------------------------------------------------------------------------------------------- | ------- | ------------------------------------------------------- |
| `slot_grid(columns, rows)`                                                                              | event   | Once, on bind, ahead of any list                        |
| `installed_widgets_begin`, `installed_widget(widget_type, name, sizes)`, `installed_widgets_done(room)` | event   | One complete list, ahead of every scene list            |
| `scenes_begin`, `scene(scene_id, revision, enabled, current)`, `scene_widget(...)`, `scenes_done`       | event   | One complete list; on bind and after every change       |
| `list_scenes`                                                                                           | request | Asks for both lists again                               |
| `set_scene_enabled`, `move_scene`, `delete_scene`                                                       | request | Each carries a `serial`                                 |
| `create_layout(new_id deck_scene_layout_v1)`, `save_scene(serial, scene_id?, revision, layout)`         | request | Saves the scene, or makes one, holding the layout whole |
| `scene_result(serial, outcome, scene_id?)`                                                              | event   | Exactly one per request with a serial, to the asker     |

### `deck_scene_layout_v1` (version 1)

A draft, built like `xdg_positioner`: `add_widget(widget_id?, widget_type, size, row, col)` adds one widget, a null id
for one the scene does not hold yet, and `save_scene` reads the layout as it is when the save is sent. Adding changes
nothing on the device. A widget of a size the compositor does not know makes the save that reads the layout fail.

**Every change, from anywhere.** bmc sends both lists on bind and again after every change to the scenes or the
installed widgets, whoever made it: a request here, an edit in the web app, a package installed or removed. It sends
them too whenever the scene on screen changes. A change a request made is already in the list sent before its answer.

**One save, a revision, a conflict.** The editor drafts a scene's whole layout, overlaps included while the owner moves
widgets about, so the layout travels in one request and bmc saves it whole or not at all. Each listed scene carries a
`revision`, which changes whenever its widgets or their places do. `save_scene` names the revision the draft started
from. When anyone has added, removed, moved or resized one of its widgets since, in the web app or in another save, bmc
refuses the save with `conflict` and the editor shows the scene as it is now. A change to a widget's settings leaves the
revision as it is, since a save keeps the settings of the widgets it keeps. Uninstalling a package leaves it as it is
too: the scene still holds the widget, and a save that keeps it at its size keeps it.

**One set of rules.** bmc owns the scenes and every rule an edit follows, in the scene controller the web app's
`SceneManagementService` shares, so both clients follow the same rules. A scene whose only widget is full size is a full
screen scene and any other, an empty one included, is combined, whichever client saved it. Any scene may be switched off
or deleted, the last one on included, which leaves the display showing the logo alone. A delete waits up to two seconds
for a preview of the scene to end, in either client, and is refused as `busy` if it has not.

**Outcomes** are kinds the overlay words itself: `ok`, `not_found`, `busy` (a preview is open or the widgets are
reloading, so the same request may pass shortly), `capacity_full` (the Deck runs as many widgets as it can), `conflict`,
`unavailable` (a widget is not installed, or does not draw at its size), `invalid` (a widget past the grid's edge, on
another, or laid out twice), and `failed` for any other. Sizes travel as the `size` enum, `small` (one slot), `medium`
(two across), `large` (two across and two down) and `full` (the whole screen, a full screen scene), and the sizes an
installed widget fits as the bitfield `1 << size`.

## `deck_localization_v1`

How the device writes for its user. The framework binds it for every overlay and words each one's copy in the language
it carries.

### `deck_localization_v1` (version 2)

| Member                   | Kind    | Since | Notes                                                                |
| ------------------------ | ------- | ----- | -------------------------------------------------------------------- |
| `languages(tags)`        | event   | 1     | The offered languages, before `language`; on bind and on change      |
| `language(value)`        | event   | 1     | BCP-47 tag, null when none offered is current; on bind and on change |
| `set_language(value)`    | request | 1     | Answered by a `language` event to every binding                      |
| `time_system(value)`     | event   | 2     | The 12- or 24-hour clock; on bind and on change                      |
| `first_day_of_week(day)` | event   | 2     | The `weekday` enum, Monday 1 to Sunday 7; on bind and on change      |
| `time_zone(name)`        | event   | 2     | The IANA name; on bind and on change                                 |

A device without the i18n marker (see [`docs/deployment.md`](../../deployment.md)) offers no languages: it sends no
`languages`, need not send a `language` (an overlay then speaks English), and ignores `set_language`. Its clock, first
day of the week and time zone are settings all the same, so the global is there. Before version 2 the compositor of such
a device advertised none.
