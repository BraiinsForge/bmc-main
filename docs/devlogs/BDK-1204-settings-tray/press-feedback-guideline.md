# Press and hold feedback on the Deck — how the guideline was reached

Written while redesigning the settings tray for alarm management (BDK-1204), when the tray's new tiles needed a press
and a hold look. Every Deck surface answered a touch differently, so this note proposed one set of rules for all of
them. The rules now live in the Forge design definition, under
[States and motion](../../design/forge-design-language.md#states-and-motion), which is the source where the two differ;
this note keeps why each was chosen.

## The rules

1. **Every pressable control shows a press.** Nothing is silent under the finger.
2. **A press never changes how the state looks.** No inversion and no fill swap. A white "on" tile that turns dark under
   the finger reads as switched off for a moment. The press is a **ripple**: a 16 % warm-white circle that spreads from
   the finger over the tile and fades once it lifts, as Android does. It tints both the off and the on fill without
   reading as a state of its own.
3. **A hold always shows as a ring around the icon**, after the HA Tile's: a 6 px gap to the icon, 6 px wide, round caps
   ([`badge.rs`](../../../widgets-wasm/home-assistant-tile/src/view/blocks/badge.rs)). The icon usually sits at the
   control's edge, so the finger rarely covers it.
4. **The text says what a hold does**: "Hold 5 s" at rest, "Restart in 3 s · release to cancel" while holding.
5. **The surface draws every step of a press itself**, rebuilding its tree each frame, rather than handing the renderer
   an animation to play. Subtree damage repaints only the pressed tile (see "Cost" below). Renderer animations are
   expected to go away.
6. **No colour accents.** No blue or red sweeps: a future blue-light filter would wash them out, and they compete with
   state colours.

## Decided so far

- **Glow is out.** A soft halo behind a control reads as WordArt or Office text glow, and blur is expensive.
- **No LED feedback.** The strip belongs to the user's LED effects.
- **Sound is out of scope for now.** Worth prototyping later: a soft tap like recent Android versions, which may make
  the device feel more premium.
- **The tray's inverting round buttons go.** The inversion was an arbitrary choice, not a requirement.
- **Press: the ripple** (2026-12-03), chosen over no feedback, a grey tint and a whole-tile sink.
- **Ripple timing** (2026-12-03): it spreads over 700 ms while the finger stays down (ease-out cubic, from 8 % of the
  reach to the farthest corner). On a lift it finishes spreading in 350 ms while fading out over the same 350 ms.
  Android's 150 ms finish felt too quick.
- **Slide off** (2026-12-03): a finger that leaves the tile before lifting cancels the press. The tile does not toggle,
  and the ripple stops where it is and fades out in 150 ms.
- **Pending** (2026-12-03): a tap the system has not answered yet shows the target state at once. Only after 300 ms does
  the state word change to "Turning on…", so a quick answer never flashes it. Nothing moves. A failure flips the tile
  back and the state word says so ("Couldn't turn on") for a few seconds. A shimmer and a progress bar were tried and
  not taken.
- **Disabled** (2026-12-03): the tile is dimmed to 40 % and its state word gives the reason ("Needs Wi-Fi"). A press
  gives no ripple and does not toggle. The tile shakes sideways (6 px, four swings dying out over 320 ms) while the
  reason brightens to full white for 600 ms and dims back over 400 ms. Chosen over staying silent, which reads as broken
  and invites harder tapping, and over the reason alone, which is easy to miss. The shake says "no" at once and sends
  the eye to the reason.
- **No long-press, only hold** (2026-12-03). The Deck has no haptics to say "got it, let go" at a threshold, so a silent
  long-press timer cannot be read: people let go too early or keep holding without knowing. Every hold shows its
  progress as the ring of rule 3.
- **A control does one thing** (2026-12-03): a tap or a hold, never both. A toggle's settings live on a page, not behind
  a hold. Without haptics a second action on the same tile cannot be discovered, and the ripple and the ring would
  compete for it.
- **Hold timing** (2026-12-03): the ripple acknowledges the touch at once, and the ring appears after 200 ms, so a tap
  on a hold control never flashes it. It then fills clockwise from the top while the hint counts down ("Restart in 1.4
  s"). Let go early and the ring drains back over 300 ms, the tile shakes as a disabled one does, and the hint lights up
  ("Hold 2 s to restart"). Chosen over a ring from the first touch and over no shake.
- **Drawn by the surface, not the renderer** (2026-12-03): rule 5.
- **Sink plus an inset ring is rejected**: too much noise.
- **Hold: the ring around the icon** is the favourite, over a bar inside the tile (the finger hides it), an outline
  traced outside the tile (no space between tiles) and a fill sweep.

## Open

Nothing for presses and holds. Still to cover: sliders, and the night palette.

## Where the Deck stood before this guideline

How each surface answered a touch when the guideline was written, and the code that drew it then.

| Surface                       | Press                                                          | Hold                                              |
| ----------------------------- | -------------------------------------------------------------- | ------------------------------------------------- |
| HA Tile, card                 | 12 % state-colour tint over the black card, icon sinks to 90 % | ring around the icon, hint "Hold 2 s" — the model |
| HA Tile, ± and page buttons   | fill a step brighter                                           | —                                                 |
| Settings tray                 | round button inverts                                           | disc growing behind the button, 5 s               |
| Alarm overlay (Stop / Snooze) | **none**                                                       | —                                                 |
| Device-info overlay           | stock `Button`: fill a step darker, square corners             | —                                                 |
| Other widgets                 | no press states                                                | —                                                 |

The alarm overlay matters most: its buttons are pressed half-asleep in a dark room, and nothing confirms the touch.

Code: the tray in `system-overlays/bmc-overlay-settings-tray/src/ui/parts.rs` (`press_fill`, `press_tint`,
`hold_circle`), the alarm buttons in `system-overlays/bmc-overlay-alarm/src/lib.rs` (`alarm_button`), the stock button
in `bmc-render/src/components/button.rs`, the Tile in `widgets-wasm/home-assistant-tile/src/view/` (`card.rs`,
`blocks/badge.rs`, `blocks/control_button.rs`).

## Cost

Facts from the renderer that the rules depend on:

- Overlays animate at a 33 ms cadence, about 30 fps. A frame that rebuilds the tree is diffed node by node, and only the
  nodes that changed are re-rendered into the static layer: a ripple frame repaints its one tile.
- The renderer can also animate **Scale, Alpha, Translate, Rotate and Color** on a `Draw`
  (`bmc-render/ui/src/animation.rs`), replayed without a rebuild. It keys each animation's progress on its definition
  and the draw's ordinal among animated draws, so an animation identical to one that has finished resumes it: a second
  ripple in the same place jumped straight to its last frame. That is one reason rule 5 draws presses in the surface.
- **Each draw scales about its own centre** (`bmc-render/src/damage/mod.rs`), and there is no group draw. A whole-tile
  sink gives every draw of the tile the same Scale plus a Translate towards the tile's centre; with the same easing the
  result is exact. The tile must therefore be one canvas of draws. `Draw::Rect` has no corner radius, so the rounded
  background is a filled `Path` or a nine-patch.
- **Scaled text snaps to whole pixel sizes**, rounded down (`bmc-render/src/components/draw/mod.rs`, the `Text` arm). At
  95 % a 24 px title drops to 22 px while the plate shrinks 5 %. At 96 % the common sizes stay in step: 24 → 23 and 20 →
  19\.
- **The hold ring is an arc the surface redraws each frame**, as the ripple is (rule 5); `Draw::Arc` takes the sweep
  directly.
- **Canvas draws are clipped to the canvas rectangle**, not its rounded corners. A ripple would spill past a rounded
  corner unless the corners are masked in the background colour, which works only on a flat background.
- At 30 fps a 70–100 ms sink is 2–3 frames and reads as a near-snap, so it is hard to get wrong. A ripple spreads for up
  to 700 ms while held and finishes in 350 ms after the lift, about 20 and 10 frames. GPU lock waits of 24–34 ms were
  measured on animated scenes (BDK-1107), and a dropped frame shows more in a slow spread than in a short sink.

## How it was explored

Three designer passes compared colour and fill, shape and motion, and outline and non-visual cues. An interactive
playground then let the developer try each press and hold style at native size, with a finger drawn over the press point
and the progress frame rate adjustable. Both live in the gitignored `.tmp/BDK-1204/feedback/`.
