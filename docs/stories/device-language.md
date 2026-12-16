# Device Language

The language the device speaks, for its display and its web UI.

## User stories

### Pick the language in the web UI

> As a device owner, I want to choose the language my device speaks, so that its display and its web UI are in a
> language I read.

- The general settings list English, as British or American, and every language the BMC application stack ships, each
  named in itself and with its flag where it has one.
- A pick is confirmed in the new language, and the display and the web UI switch to it at once.

### Read the device's own screens in it

> As a device owner, I want to use the device in my native language, so that I can read everything it shows me.

- The first setup, the settings tray, the upgrade progress, the alarm, the offline indicator, a declined restart and the
  banner over a stopped widget are all worded in the device language.
- Relative times the device keeps up to date, such as "5 minutes ago", follow the language's own grammar.
- Chinese ships with the BMC application stack, and its characters draw on every screen.
- A screen that is showing when the language changes redraws in the new one.

### Switch it during the first setup

> As a new owner, I want to switch the language on the device's screen, so that the rest of the setup is in it.

- The first setup's instruction screens show a switch: each language's flag, or its name where it has none.
- A tap sets the same setting the web UI does. A device already set up offers no switch.

### Read the web UI in it

> As a device owner, I want the web UI in my language, so that I can read what it shows me and what it refuses.

- Every page opens in the device language, the Wi-Fi setup pages included.
- A widget's settings form words what it checks itself. What the device refuses, such as a missing required value, stays
  in English.
- A refused login, a wrong current password, and a refused field on the setup, network or date and number forms are
  worded in it by the device.
- A screen reader hears the controls and notifications in it.
- Chinese draws in the system's own Chinese typeface where it has one, otherwise in the device's.

### Switch it on the setup pages

> As a new owner, I want to switch the language on the web setup pages, so that the rest of the setup is in it.

- The header of the setup pages shows the current language's flag and lists every language, each named in itself.
- A pick sets the same setting as the general settings and the device's own switch.
- The switch stays while a device redoes its Wi-Fi, though the device's own screen hides its switch then.

### Read dates and figures as the device writes them

> As a device owner, I want the web UI to write dates, times and figures as my device does, so that the two agree.

- Dates, times and figures follow the device's date, time and number settings, and a change applies at once.
- The alarm pages start the week on the device's first day.

### Read dates as my language writes them

> As a device owner, I want to choose that dates follow my device's language, so that I read them naturally.

- The date format offers *Follow the language* beside the fixed layouts.
- Under it, the device's screens, widgets and web UI write dates, weekdays and months as the language does.
- A language change rewrites them at once.
- The time of day follows the language under any date format. The owner sets only 12 or 24 hours: *9:41 PM*, British
  *9:41 pm*.
- A fresh setup starts on *Follow the language*. A device that saved a layout keeps it.

### Read figures as my language writes them

> As a device owner, I want to choose that numbers follow my device's language, so that I read them naturally.

- The number format offers *Follow the language* beside the fixed formats.
- Under it, the device's screens, widgets and web UI write digits, grouping and the decimal mark as the language does.
- A fresh setup starts on *Follow the language*. A device that saved a format keeps it.

### Keep a fixed format

> As a device owner, I want to keep the date layout and number format I picked, so that dates and figures stay close to
> what I am used to.

The format sets:

- The order and separators of a numeric date, as before.
- The digits of a figure: their grouping, decimal mark, rounding and a plain sign.
- The order of a date with names: the day before the month, even where the layout leads with the year; only `M/D/YYYY`
  puts the month first.
- Where a range names a month its days share: once, after them, but at both ends under `M/D/YYYY`.

The language sets the rest:

- The names of weekdays and months, each in the form the language gives it there, and the mark on a day: Czech *24.
  prosince 2025*, but *prosinec 2025*, and *21. – 23. srp*.
- The time of day, as under *Follow the language*.
- The place of a unit and its plural, and how a range of figures is joined: *61-74 °C* in Basque. Only the web UI's file
  sizes keep one form, *1,5 kB*.

### Keep it

> As a device owner, I want my choice to stay, so that I do not pick it again.

- The language survives reboots and upgrades; a fresh device offering languages starts in British English.
- A device offering languages, upgraded from a BMC application stack without the setting, stays in English: American if
  its date layout was M/D/YYYY, British otherwise.
- A device set to a language it no longer ships, as when an upgrade leaves out its pack, speaks English. The web UI's
  language pickers mark the setting as no longer available and the device's own switch shows none selected, until
  another language is picked.

## Constraints

- The languages sit behind the marker file `/etc/bmc/i18n`, which no device has by default. Without it the device and
  its web UI speak American English as before, though the web UI still writes dates, times and figures by the device's
  settings. Both write a 12-hour time as *9:41 PM*. No picker offers *Follow the language* then, and a device set to it
  writes *24.12.2026* and *1 234 567,89*.
- The web UI follows the marker at once, the device's screens after the device's application restarts.
- A widget's own text stays as the widget writes it.
- Dates, times and figures the device writes for a widget follow the language as far as they do on the device's own
  screens: wholly under *Follow the language*, in part under a fixed format. Relative times always follow it.
- A widget built for a protocol older than 0.13 gets the fixed formats nearest the language under *Follow the language*.
  Its weekday and month names, AM/PM and units stay in English under any format.
- The web UI's alarm pages write a time as *9:41 PM* or *09:41* in every language, the shapes people type a time in.
- Other errors the device reports stay in English.
- Chinese is drawn at the sizes Latin text uses.
- The Chinese typeface covers GB2312, the Simplified Chinese set: a Wi-Fi name in Korean, or with Traditional characters
  or Japanese kanji outside that set, shows those as missing-glyph boxes.
