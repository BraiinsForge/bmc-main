# Home Assistant Tile Widget

The Home Assistant Tile shows one entity from the user's Home Assistant and lets them operate it from the Deck, the way
the Tile card does on a Home Assistant dashboard. The current version covers the entities that are pressed: buttons,
scenes and scripts; those that are switched on and off: switches, input booleans, automations, sirens and remotes;
lights; covers and valves, which open and close; those that are read: sensors and binary sensors; and those that keep a
temperature or a humidity: thermostats, water heaters and humidifiers.

## User stories

### Connect the tile to Home Assistant

> As a Home Assistant user, I want to point a Deck widget at one of my entities, so that I can reach it without opening
> a dashboard.

- The user saves a Home Assistant account once, with the instance's address and a long-lived access token, and binds it
  to the tile. See [Credential Accounts](../credential-accounts.md).
- The tile asks for the entity ID, such as `scene.evening` or `light.kitchen`, and refuses to save without one. Its
  settings say which types it supports and where Home Assistant shows an entity's ID.
- The tile shows the entity's name from Home Assistant, unless the user sets a name of their own.
- A change made in Home Assistant, such as a press from its dashboard, shows on the Deck within about a second, without
  the user doing anything.

### Press a button or activate a scene

> As a user, I want to tap the tile to press a button or activate a scene, so that I can trigger it from where I stand.

- The whole tile is the button: a large icon over the name and a line that tells when it was last used, as Home
  Assistant's own tile does, such as _5 minutes ago_, or _Never pressed_. The time is worded in the device language and
  moves on by itself.
- A finger on the tile tints it and sinks the icon, like a pushed button. Lifting the finger fires the action; sliding
  it off, or swiping to another scene, fires nothing.
- While the press is on its way, the line reads _Pressing…_ or _Activating…_, and another tap fires nothing.
- A press that fails says so on the line for a few seconds: _Home Assistant refused_, _No answer_ or _Connection lost_.
  One that could not be sent reads _Not connected_, _Too many taps_ while too many calls are still on their way, or
  _Could not send_ on a fault of the tile's own. Home Assistant's own message, often longer than a tile's line, goes to
  the device log.

### Run a script

> As a user, I want to start a script from the tile, see whether it is still running and stop it, so that I neither
> start it twice by mistake nor wonder whether it ran.

- A running script reads _Running_ with its icon in amber, whether it was started from the Deck or from anywhere else.
- A tap while it runs stops it, as Home Assistant's own toggle does, whatever the script's mode. The line reads
  _Stopping…_ until Home Assistant answers.

### Switch something on or off

> As a user, I want to see whether a switch is on and flip it from the tile, so that I can turn the kettle on from where
> I stand.

- The tile looks like a button's: a large icon over the name, with the position in the line: _On_, _Off_, or _Unknown_
  when Home Assistant does not know it.
- While on, the icon sits on its tinted disc, amber, or red for a sounding siren. While off, the disc is gone and the
  icon is grey, so the position shows without telling colours apart. The icon follows the position too: a switch and an
  input boolean wear a toggle, filled while on and outlined while off, or a plug for an outlet; the rest wear Home
  Assistant's own icons. Only a siren keeps its bullhorn either way.
- A tap on the tile flips it, as on a button. A tile in no known position looks off, with a _?_ on a grey disc at the
  corner of its icon, and a tap turns it on.
- The tile flips at once. Whatever Home Assistant reports next shows instead, and when it reports nothing within 2 s of
  answering, the tile goes back to the position it last reported, so a device that ignores the call does not stay shown
  flipped.
- A second tap before Home Assistant reports flips it back.
- A flip that fails says so on the line, as a press does, even when a later tap or a report has replaced it. Taps that
  Home Assistant leaves unanswered pile up: past a handful, another reads _Too many taps_, and a flip already on its way
  stays shown.
- An automation is on while enabled: the tile enables and disables it, and never runs it.

### Switch and dim a light

> As a user, I want to switch a light on and off and set its brightness and colour from the tile, so that I need not
> reach for my phone.

- The card is the light's switch: a tap turns it on or off, under the same tap and hold settings as a press. The bulb is
  struck through while the light is off.
- A flip shows at once, as Home Assistant's own toggle does. Home Assistant's next report replaces it, and when none
  comes within 2 s of the answer, the tile shows the position Home Assistant reported last.
- The line reads _On_ or _Off_, or the brightness, such as _60%_, on a tile with no brightness bar. A light whose
  position Home Assistant does not know reads _Unknown_, with a _?_ on the corner of its icon, and a tap turns it on.
- Where the tile has room, rows of controls sit beside or under the name, in this order: brightness − and + around a
  bar, the colour temperature, the hue, and brightness presets of 25, 50, 75 and 100 %. Each shows only for a light that
  takes it, and a tile with less room drops the last: 1x1 shows none, 2x1 two, 2x2 three and fullscreen all four.
- − and + step the brightness to the next ten percent. − from 10 % or below turns the light off, and + turns a light
  that is off back on at the brightness it had. A tap on the bar sets the brightness under the finger, never below 1 %,
  so the bar never turns the light off.
- The colour temperature and hue bars are painted in their colours, with a cursor at the light's value: on the colour
  temperature while the light shows a white, on the hue while it shows a colour. − and + move a tenth of the light's
  range or 30° of hue, and a tap sets the value under the finger. A hue goes out fully saturated.
- A run of − and + taps goes to Home Assistant once the taps stop, drawn faint until Home Assistant confirms it; a tap
  on a bar or a preset goes at once. A colour temperature replaces a hue still waiting to go, and the other way round,
  and turning the light off drops whatever still waits.
- A change that fails reads as a failed press does, and the tile returns to what Home Assistant reports.
- The icon wears the light's colour or colour temperature, made readable as Home Assistant's own badge makes it: a pale
  colour more vivid, a white one grey. A light that reports neither is amber, as are the brightness bar and presets,
  where white would vanish under white text.
- For 3 s after each change made on the rows, the Deck's LED strip shows the light's colour, as bright as the light but
  never darker than a tenth, so the user sees what they set before Home Assistant confirms it. A tap on the card leaves
  the strip alone, as the light itself shows the change. The tile shows nothing on the strip for a light that is off,
  nor for one coming on from off until Home Assistant reports how bright it is and, for a light that takes a colour
  temperature or a colour, which one it shows.

### Open, close and move a cover or a valve

> As a user, I want to see whether a blind, a gate or a valve is open and open, stop or close it from the tile, so that
> I can let the light in or close the garage from where I stand.

- The card toggles a cover or a valve that both opens and closes, as Home Assistant's own toggle does: it stops one that
  moves where it can stop, else turns it round; it opens a closed one and closes a fully open one; one stopped part way
  goes back the way it came. A second tap waits until Home Assistant answers the first, as two toggles would cancel each
  other out.
- The line reads _Open_, _Closed_, _Opening_, _Closing_ or _Unknown_, with the position, such as _Open · 42%_, unless it
  is 0 or a position bar already shows it.
- While open, opening or closing, the icon sits on its tinted disc, purple for a cover and blue for a valve; closed or
  in no known state, the disc is gone and the icon grey. The icon is Home Assistant's own for the device class and the
  state, such as an open or a closed garage, with arrows while it moves; a gas valve wears a gas meter. One in no known
  state wears a _?_ at the corner of its icon.
- Where the tile has room, rows sit beside or under the name: open, stop and close buttons, then the position, − and +
  around a bar. Each shows only for one that supports it; 1x1 shows none, and every larger size shows both.
- The buttons wear Home Assistant's icons: arrows up and down, outward and inward for a curtain, a door's and a gate's
  own pictures, and the arrows turned round for an awning, whose cloth comes down as it opens. A valve wears its own,
  close first, as Home Assistant orders a valve's buttons.
- A button with nothing to do is dimmed, as in Home Assistant: open on one fully open or opening, close on one closed or
  closing. One whose state Home Assistant only assumes keeps all three. A cover reporting no position never counts as
  fully open; a valve does while it reads _Open_.
- A button goes to Home Assistant at once, and one on its way never holds back the next, so _Stop_ always goes.
- − and + step the position to the next ten percent, and a tap on the bar moves it there at once; until it reports a
  position, neither acts. A run of − and + taps goes once the taps stop, drawn faint until Home Assistant confirms it.
  The bar then holds the position asked for until Home Assistant answers and reports, and follows the cover as it moves,
  as Home Assistant's own does; − and + step from what the bar shows, so a tap from then on counts from where the cover
  is, not from where it is heading. A button or a toggle cancels a position still waiting for the taps to stop, so it
  cannot start the cover again after a stop; the bar then shows what Home Assistant reports, even for a position already
  sent.
- A change that fails reads as a failed press does, and the tile returns to what Home Assistant reports.

### Read a sensor

> As a user, I want to read a sensor's value from across the room, so that I know the temperature outside or whether the
> front door is open without picking up my phone.

- The value is the largest thing on the tile, under or beside the sensor's icon and name, and changes within about a
  second of Home Assistant's.
- A number has the decimals set for the sensor in Home Assistant, under _Display precision_ in its settings, or as many
  as the sensor reports without one, and its unit spaced as Home Assistant spaces it: _21,5 °C_, _84%_, _1 235 W_. The
  digits follow the device's number format or language. A precision changed in Home Assistant shows within 5 minutes.
- Until Home Assistant has said which precision to use, a number reads _—_ rather than showing digits that change a
  moment later.
- A time reads how long ago it was, or how soon it comes: _5 minutes ago_, _in 4 minutes_. It is worded in the device
  language and moves on by itself.
- Any other value reads as Home Assistant reports it, such as `partly_cloudy`. Words too long for the tile shrink and
  wrap rather than being cut.
- A binary sensor reads Home Assistant's words for its kind: _Open_ or _Closed_ for a door, _Detected_ or _Clear_ for
  smoke, _On_ or _Off_ for one of no known kind.
- The icon is Home Assistant's for the sensor's kind and value: a thermometer, a battery that empties with its charge,
  an arrow along the wind, a door that opens.
- Colours follow Home Assistant's: a sensor wears its icon colour, and a battery green from 70 %, orange from 30 %, red
  below. A binary sensor is amber while on, red for one that warns of danger, such as smoke, gas or a leak, and grey
  while off.
- On a 2x1 tile and larger, the line under the name tells when the value last changed, such as _3 minutes ago_. A 1x1
  tile has no room for it.
- A sensor without a value reads _—_, with its icon grey.
- A sensor has no action: the tile takes no tap and no hold.

### Control a thermostat

> As a user, I want to see how warm a room is and set its thermostat from the tile, so that I can turn the heating up
> without finding my phone.

- The line tells what the thermostat is doing, such as _Heating_, _Idle_ or _Cooling_, or its mode, such as _Heat_ or
  _Off_, for one that does not say. The room's temperature follows it, such as _Heating · 20,8 °C_; on a fullscreen tile
  it is set large instead, beside the name.
- The tile wears Home Assistant's colour for the mode: deep orange for heat, blue for cool, green for auto, amber for
  heat/cool, orange for dry, cyan for fan only, and none while off. In a mode other than off the icon sits on its tinted
  disc; off or in no known mode, the disc is gone and the icon grey.
- The first row steps the target with − and +, by the thermostat's own step, or by 0.5 °C or 1 °F for one without, to
  the next multiple of it, so a target set elsewhere between two steps gets back on them. It never goes past the
  thermostat's lowest or highest target, and reaches one that falls between steps on the places the step is shown with:
  44.6 °F with a step of 1 °F stops at 45, and 43.3 °C with a step of 0.5 °C at 43.3. A run of taps goes to Home
  Assistant once the taps stop, drawn faint until Home Assistant confirms it. A thermostat that is off reads _Off_ there
  and does not step.
- A thermostat that keeps a range rather than one target, as one in heat/cool does, shows its low and high targets side
  by side, a flame on the low one and a snowflake on the high one, and − and + step the selected one, which is filled in
  its colour, deep orange or blue, as − and + are. The low end is selected first, whatever the thermostat is doing, and
  a tap on the other end selects it. An end stops at the other and at the thermostat's lowest and highest target. A run
  of taps sends both ends at once when the taps stop, the one not stepped as Home Assistant reported it. On a 2x1 tile
  the selected end is wide, its value drawn smaller where it would not fit, such as 100,25 °F, and the other shows only
  its icon over its number.
- The second row picks the mode, in Home Assistant's order, off first, each drawn with its icon and the selected one in
  its colour. A tap sets a mode at once, and the row shows it selected at once; the line, the colour and the icon follow
  once Home Assistant reports the new mode. Where the row has no room for all the modes, it shows the selected one
  between ← and →, and only the mode the taps stop on goes to Home Assistant, so the thermostat never runs in a mode
  passed on the way. Off, once it goes, drops a target still waiting for its taps to stop, which would turn the
  thermostat on again; another mode keeps it, and goes first.
- A tap on the card turns off a thermostat that Home Assistant can turn both off and on, and turns it back on in the
  mode Home Assistant picks, which is not always the one it had: heat for a thermostat that only heats. Any other
  thermostat takes no tap on the card.
- Temperatures are in the unit Home Assistant is set to, whatever the Deck's own temperature setting, so the steps are
  the device's: converted, they would be uneven. Until Home Assistant has said which unit, or where it does not answer,
  the target reads _—_, the line and a fullscreen tile leave out the room's temperature, and nothing steps.

### Control a water heater

> As a user, I want to see how hot the water is and set its water heater from the tile, so that I can save energy
> without finding my phone.

- The line tells the water heater's operation mode, such as _Heat pump_ or _Eco_, as Home Assistant's own tile does; a
  fullscreen tile shows the water's temperature large beside the name.
- The tile wears Home Assistant's colour for the mode: green for eco, orange for electric, gas and heat pump, deep
  orange for performance and high demand, amber for a mode Home Assistant does not define, and none while off, when the
  icon shows the boiler struck through. As a thermostat's, the icon sits on its tinted disc only in a known mode other
  than off.
- The first row steps the target as a thermostat's does, and reads _Off_ while the water heater is off.
- The second row picks the operation mode, in Home Assistant's order, off first, as a thermostat's modes do. A mode Home
  Assistant does not define comes last, under its own name and a dot for an icon.
- Where Home Assistant can turn the water heater off and on, a tap on the card turns it off, and on again from off or
  from no known mode. Any other water heater takes no tap on the card.

### Control a humidifier

> As a user, I want to see how humid a room is and set its humidifier from the tile, so that the air stays comfortable
> without finding my phone.

- The line tells what the humidifier is doing, such as _Humidifying_, _Drying_ or _Idle_, or whether it is on for one
  that does not say, followed by the room's humidity, such as _Humidifying · 41%_; on a fullscreen tile the humidity is
  set large instead. A dehumidifier reads the same way.
- The tile is blue while the humidifier is on, and grey with the humidifier struck through while it is off. The icon
  sits on its tinted disc only while the humidifier is on.
- A tap on the card switches the humidifier on and off, and the tile shows the position asked for at once.
- The first row steps the target humidity with − and +, to the next multiple of the humidifier's own step or of 1%, in
  whole percent and never past its lowest or highest target, only while the humidifier is on; a run of taps goes to Home
  Assistant once the taps stop. A humidifier that is off reads _Off_ there.
- The second row picks the mode, such as _Eco_ or _Sleep_, in the humidifier's own order, the selected one blue while
  the humidifier is on. Where the row has no room for all of them, it shows the selected one between ← and →.

### Guard an action with a hold

> As a user, I want an action that runs only when I hold the tile, so that a stray touch never opens the gate.

- The _Tap action_ setting chooses whether a tap fires the action (_Toggle_) or does nothing (_Nothing_). _Toggle_ is
  Home Assistant's name for it, and does what Home Assistant's own toggle does: it presses a button, activates a scene,
  starts or stops a script, switches a switch or a light, opens, closes or stops a cover or a valve, and turns a
  thermostat, a water heater or a humidifier off and on.
- The _Hold to toggle_ setting fires the action once the tile is held for 1, 2, 3 or 5 s. A ring fills around the icon
  while the finger is down, and the action fires once per hold, even if the finger stays down.
- The two settings are independent, as in Home Assistant: with both set, a tap fires the action as well. To guard an
  action, set a hold and set _Tap action_ to _Nothing_.
- Where only a hold fires the action, the tile says so after the state, such as _5 minutes ago · Hold 2 s_, and letting
  go early reads _Released too early_. On a tile one row high, a state too long for both is cut short, never the hint.
- Where neither a tap nor a hold is set, the tile keeps showing its state, as a status that touches on the card do not
  change, and a touch on the card reads _No action set_ for 2 s. Any rows the tile has still act. A sensor's tile has no
  action to set, so neither setting changes it and a touch says nothing; nor does a thermostat's or a water heater's
  that Home Assistant cannot turn off and on.

### Know when the tile cannot act

> As a user, I want the tile to tell me why it does not respond, so that I can fix it or wait.

- While the tile loads, it shows the outline of what is coming, laid out as the tile will be: the entity type's icon in
  grey and _Loading…_, and on a 2x1 tile and larger a sensor's _—_ where its value will be.
- When Home Assistant drops out, the tile keeps the last state without its colour, reads _Reconnecting…_ and takes no
  taps. It reconnects on its own. A sensor on a 1x1 tile shows _Reconnecting…_ in place of its value, which has no other
  room.
- An entity Home Assistant reports as unavailable reads _Unavailable_, with an orange _!_ on the corner of its icon as
  in Home Assistant, and takes no taps.
- When the tile cannot show the entity at all, a warning icon replaces the entity's, with what to fix: _No entity set_,
  _Invalid entity ID_, _Type not supported yet_, _No account set_, _Token refused_, _Use an http:// address_, _Home
  Assistant too old_, _Can't connect, retrying…_, _Communication error_ or _Entity not found_.
- Orange text needs the user's attention: something to fix, or a touch that did not do what it should. A tile that
  cannot act for now drops its colour and dims its icon; a tile set to neither tap nor hold, a status that takes no
  touch on the card anyway, keeps its icon undimmed.

### Fit any tile size

> As a user, I want the tile to look right in every slot I put it in, so that a scene of tiles reads as one.

- On 1x1 and 2x1 tiles the icon is 80 px; on 2x2 and fullscreen tiles it is 128 px, with larger type. A tile without
  controls puts _Hold N s_ on a row of its own there.
- Controls sit beside the name on a 2x1 or fullscreen tile. On a 2x2 tile they sit at its foot, so the last rows of
  tiles side by side line up, and the name above them keeps the large icon over two rows and a 96 px one over three.
- A name or line too long for its row ends in an ellipsis, so neighbouring tiles keep one type size and their icons stay
  level.
- A sensor's tile sets its value large: on a 1x1 tile a 64 px icon over the name and the value; on a 2x1 tile the same
  icon, name and line on the left and the value, larger, on the right; on 2x2 and fullscreen tiles a 96 px icon over the
  name, the line and the value. A time too long for one line on a 2x1 tile wraps onto two; on a 1x1 tile it is set small
  enough for two.

## Parameters

| Setting        | Values                                   | Default |
| -------------- | ---------------------------------------- | ------- |
| Entity ID      | An entity ID, required                   | none    |
| Name           | Free text, shown instead of the entity's | none    |
| Tap action     | _Toggle_ or _Nothing_                    | Toggle  |
| Hold to toggle | _Off_, _1 s_, _2 s_, _3 s_ or _5 s_      | Off     |

## Credentials

| Slot | Label          | Used for                                                                     |
| ---- | -------------- | ---------------------------------------------------------------------------- |
| `ha` | Home Assistant | The instance's address and the long-lived access token the tile logs in with |

Create the token under a Home Assistant user without administrator rights: the token can do everything its user may.

## Setup

To verify the tile, a test Home Assistant instance needs:

- an `input_button` helper, and a `button` from the `demo` integration;
- two scenes, one of them never activated;
- a script with a `delay: 10` step;
- an `input_boolean` helper, an automation, and the `demo` integration's switches (one of them an outlet), siren and
  remote;
- three template switches: one fixed to off whose `turn_on` and `turn_off` do nothing, for a device that ignores the
  call; one whose `turn_on` and `turn_off` call a script that does not exist, so Home Assistant refuses them; and one
  that reports an `input_boolean` it turns on or off after a 3 s delay, for a slow device;
- the `demo` integration's lights, among them one that takes both a colour temperature and a colour; and three template
  lights: one that only switches; one that dims, whose `turn_on`, `turn_off` and `set_level` call a script that does not
  exist, so Home Assistant refuses them; and one that dims, reporting an `input_boolean` and an `input_number` it sets
  after a 3 s delay, for a slow device;
- the `demo` integration's covers and valves: among them the Garage Door, which has no position, the Pergola Roof, which
  only tilts, and the Front Garden valve, which reads open without a position; and three template covers: one whose
  `open_cover`, `close_cover` and `stop_cover` call a script that does not exist, so Home Assistant refuses them; a
  garage without a stop or a position template, reporting an `input_select` that two scripts move through _opening_ or
  _closing_ for 10 s, for a cover that moves slowly; and one with neither a state nor a position template, whose state
  Home Assistant only assumes;
- template sensors: a temperature in °C with a `unique_id` and a display precision of 1, a second temperature without a
  `unique_id`, a battery in % that reports an `input_number`, a `timestamp` fixed a few minutes ahead with
  `today_at('HH:MM')`, an `uptime`, and one whose state is a sentence;
- template binary sensors of the `door` and `smoke` classes;
- the `demo` integration's climate entities, among them one in heat/cool, and a `generic_thermostat` that heats an
  `input_boolean` from a template sensor reporting an `input_number`, for a heat-only thermostat, with a
  `target_temp_step` of 0.5: without one it steps by its precision, 0.1 °C;
- the `demo` integration's water heaters and humidifiers, among them a dehumidifier;
- a non-administrator user with a long-lived access token.

In the Deck web app, save two Home Assistant accounts: one with that token and one with a wrong token.

## Verification

- **Configuration:** adding the tile opens its settings with the entity ID required; closing them unsaved leaves _No
  entity set_ on the Deck; a new entity ID switches the tile without a restart.
- **Each type:** a tap on the `input_button`, the demo button and a scene fires it once, as Home Assistant's logbook
  shows, and the line tells when it was last used. A press made in Home Assistant shows on the Deck.
- **Scripts:** the script, started from the tile and from Home Assistant, reads _Running_, and a tap while it runs stops
  it.
- **Switches:** a tap and a hold flip each switch type, the icon and its disc at once, and the siren's disc is red; a
  flip made in Home Assistant shows on the Deck; two quick taps on the slow switch end in the position the second asked
  for; the switch that ignores the call springs back 2 s after a tap, and the one Home Assistant refuses springs back
  reading _Home Assistant refused_. A tap on the automation disables it, and its traces show no run. A switch set to
  `unknown` in the developer tools reads _Unknown_ with a grey _?_, and a tap turns it on. With Home Assistant paused,
  taps pile up until one reads _Too many taps_. With neither a tap nor a hold set, the tile shows its position undimmed,
  touches flip nothing, and a touch on the card reads _No action set_ for 2 s.
- **Sensors:** each sensor and binary sensor reads its value, icon and colour as described above, and a change made in
  Home Assistant shows on the Deck. A display precision changed in Home Assistant shows within 5 minutes, and at once on
  saving the tile's settings. The temperature without a `unique_id` shows its value with the decimals it reports. The
  battery, set to 84, 50 and 12, turns green, orange and red, and its icon empties. The timestamp counts down, passes
  and goes on into the past, as _2 minutes ago_.
- **Touch:** a second tap while the press is on its way fires nothing; a swipe that starts on the tile changes the
  scene, fires nothing and leaves no tint; each tap and hold combination behaves as described above. With neither a tap
  nor a hold set, a button's tile reads when it was last used, its icon undimmed, and a touch on it reads _No action
  set_ for 2 s; on an unavailable button it reads _Unavailable_ still. With a 1 s hold and _Tap action_ set to
  _Nothing_, a hold let go early and then held through at once reads _Pressing…_ in place of _Released too early_. A
  setting saved while a finger stays on the tile after its hold fired fires nothing more.
- **Lights:** the card switches each light on and off, and a change made in Home Assistant shows on the Deck. −, +, the
  bar and the presets set the brightness, and a run of taps sends one call, as Home Assistant's logbook shows. The
  colour temperature and hue bars set the light, the icon follows its colour, and the LED strip shows it for 3 s after
  each change on the rows, and stays as it was when the card is tapped. The light that only switches shows no controls.
  The gallery's light capture shows the _Unknown_ state.
- **Thermostats:** − and + step the generic thermostat's target by 0.5 °C within its bounds, and a run of taps sends one
  `climate.set_temperature`, as Home Assistant's logbook shows. A mode chip switches it at once; the demo climate with
  all its modes shows the picker on a 2x1 tile, and stepping across two modes sends only the last. The card turns it
  off, and on again in heat. On the heat/cool entity, − and + step the low end, a tap on the high end selects it, and a
  run of taps sends one `climate.set_temperature` with both ends; the low end stops at the high one. With Home Assistant
  set to US customary units, the demo HVAC reads °F once the tile's settings are saved again, and its target, which has
  no step of its own, steps by 1 °F. Raising the `input_number` changes the temperature on the line, and turning the
  heater's `input_boolean` on and off turns _Heating_ into _Idle_. With Home Assistant paused, + shows the new target
  faint until the line reads _No answer_ and it springs back. With the generic thermostat's `max_temp` raised above 30
  in the developer tools, + past 30 springs back reading _Home Assistant refused_. Set to `unknown` there, it reads
  _Unknown_ with a grey _?_ and no disc.
- **Water heaters:** − and + step the demo water heater's target, and a run of taps sends one
  `water_heater.set_temperature`. A mode chip sets the operation mode at once, and the tile takes its colour. Choosing
  _Off_ strikes the icon through and reads _Off_ in the target row; where the water heater turns off and on, the card
  does the same. With Home Assistant paused, + shows the new target faint until the line reads _No answer_. Set to
  `unknown` in the developer tools, it reads _Unknown_ with a grey _?_ and no disc. Home Assistant checks no water
  heater's bounds, so it refuses no target.
- **Humidifiers:** the card switches the demo humidifier off and on, the tile turning grey and blue at once. − and +
  step its target by 5%, and a run of taps sends one `humidifier.set_humidity`; off, the target row reads _Off_. The
  dehumidifier reads and steps the same way by 1%, and on the hygrostat a mode chip sets the mode at once. With Home
  Assistant paused, + shows the new target faint until the line reads _No answer_. With the demo humidifier's
  `max_humidity` raised above 100 in the developer tools, + past 100 springs back reading _Home Assistant refused_. Set
  to `unknown` there, it reads _Unknown_ with a grey _?_ and no disc.
- **Slow and refused lights:** on the slow light, + shows the new brightness faint until Home Assistant reports it; on
  the one Home Assistant refuses, a preset springs back reading _Home Assistant refused_.
- **Covers and valves:** open, stop and close each demo cover and valve, the buttons dimming at its ends; a run of taps
  on the position's − and + buttons sends one position, as the `call_service` events in Home Assistant's developer tools
  show, and _Stop_ during the run cancels it; a + once the bar follows the moving cover sends the next ten percent above
  where the bar shows it, and the cover stops at that; a tap on the bar moves the cover, the bar following it as it
  moves; the card toggles, and a tap stops the moving Living Room Window and turns the slow garage round while it
  closes. While the slow garage opens, Home Assistant reports its position as 0 and so counts it closed: both buttons
  are dimmed and a tap opens it again, as Home Assistant's own toggle does. The Garage Door shows no position bar, the
  Pergola Roof is a status only, and the Front Garden valve's _Open_ button is dimmed while the valve is open; the cover
  whose state is only assumed keeps open, stop and close lit, whichever it last did; a button on the refused cover reads
  _Home Assistant refused_. A change made in Home Assistant shows on the Deck.
- **Sizes:** the tile at every size, with a long name, a colour light with the rows each size fits, and a sensor's tile
  while it loads.
- **Problems:** each message above, by unbinding the account, entering a malformed ID, an unsupported type and a missing
  entity, binding the wrong-token account, stopping Home Assistant before and after the tile starts, and disabling an
  entity's integration. _Home Assistant too old_, _Communication error_ and _Use an http:// address_ need an instance
  older than 2024.3, a reply larger than the device takes, or an `https://` account the web app refuses to save; the
  gallery's screens capture shows them.

## Constraints

- BMC100 only, at every widget size: 1x1, 2x1, 2x2 and fullscreen.
- Buttons, input buttons, scenes, scripts, switches, input booleans, automations, sirens, remotes, lights, covers,
  valves, sensors, binary sensors, thermostats, water heaters and humidifiers only; other entity types read _Type not
  supported yet_ until the tile supports them.
- A thermostat's presets, fan and swing modes and target humidity cannot be set from the tile yet.
- A water heater's away mode and temperature range cannot be set from the tile yet.
- A thermostat that reports both one target and a range steps the one target, as Home Assistant's own tile does.
- A switch whose state Home Assistant only assumes (`assumed_state`), such as a radio outlet, is flipped like any other:
  the tile cannot send _on_ to one it shows on.
- A light's colour is set by its hue alone, at full saturation; its saturation, effects and favourite colours cannot be
  set from the tile yet.
- A cover's tilt cannot be set from the tile yet, and a valve shows open, stop and close buttons where Home Assistant's
  own tile shows a switch.
- A sensor's value from a list of options reads as Home Assistant stores it, such as `partly_cloudy`, not as its
  dashboard translates it.
- An uptime reads _4 days ago_ where Home Assistant shows _4 days_, and a time is not shrunk to fit as other words are:
  both wait for the device to word them.
- Home Assistant 2024.3 or newer, reached over plain `http://`; encrypted connections are not supported yet.
- Each entity is drawn with the icon Home Assistant gives its type, device class and state, not one set on the entity.
- An entity Home Assistant reports as unavailable keeps its type's icon under the orange _!_, the same for every type,
  though Home Assistant gives an unavailable automation an icon of its own.
- The tile's words are English.
