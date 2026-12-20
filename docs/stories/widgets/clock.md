# Clock Widget

The clock widget displays the current time. It offers an analog or digital face, optional date, seconds, and timezone
readouts, and surfaces the next scheduled alarm. It runs full-screen on every supported platform.

## User stories

### Choose a clock face style

> As a user, I want to pick how the clock looks so it fits the style of my setup.

- The clock face style is one of: analog with a round dial, analog with a rectangular dial, or digital.
- The digital style shows the time as text; the analog styles show rotating hour, minute, and second hands over a dial.
- Changing the style takes effect without removing the widget or losing its other settings.
- On a round display the round analog face is always used; the rectangular and digital styles apply only to rectangular
  displays, where a round dial is not forced. See [Platforms](#platforms).

### Show or hide the date

> As a user, I want to choose whether the clock shows the date so I can keep the face minimal or informative.

- A *Show date* toggle controls whether the date appears alongside the time.
- The date is a reading row with the weekday and month named, not a numeric date. The names are abbreviated.
- Under *Follow the language* the device language writes it.
- Under a fixed layout the language names it, the day before the month: English *Mon 3 Mar*, or *Mon, Mar 3* under
  `M/D/YYYY`.
- Year-first layouts read day-first too, because a year-led reading row scans as a log line, not a clock face.

### Show or hide seconds

> As a user, I want to choose whether seconds are shown so the clock can tick precisely or stay calm.

- A *Show seconds* toggle controls the seconds readout.
- In the digital style this shows or hides the seconds digits; in the analog styles it shows or hides the second hand.

### Show, hide, or override the timezone

> As a user, I want the clock to show a timezone other than the device's so I can track time in another location.

- A *Show timezone* toggle controls whether a timezone label is shown.
- The label shows the city and its UTC offset.
- By default the clock follows the device's system timezone.
- An optional timezone override makes the clock display a chosen IANA timezone instead.
- An unresolvable timezone is shown as unknown rather than as a wrong time.

### Choose the numeral weight

> As a user, I want to adjust the weight of the clock's numbers so they read well on my display.

- The numeral and digit font weight is one of: regular, semi-bold, or bold.

### See the next alarm

> As a user, I want the clock to show my next alarm so I know it is set without opening settings.

- When an alarm is scheduled, the clock shows a bell icon next to the next alarm time.
- The alarm row is shown only at the `full` size; smaller sizes and the BMM101 panel omit it to keep the clock face
  legible.
- When no alarm is scheduled, no alarm row is shown.
- The alarm time is written as the device language writes it, under the device's 12 or 24 hours.

## Constraints

- The widget renders at the shared `small`, `medium`, `large`, and `full` sizes and in the BMM101 panel's own frame;
  layout and detail adapt per size.
- Clock style, date, seconds, timezone, numeral weight, and the timezone override are manifest-driven widget parameters,
  configurable from the web UI.
- Day / night appearance follows the device-wide night mode signal — the clock recolours itself; it is not a per-widget
  setting. See [Night Mode](../night-mode.md).
- The next alarm and the 12-/24-hour time format come from device system state, not from widget configuration.

## Platforms

The clock is supported on every current platform. The panels differ in resolution and shape, so the widget renders the
closest BMC100 size variant and scales that layout to fit the actual viewport instead of overflowing it — except the
digital face on BMM101, which has a layout of its own.

| Platform | Display    | Shape       | Renders as                                                         |
| -------- | ---------- | ----------- | ------------------------------------------------------------------ |
| BMC100   | `1280x480` | rectangular | native `small` / `medium` / `large` / `full`                       |
| BMM100   | `320x240`  | rectangular | the `small` BMC100 variant, scaled to fit                          |
| BMM101   | `480x320`  | rectangular | its own digital layout; the analog faces as `large`, scaled to fit |
| BFM100   | `480x480`  | round       | the analog round face, scaled to fit                               |

- On the rectangular BMM panels the configured face style is honoured.
- The BMM101 digital face puts the timezone above the time and the date below it as a numeric date.
- On a 12-hour clock its day period sits beside the time. With seconds hidden the time grows into the width they free.
- On the round BFM100 the analog round face is always shown regardless of the configured style — its round dial is the
  only face that fits a round display without clipping at the corners.
