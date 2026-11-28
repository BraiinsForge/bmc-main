# Touch & Gesture Input

The device has a 480x1280 capacitive touchscreen. Touch input lets users navigate between scenes and interact with
widgets.

## User stories

### Scene navigation

> As a user, I want to swipe left or right on the screen to switch between scenes, with the content following my finger.

- A horizontal drag should trigger a scene transition.
- The scene follows the finger position during the drag.
- On release, velocity and displacement determine whether the transition commits or snaps back.
- After the finger lifts, the scenes glide on to their resting place instead of jumping there: a swipe that falls short
  glides back, and a committed swipe glides the new scene into place.
- The glide carries on at the finger's speed and slows to a stop exactly at the resting place, without overshooting it.
  A slow release is pulled along; a fast flick lands quickly.
- A committed swipe changes the scene once the new scene has glided into place, as an automatic slide does: its LED
  effect starts then.

### Touching a gliding scene

> As a user, I want to stop the scenes by touching them, and swipe on straight away, without pressing anything by
> accident.

- A touch during the glide lands it at once where it was heading: on the new scene after a committed swipe, back on the
  scene it started from after one that fell short.
- That touch never reaches a widget, which the glide may have carried under the finger. An overlay that appeared during
  the glide, such as a ringing alarm, still receives it.
- The same touch can start the next swipe straight away when the scene it heads for is ready to show. As for any swipe,
  a swipe begun while the scene it heads for is still loading does not move the scenes; one begun after a second goes
  through and shows the scene's loading placeholder. The device never slides in a scene with nothing drawn.

### Widget interaction

> As a user, I want to tap and drag on widgets so they can respond to my input (e.g. sliders, buttons).

- Touch events are forwarded to the widget under the touch point.
- Coordinates are translated to the widget's local space (logical pixels, top-left origin).
- Widgets receive `touch_down`, `touch_motion`, and `touch_up` events.

## Protocol

Touch events flow through standard Wayland `wl_seat`/`wl_touch`, not the custom `deck_widget` extension. The compositor
performs hit-testing, computes surface-relative coordinates, and sends `wl_touch.cancel` when it recognizes a
compositor-level gesture (scene navigation).

Action requests (sound, LED) flow through `deck_widget`:

- **Widget to compositor:** `request_action(action_type, payload)`

## Constraints

- The compositor uses libinput's transformed absolute coordinates in logical landscape orientation for hit-testing and
  `wl_touch` forwarding.
- The touchscreen hardware is multi-touch, but compositor-level scene navigation currently tracks only the first contact
  in an otherwise idle sequence.
- A touch that stops a gliding scene cannot open the settings tray; the next touch can.
- Widgets receive standard Wayland touch ids. Hosted WASM widgets still collapse those ids into a single interaction
  stream, so end-to-end multi-touch widget behavior is not implemented yet.
