# Changelog

This changelog covers the display application, widgets, and web UI delivered as packages. Braiins OS firmware has its
own release notes at [downloads.braiins.com/braiins-os](https://downloads.braiins.com/braiins-os/). Features vary by
device.

## 26.12

### Highlights

- New Photo Frame widget: a slideshow of your own photos.
- On the Deck, a new settings tray with a Settings page for your alarms.
- A Deck being set up can join your Wi-Fi from its own screen.
- The Home Assistant Tile widget now controls thermostats, water heaters, humidifiers, blinds, garage doors, gates and
  valves.
- Scenes glide smoothly into place after a swipe.
- Widgets and the settings tray update faster, so animations look smoother.

### Settings and alarms on the Deck

- The settings tray has a new look, with sliders for brightness and volume.
- A new Settings page holds your alarms, network and system settings.
- Manage alarms right on the Deck. Their name and sound are still set in the web app.

### Setting up the Deck

- Pick your Wi-Fi network on the setup screen and type its password on the on-screen keyboard.
- You can still set up the Deck from a phone or computer instead.

### Widgets and display

- Scenes glide smoothly into place after a swipe.
- Widgets and the settings tray update faster, so animations look smoother.
- The Image widget is now called Online Image. Widgets you already set up keep working.

#### Photo Frame widget

A new widget that shows a slideshow of your own photos. Add them in the widget's settings in the web app; they are
stored on the device.

- Choose how long each photo stays up, and whether it fills the widget.
- Tap the photo, then its left or right half to go back or forward.

#### Home Assistant Tile widget

- Control thermostats, water heaters and humidifiers.
- Open and close blinds, curtains, garage doors, gates and valves.

### Braiins Mini Miner 101 support

- Wi-Fi networks with a space in their name now show up during setup.
- Joining a Wi-Fi network set to WPA2/WPA3 security no longer times out.
- After setup, the miner always starts mining with the pool you entered, without a false error on the setup page.

### For widget authors

- A widget setting can ask the user to upload pictures, and a list can hold up to 1000 items; see
  [Params](docs/devel/wasm-widgets/params.md) and the [picture demo](widgets-wasm-examples/picture-demo/).
- A widget can refresh a picture every few seconds, such as a camera snapshot, without writing it to storage each time,
  and redraw only the parts that change; see [Best Practices](docs/devel/wasm-widgets/best-practices.md).

### Fixes to everyday use

- On the Deck, saving an unchanged alarm no longer cancels its snooze or stops it ringing.
- On the Deck, moving a ringing one-time alarm to a new time no longer switches it off.

The [26.12 technical release notes](docs/releases/26.12.md) describe the implementation and maintenance work behind
these changes.

## 26.11

### Highlights

- New Home Assistant Tile widget for the Deck: control lights, turn switches on and off, press buttons and see sensor
  readings.
- BMM101's screen now updates faster, so animations look smoother.
- The web pages say what went wrong in plain words when the device cannot be reached or refuses a change.

### Braiins Mini Miner 101 support

- The screen now updates faster, so animations look smoother.
- The screens shown with no scene or while a scene starts show the Braiins OS logo, lined up with the boot screen.

### Widgets and display

- Financial Ticker List keeps its symbols in one list that you add to, remove from and reorder. Reordering keeps each
  row's price and chart instead of reloading them.
- Ticker - Single lets you choose how many decimal places the price shows.
- On the Deck, the Upgrades page lists only the packages whose version changes.
- On the Deck, holding a button in the settings tray animates more smoothly.

#### Home Assistant Tile widget

A new Home Assistant Tile widget for the Deck shows one thing from your Home Assistant as a tile, the way the Tile card
does on a Home Assistant dashboard. Save a Home Assistant account under Connected Accounts, then pick the entity to
show.

- Press buttons, apply Home Assistant scenes, and start or stop scripts with a tap.
- Switch switches, toggle helpers, automations, sirens and remotes on and off.
- Switch and dim lights and set their colour temperature or colour; the Deck's light strip previews the colour.
- Read sensors and binary sensors from across the room, shown as Home Assistant shows them.
- Guard an action behind a hold, so an accidental touch never fires it.
- The widget is available on the Deck only. Upgraded Decks install it automatically. It needs Home Assistant 2024.3 or
  newer.

### For widget authors

- A widget can be a struct implementing the `Widget` trait, with its callbacks as methods and its sub-objects as parts;
  see [Widget Struct](docs/devel/wasm-widgets/widget-struct.md).
- Unit tests marked `#[wasm_test]` compile to WebAssembly and run in the same interpreter the device runs widgets in;
  see [Unit Testing](docs/devel/wasm-widgets/unit-testing.md).
- The [Random Facts widget](widgets-wasm/random-facts/) is a small example of both.

### Fixes to everyday use

- The web pages explain a lost connection instead of showing "Failed to fetch", list every reason a change was refused
  next to the setting it concerns, and no longer quote internal names or technical error text in notifications.
- On the Deck, the Network tab shows the Wi-Fi network being joined until the join finishes, and the manual Wi-Fi dialog
  shows its errors and can join an open network.
- Swiping between scenes or pulling down the settings tray no longer leaves the widget under your finger pressed, so its
  hold action no longer fires after the swipe.
- The Nameday widget no longer shows the previous day's names after midnight, and no longer stays loading when it
  started before the device knew its timezone.
- Cancelling a newly added widget no longer leaves it in the scene.
- An expired login no longer shows the same notification three times.
- The "Loading scene..." caption no longer looks bold.

The [26.11 technical release notes](docs/releases/26.11.md) describe the implementation and maintenance work behind
these changes.

## 26.10.1

### Fixes to everyday use

- Joining a Wi-Fi network whose name contains accented or other non-ASCII characters no longer fails and falls back to
  the previous network.
- Saved Wi-Fi networks show their actual encryption type, so rejoining a saved network from the Network tab works again.
- The connected Wi-Fi network shows its signal strength bars on the Network tab.

The [26.10.1 technical release notes](docs/releases/26.10.1.md) describe the changes behind these fixes.

## 26.10

### Highlights

- You can now upload third-party widgets through the web in given format.
- BMM101 now runs the same widgets as Braiins Deck, with layouts adapted to its display.
- New Fleet Management widget that automatically discovers BOS and AxeOS miners on the local network.
- Widget animations are now available on the devices, in some cases approaching 30 frames per second on the Deck.
- Widgets can declare lists in their settings.

### Braiins Mini Miner 101 support

- BMM101 now runs the display application and widgets from this repository. Its screen cycles through a clock, a Bitcoin
  price ticker, three Miner Info views, and Bitcoin Mining Data by default.
- BMM101's web now has dedicated "Display" menu item with the same page for configuring display as the Deck has.
- Custom widgets may be added, the BMM101 is now extensible!
- All widgets from the Deck are available on BMM101.

### Widgets and display

- On the Deck, you can upload a widget package file (`.nar`) from the Display Widgets page. The device checks the file
  and reports whether the widget was installed. Only plain WebAssembly widgets are allowed to be installed this way.
  Other packages, such as system components, still have to be installed through ssh.
- Widget settings can now include lists that you add to, remove from, and reorder. Invalid entries are marked in the
  form. Explanations for on/off settings are now shown too.
- Text that does not fit can be clipped or shortened with an ellipsis.
- Hashrate and power values scale to readable units.
- Widgets can now use animations.
- ISS Position's globe is smoother, and several rendering fixes reduce flicker during scene changes and overlays.
- The analog clock widget animates a transition on its hand.

#### Fleet management widget

A new widget is available for viewing statistics of your local miner fleet.

- Automatically discovers BOS and AxeOS miners on the local network. BOS miners need a saved account for their data;
  AxeOS miners need no credentials.
- Shows total hashrate, power, efficiency, temperature, and miner health for the fleet.
- Groups miners by model and lets you open a model or individual miner for more detail.
- Shows recent hashrate trends for the fleet and individual miners.

### Fixes to everyday use

- On the Deck, you can set alarms for the same time on different days and remove an alarm while it is snoozed. The
  snooze menu no longer gets cut off by the alarm form.
- In auto-off the screen stays on with finger held on it.
- The night mode state does not stay invalid after clock synchronizes after boot.
- Financial tickers show large prices without unnecessary decimal places.
- When Deck changes its Wi-Fi network from the web UI, it shows connection progress on its screen.
- Checking for an upgrade in another browser tab no longer cancels the upgrade you were about to start. If the initial
  application download during a firmware upgrade is interrupted, it can continue from the bytes already downloaded.
- The Deck Upgrades page shows the version of the installed application packages, separately from the firmware version.
- The random facts widget uses an in-house source that no longer contains any inappropriate facts.
- Formula 1 widget will show points of drivers in "Driver Standings" view instead of 0.

The [26.10 technical release notes](docs/releases/26.10.md) describe the implementation and maintenance work behind
these changes.
