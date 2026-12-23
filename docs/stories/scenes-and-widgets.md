# Scenes & Widgets

Scenes are the display pages a user configures for the Deck. Each scene contains one or more widgets, and the device
shows one scene at a time while allowing the user to move between scenes manually or through automatic cycling.

Widgets provide the content inside a scene. A fullscreen scene contains one `full` widget. A combined scene contains
multiple compatible widgets placed on the shared grid.

## User stories

### Build a set of display scenes

> As a user, I want to create several scenes so my Deck can show different information throughout the day.

- A user can create fullscreen scenes and combined scenes.
- Each scene has its own widget layout and widget-specific settings.
- Scenes persist across reboot.

### Configure widgets inside scenes

> As a user, I want each scene to contain the widgets I choose, configured for the information I care about.

- A fullscreen scene contains one widget that owns the whole display.
- A combined scene can contain multiple compatible widgets at once.
- Widget settings are configured per widget instance, so the same widget type can appear in different scenes with
  different settings.
- Updating widget settings applies to the scene without requiring the user to recreate it.

### Know when a scene is still loading

> As a user, I want clear feedback when a scene has no content to show yet, so a brief loading moment does not look like
> a broken device.

- Any scene — fullscreen or combined — whose widgets have not drawn their first frame yet shows the product logo with a
  "Loading scene…" caption beneath it.
- When no scene is configured at all, the Braiins Deck shows its logo alone, and the BMM101 shows its logo with the
  "Braiins BMM 101 / Powered by Braiins OS" lines beneath it.
- On the BMM101 the logo and its lines sit where the boot screen draws them, so nothing moves when the device finishes
  booting into an empty or loading scene.
- The loading placeholder moves with the scene during swipes, transitions, and previews, just like real content.
- An empty combined scene is not "loading": it shows its separator grid instead (see
  [Combined Scene](combined-scene.md)).

### Enable or disable scenes

> As a user, I want to keep a scene configured but temporarily remove it from the display rotation.

- Disabled scenes remain saved.
- Disabled scenes do not participate in scene cycling.
- Re-enabling a scene returns it to the configured scene order.

### Stay within device capacity

> As a user, I want the Deck to prevent widget configurations that exceed its memory capacity so the display remains
> reliable.

- The web UI shows the number of running widgets alongside the maximum of 56.
- Adding a widget to an enabled scene, adding a fullscreen scene, enabling a scene, or cloning an enabled scene is
  rejected when it would raise the running widget count above 56.
- A rejected operation leaves the displayed configuration unchanged and explains that the running-widget limit was
  reached.
- Disabling or removing scenes and widgets remains available even if a configuration is already above the limit.
- Widgets may still be added to disabled scenes that are not being previewed because they do not become active until the
  scene is enabled.
- Previewing a disabled scene is rejected when its widgets would raise the number of running widgets above 56.
- Adding a widget to a disabled scene being previewed is rejected when it would raise the number of running widgets
  above 56.

### Reorder scenes

> As a user, I want to choose the order in which scenes appear, so swipes and automatic cycling follow my preferred
> sequence.

- Scenes have a user-configured order.
- Reordering scenes changes the navigation and cycling order.
- If the currently displayed scene is still enabled and supported after a reorder, the device keeps showing that scene
  rather than jumping to a different scene.

### Edit scenes on the Deck or in the web UI

> As a user, I want my scenes to follow the same rules whether I change them in the web UI or on the Deck, and neither
> place to undo what I did in the other.

- Both places edit the same scenes through the same rules: the running-widget limit, the sizes each widget supports, and
  where on the grid a widget fits.
- A scene is full screen while its only widget is full size and combined otherwise, whichever place changed it. Removing
  a full screen scene's widget leaves an empty combined scene, on a device with a slot grid; without one, the widget
  stays.
- Any scene may be switched off or deleted, the last one on included; with none on, the screen shows the logo alone.
- A change made in one place shows in the other at once.
- Deleting a scene being previewed in the other place waits up to two seconds for the preview to end, then is refused as
  busy if it has not.
- A layout saved on the Deck over a scene changed meanwhile in the web UI is refused rather than overwriting it, and the
  Deck shows the scene as it is now. A change to a widget's settings alone does not count.

## Scene cycling

Scene cycling is the way the device moves between enabled scenes. It uses the same configured scene order for manual
swipes and automatic rotation.

### Navigate scenes manually

> As a user, I want to swipe between scenes on the device, so I can choose what I see without opening the web UI.

- Swipe left or right moves through enabled scenes in the configured order.
- Scene transitions are animated so the outgoing and incoming scenes remain visually connected.
- After the finger lifts, the scenes glide to rest rather than jump; see [Touch & Gesture Input](touch-and-gestures.md).
- Manual touch interaction pauses automatic scene cycling until the touch interaction finishes.

### Cycle scenes automatically

> As a user, I want the Deck to rotate between scenes automatically, so multiple scenes can be useful without manual
> interaction.

- Automatic scene cycling can be enabled or disabled.
- A global default duration controls how long each scene stays visible.
- A scene can override the default duration when it needs more or less time on screen.
- Automatic cycling follows the same configured scene order as manual navigation.
- Automatic cycling skips disabled or unsupported scenes.
- A touch while a slide or fade is under way finishes it on the incoming scene at once, as a touch during a swipe's
  glide does. That touch never reaches a widget, though an overlay still receives it.

### Choose the transition effect

> As a user, I want to pick how the display changes between scenes, so automatic cycling matches my taste — or gets out
> of my way entirely.

- The web UI's screen cycling settings offer three transition effects: Slide, Fade, and None.
- Slide moves the outgoing scene off one side of the display while the incoming scene follows it in. The slide starts
  smoothly and comes to rest the way a released swipe does, in about 550 ms on the Deck.
- Fade cross-fades in place: the outgoing scene dissolves as the incoming scene appears over it.
- None switches scenes instantly with no animation, for users who find motion distracting.
- Whatever the effect, a scene change never shows a blank or half-drawn scene: the incoming scene is fully prepared
  before it appears.
- The chosen effect persists across reboot; the default is Slide.

## Constraints

- A combined scene is bounded by the device's slot grid.
- At most 56 widgets run at once, counting widgets in enabled scenes and a disabled scene being previewed.
- A fullscreen scene uses exactly one `full` widget.
- A combined scene uses compatible widgets in the supported grid sizes for the device.
- Scene cycling operates only on enabled scenes that are supported by the current hardware and installed widget
  manifests.
- If every configured scene is disabled or unsupported, the device cannot build a normal scene-cycling list from user
  configuration.
- The branding logo appears only on the Braiins Deck and the BMM101; the BMM100 and BFM100 show a plain dark background
  while a scene has no rendered content.
- The "Loading scene…" caption and the BMM101 product lines are in English only.
- The transition effect applies to automatic cycling; a manual swipe always slides, following the finger.

## Out of scope

- Widget-specific behavior and visual design are documented in individual widget stories.
- Combined scene layout details are covered in [Combined Scene](combined-scene.md).
- Touch gesture recognition details are covered in [Touch & Gesture Input](touch-and-gestures.md).
