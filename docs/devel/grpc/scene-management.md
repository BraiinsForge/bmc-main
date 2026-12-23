# Scene Management gRPC (`SceneManagementService`)

## Scope

This document covers the gRPC API contract used by the frontend to manage scenes/widgets and drive live preview.
Widget-runtime protocol details (`deck_widget`) are documented separately in
[`widget-runtime-configuration.md`](../widget-runtime-configuration.md).

Primary sources:

- `bmc-grpc/proto/web/scene_management.proto`
- `bmc/src/web/grpc/scene_management.rs`, which parses the requests and words the refusals
- `bmc/src/scene_controller/`, which holds the rules and makes the edits, for this service and for the Deck's settings
  tray alike

## Key RPCs

- Scene CRUD/order/state: `GetScenes`, `GetScene`, `AddFullscreenScene`, `AddCombinedScene`, `UpdateScene`, `MoveScene`,
  `CloneScene`, `RemoveScene`
- Preview: `PreviewScene` (server stream; scene stays active while stream is open)
- Widget CRUD: `AddWidget`, `UpdateWidget`, `RemoveWidget`
- Scene cycling: `GetSceneCycling`, `SetSceneCycling`
- Manifest catalog: `GetAvailableWidgets`, `GetWidgetManifest`

## Contract Notes

### `UpdateWidget` params: absent keeps, present replaces

- Absent `params` keep the stored map as it is, with its version stamp, unchecked against the manifest.
- Present `params` replace the stored map as a whole; it is not a patch.
- Missing keys take their defaults on add. On update, present `params` must name every declared key, optional ones too.
- Unknown keys are rejected.
- Param type and value constraints are validated against manifest:
  - type checks
  - enum membership
  - integer/double bounds
  - finite doubles
  - valid timezone strings
  - string length, at most 1024 bytes
  - list length within `min_items`/`max_items`, and every item against `items`; an item is never null, and an object
    item may leave only its optional fields null or out

### List values and violation paths

- Param values travel as `FieldValue` (`field_schema.proto`): a list as `list_value`, an object item as `object_value`.
  `GetWidgetManifest` describes a list param as `ParamArray`, with an object item's fields in `ParamObject`.
- A rejected value fails the call with `InvalidArgument` and a `BadRequest` detail listing every violation at once. Each
  violation's field names the value it rejects: `params["k"]` for the param, `params["k"][i]` for a list item, and
  `params["k"][i]["f"]` for a field of an object item.

## Lifecycle Semantics

### Respawn behavior

- `UpdateWidget` with size change respawns widget process.
- `UpdateWidget` without size change does not respawn; params are hot-updated on the running instance.
- Position-only change does not respawn.

### Preview behavior

- `PreviewScene` is exclusive: only one preview stream can be active at a time.
- While preview is active, removing that same scene fails (`failed_precondition`).
- If previewed scene is disabled, widgets are spawned for preview duration and stopped when stream closes.

## Preconditions and Error Surface

### Manifest and size

- Add/update requires installed widget manifest.
- Requested size must match one of the manifest's `supported_viewports`: the platform's derived `ViewportDescriptor`
  (built from `HardwareCapabilities`) must fall inside a manifest constraint's width/height/DPI ranges.

### Hardware capability gating

- Combined scenes require a slot grid. When the active platform has no `slot_grid`, `AddCombinedScene` and the
  combined-scene paths reject with `FailedPrecondition`. The frontend pre-checks this through the `slot_grid` field of
  `window.SYSTEM.capabilities` served by `/system.js`; see [`platforms.md`](../platforms.md).
- On add/update, each widget's `viewport_shape` is stamped from the platform's display shape
  (`HardwareCapabilities.display.shape`), so round-panel widgets receive a round viewport.

### Placement and scene invariants

- Placement validation rejects out-of-bounds and overlaps in combined scenes.
- A scene's kind follows its widgets: full screen while its only widget is full size, combined otherwise, an empty scene
  included. `AddWidget`, `UpdateWidget` and `RemoveWidget` settle it, as a save on the Deck does, so removing a full
  screen scene's widget leaves an empty combined scene. Where the platform has no slot grid, an edit that would leave a
  combined scene is rejected with `FailedPrecondition`. `AddFullscreenScene` and `AddCombinedScene` are only the
  starting shapes.
- Any scene may be switched off or removed, the last one switched on included.

### Running widget capacity

- `AddFullscreenScene`, `AddWidget` on an enabled or previewed scene, enabling through `UpdateScene`, and cloning an
  enabled scene reject with `ResourceExhausted` when the operation would exceed the device-wide running widget limit.
- A capacity rejection leaves configuration unchanged. Disabling and removing remain available even when the stored
  configuration is already over capacity. A scene whose preview is rejected can still be removed from the scene list.
- `PreviewScene` rejects with `ResourceExhausted` when its widgets would raise the running total above the running
  widget limit.
- A second concurrent `PreviewScene` request rejects with `FailedPrecondition`.

## Frontend Guidance

- Send the complete params map in `UpdateWidget` when saving settings; leave `params` out of a move.
- Keep local validation aligned with manifest schema, but still treat server validation errors as authoritative.
- Treat preview stream as a leased resource (single owner).
- Read the current device-wide budget from `running_widget_count` and `max_running_widget_count`.
