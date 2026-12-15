# Forge design language

One design language for Braiins Forge products, in two layers:

- **Forge foundations**: colour, type, icons, corner radii, tone of voice and imagery. They apply to the Deck and BMM
  screens, the web app and the manuals.
- **Forge Material**: interaction and components on Material 3, for the interactive UIs only (the Deck, the BMM boards
  and the web app). Where this definition says nothing, Material 3 applies.

It records what is decided. It starts with the device UI, the first place the language is used, and the component
library that implements it, [`bmc-forge-ui`](../../bmc-render/forge-ui/). Where the definition and the library disagree,
the library is right and the definition is out of date. Open questions are collected at the end, never answered here by
default.

This file is the **definition**: every value, rule and reason, in text, for engineers and for tools. The
[**guide**](README.md) shows the same language in pictures, for people. A change lands in the library and here in the
same commit, and the guide's pictures follow it.

## Contents

- [Preface: measuring contrast](#preface-measuring-contrast)

**Forge foundations**, for every surface:

- [Colour](#colour)
- [Typography](#typography)
- [Icons](#icons)
- [Shape](#shape)
- [Tone of voice and imagery](#tone-of-voice-and-imagery)
- [Tokens](#tokens)

**Forge Material**, for the interactive UIs:

- [Base and departures from Material 3](#base-and-departures-from-material-3)
- [Familiarity and distinctiveness](#familiarity-and-distinctiveness)
- [Device constraints](#device-constraints)
- [Spacing and elevation](#spacing-and-elevation)
- [States and motion](#states-and-motion)
- [Components](#components)
- [The library](#the-library)

**Working with the language:**

- [Where the design lives](#where-the-design-lives)
- [Open questions](#open-questions)

## Preface: measuring contrast

Contrast decides whether text and icons can be read. On the Deck it matters more than on a phone: the screen is read
from a metre away, often in a dark room and by someone half-asleep. So every colour pair here is measured, not judged by
eye on a monitor.

### WCAG 2's contrast ratio

The Web Content Accessibility Guidelines 2 measure contrast as a ratio of the two colours' relative luminance (how
bright each looks, from 0 for black to 1 for white): `(lighter + 0.05) / (darker + 0.05)`. It runs from 1:1 (the same
colour) to 21:1 (black on white), and it is the same whichever colour is the text and whichever the background.

WCAG sorts its requirements into three conformance levels: **A** is the minimum, **AA** is the level standards and laws
ask for, and **AAA** is the strictest, which W3C does not expect a whole product to meet. For contrast, AA and AAA set
these bars:

| Level | Text      | Large text (24 px, or 18.7 px bold) | Controls and graphics |
| ----- | --------- | ----------------------------------- | --------------------- |
| AA    | ≥ 4.5 : 1 | ≥ 3 : 1                             | ≥ 3 : 1               |
| AAA   | ≥ 7 : 1   | ≥ 4.5 : 1                           | —                     |

It is the measure that accessibility standards and laws refer to today.

Its known weakness: it overrates contrast between dark colours. A pair in which one colour is dark scores higher than it
looks. Black text on Forge's main orange `#FE4E27` measures 6.33:1, comfortably AA, yet reads as too weak on the device.
Our screens are dark, so this weakness meets us often.

### APCA, and why we do not use it

The Accessible Perceptual Contrast Algorithm models perception more closely: it tells light-on-dark from dark-on-light
and takes the text's size and weight into account. It gives a lightness contrast, Lc, of up to about 106. It rates the
black-on-orange pair above at Lc 45, too weak, as the eye does.

It was developed as the contrast method for WCAG 3, but it is a public beta, and no standard requires it. WCAG 3 itself
is a working draft that leaves its contrast method undecided and no longer names APCA.

### Our rule

**We measure with WCAG 2 only**, so there is one number per colour pair, and it is the number standards ask for. Text on
the accent fill is held to AA, 4.5:1. An on tile's title and state word, at 24 px bold, are large text, for which 4.5:1
is also AAA. The checks do not use WCAG's lower 3:1 bar for large text.

## Colour

### Principles

- **Dark, neutral surfaces.** Near-black for the screen and neutral greys for everything raised from it. Forge's own
  greys are warm, and a warm tint over a whole screen reads as brown, so the greys stay neutral.
- **Warm white for text, warm black on the accent.** Primary text and icons are Forge Gray 10, `#F8F4F2`, on the
  surfaces, and Forge Gray 100, `#1B1511`, on the accent's light fill. Secondary text goes neutral grey.
- **One accent.** It marks what is on and what is selected. The user picks it from a curated list; it is never taken
  from a wallpaper or any other dynamic source.
- **Colour never carries a state alone.** An on tile is told from an off one twice: by its lightness, a light fill
  5.77:1 apart from the off grey, and by its bold state word ("On" / "Off"). Neither needs colour vision.

### Roles

Colours are named by role, with Material 3's names, so the library reads familiar to anyone who knows Material and the
web app can share the names. In prose the user's colour stays "the accent". No component holds a colour value; each
takes its colours from the theme by role.

The neutral roles make up the **scheme**. Only a dark scheme exists:

| Role                        | Value       | Used for                                                                    |
| --------------------------- | ----------- | --------------------------------------------------------------------------- |
| `surface`                   | `#0D0D0D`   | the screen                                                                  |
| `surface_container_low`     | `#1E1E1E`   | grouped list rows                                                           |
| `surface_container`         | `#262626`   | an off switch's track, a disabled round button, a dialog                    |
| `surface_container_highest` | `#3D3D3D`   | an off tile, round and pill buttons, a slider's track, an unlit day chip    |
| `outline_variant`           | `#5A5A5A`   | a nav tile's outline, a disabled round button's icon                        |
| `outline`                   | `#8A8A8A`   | an off switch's outline and thumb, an unselected category's supporting line |
| `on_surface`                | `#F8F4F2`   | text, icons, the QR pattern                                                 |
| `on_surface_variant`        | `#C8C8C8`   | secondary text, info icons, an unselected category                          |
| `alarm`                     | `#EB6307`   | provisional, see [Not decided yet](#not-decided-yet)                        |
| `scrim`                     | `#00000099` | black at 60 %, laid over the page under a dialog                            |

One role is our own, added in Material's style:

- `alarm`: Material's `error` means a failure, and an alarm is not one. The role holds the orange today's alarm screen
  uses; whether it stays is not decided.

The **accent** has three roles, as in Material 3's dark scheme:

| Role                   | Delicate White | Used for                                                                                                                                     |
| ---------------------- | -------------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `primary_container`    | `#D3B997`      | the accent as a fill: an on tile, a slider's fill, an on switch, a lit day chip, a filled button, the QR's brackets, an off tile's hold ring |
| `on_primary_container` | `#1B1511`      | text, icons and the hold ring on that fill                                                                                                   |
| `primary`              | `#D3B997`      | the accent as a foreground, a light tone: the selected category's icon, the time wheel's colon                                               |

The light tone is the one to use for accent-coloured text and icons on a dark surface. A dark fill drawn as an icon on
grey nearly vanishes, so a preset with a dark fill needs a lighter `primary`; Delicate White's fill is light enough to
be its own.

### Derived colours

Some colours are not roles but follow from them, so they change with the scheme and the accent by themselves:

| Colour         | How it is made                             | With Delicate White | Used for                                                                               |
| -------------- | ------------------------------------------ | ------------------- | -------------------------------------------------------------------------------------- |
| State layer    | `on_surface` at 16 % opacity               | —                   | the press ripple, over any fill                                                        |
| Disabled       | the colour at 40 %, blended over `surface` | —                   | a disabled tile, slider, switch or list row; each button sets its own, see its section |
| Selection tint | `primary_container` at 30 % over `surface` | `#484136`           | the selected category's pill, the time wheel's band                                    |

Disabled and selection tint are blended to an opaque colour rather than drawn translucent: a control's shapes overlap,
and translucent ones would show the seams.

### Accent presets

The user picks the accent from a curated list of presets, never with a free colour picker. A preset carries all three
accent roles and is stored by its id; an id the device does not know falls back to the default.

Every preset passes one contrast check (see the [preface](#preface-measuring-contrast)), which a test runs over the
whole list:

| Pair                                                                             | WCAG 2  | Delicate White      |
| -------------------------------------------------------------------------------- | ------- | ------------------- |
| `on_primary_container` on `primary_container`                                    | ≥ 4.5:1 | 9.60:1              |
| `primary` on `surface`, on `surface_container_highest` and on the selection tint | ≥ 4.5:1 | 10.33, 5.77, 5.35:1 |

The fill against `surface` is not part of the check, because the text on the fill carries the state. Delicate White
measures 10.33:1 there. A custom colour, if one is ever allowed, goes through the same check.

Delicate White is the only preset, and the default.

**Why a light accent.** None of the Forge brand manual's oranges works as the fill. The main orange, `#FE4E27`, and the
lighter ones carry poor contrast: warm white on the main orange is 3.03:1, under AA, and black on it, though 6.33:1,
reads as too weak on the device (see the [preface](#preface-measuring-contrast)). The darker ones turn red, and red
reads as an error. A dark fill of any hue has the same flaw: dark enough to take warm white at 4.5:1, it sits only about
2:1 from the off grey, so on and off lean on hue and the word. Compared side by side on the library's controls, oranges,
browns and a dozen hues from pink to green all measured about the same. A light fill with dark ink turns this round.
Delicate White is a warm off-white, the colour of aged paper: it takes Forge Gray 100 at 9.60:1, AAA, stands 5.77:1
apart from the off grey, and gives off about half the light of pure white, which is gentler in a dark room. It keeps a
trace of Forge's warmth without being an orange, so it is never taken for the alarm or an error. It was picked from
neutral whites, paper tones and darker aged papers, compared the same way.

**Mind the names.** `bmc-ui`'s colour constants are an older palette from IBM's Carbon: its `ORANGE_70` is `#933200`,
not Forge Orange 70. The theme takes its values as hex and never refers to those constants.

### In code

[`bmc_forge_ui::theme`](../../bmc-render/forge-ui/src/theme/mod.rs): `Scheme` holds the neutral roles (`Scheme::DARK`),
`Accent` the three accent roles, `AccentPreset` a pickable accent, and `Theme` the two together. Only colours are
themeable; shapes, spacing and type are constants, because layouts are built around them.

The theme arrives resolved: whoever draws a screen picks the user's preset and the current scheme once and hands the
plain values down. Components never look a preset up, so a new preset needs no change to a widget.

### Not decided yet

- **A colour for alarms.** The `alarm` role holds the orange of today's alarm screen, `#EB6307`, and no library control
  draws it. Whether alarms get a colour of their own, and which, is settled when the alarm screen and the other overlays
  and widgets are designed.
- **The night palette.** Under a warm 2800 K night filter, an estimate puts Forge Gray 100 on Delicate White at about
  6:1, but the filter is not built and no other pair has been measured under it. The contrast check covers the day only
  until then.
- **A light scheme.** The roles leave room for one without touching a component, but none is designed; it would be for
  the day only.

## Typography

### The typeface

All text on the device is set in **Braiins Deck Sans**, in three weights: Regular (400), SemiBold (600) and Bold (700).
Its numerals are the signature of the Deck's identity: the clock, alarm times, countdowns and values. The Deck is read
from a metre away in the dark, so that signature face is a legible one, and no novelty face carries text.

- **Tabular figures.** Every digit is as wide as the others, so a time keeps its place as it changes and times line up
  in a column.
- **A dotted zero**, which tells a zero from the letter O at a glance.

The renderer's default family is Braiins Sans; the library always asks for Deck Sans. Glyphs Deck Sans does not have
come from Noto Sans, and Chinese from Noto Sans SC, without anything for a component to do.

Fonts belong to the device, not to the widget: a widget names only the family and the weight, and cannot bring a face of
its own.

### Scale

Eight roles, largest first. Nothing is set under 18 px, the smallest size that still reads at the Deck's viewing
distance; a test holds every role to it.

| Role            | Size  | Weight   | Used for                                                                     |
| --------------- | ----- | -------- | ---------------------------------------------------------------------------- |
| `display`       | 36 px | Bold     | an alarm's time in its row                                                   |
| `headline`      | 28 px | Bold     | a header's title, a dialog's title                                           |
| `title`         | 24 px | Bold     | a tile's title and state word, the selected category, a small dialog's title |
| `body`          | 24 px | Regular  | a category, an info line                                                     |
| `label`         | 22 px | SemiBold | a pill button's label                                                        |
| `body_small`    | 22 px | Regular  | a row's secondary text, the pager's number, a dialog's text                  |
| `caption`       | 20 px | Regular  | a tile's detail after the state word, a day chip, a small dialog's text      |
| `caption_small` | 18 px | Regular  | a category's supporting line                                                 |

One size sits outside the scale: the time wheel's digits, 64 px SemiBold.

### Weight

- **Bold** for titles and state words, **SemiBold** for button labels and the time wheel's digits, **Regular** for
  everything that is read rather than scanned.
- **Weight also shows selection.** A selected category, a lit day chip and the selected AM/PM pill are bold; the others
  are regular. As with colour, the state is never carried by weight alone.

### Case

Sentence case for every title, label and button: "Add alarm", "Edit alarm", "Night mode". The Forge brand manual's
all-caps buttons are not used.

### Centring

Deck Sans sits its capitals above the middle of its line, so text centred the ordinary way looks high beside an icon or
inside a band:

- **A single line is centred on its capitals.** A line centres its glyph box, 0.78 em above the baseline and 0.22 em
  below it, while capitals reach only 0.698 em. A line centred the ordinary way therefore sits 0.069 em high, 2 px at 28
  px. `TypeRole::cap_centred` lowers it by that much; the header bar's title uses it.
- **Large numbers sit by their own middle.** The figures' middle is 0.349 em above the baseline, the colon's 0.261 em
  (Deck Sans SemiBold). The time wheel places each by its own middle; centred as a line, its 64 px digits sat 4.4 px
  high and the colon 5.6 px below them.

Both offsets are measured from the font files.

### Length

A widget cannot measure its text: the device lays out the words. So components give each line a fixed room, and a line
that does not fit ends in "…": tiles, nav tiles, list rows, categories and the header's title all do. The slider shows
only a number, whose width its digits give. A dialog's title and text wrap instead.

Write for the room, and leave space for translations. German runs longest: "Benachrichtigungen" needs 341 px where a
category's title has 180, so it is cut.

### In code

[`bmc_forge_ui::typography`](../../bmc-render/forge-ui/src/typography.rs): `TypeRole` holds each role as a constant
(`TypeRole::TITLE` and so on, all listed in `TypeRole::ALL`). `style(color)` turns a role into a text style in Deck
Sans, and `cap_centred` centres a line on its capitals.

### Not decided yet

- **A setting for larger text.** The scale is constant today; a system-wide text size would reach widgets as data, like
  the theme.
- **The face for the web app and the manuals.** This section covers the device; whether the other surfaces take Deck
  Sans or Braiins Sans is open.

## Icons

### The set

The library holds one icon set, shared by every screen. Its icons come from
[Material Design Icons](https://pictogrammers.com/library/mdi/) by Pictogrammers, release 7.4.47, under the Apache 2.0
licence.

- **Imported as needed**, one file at a time, into
  [`bmc-render/forge-ui/assets/mdi/`](../../bmc-render/forge-ui/assets/mdi/), with the licence kept beside them.
- **Used as MDI draws them.** An icon MDI has is never redrawn; one is drawn only where MDI has none, as an outline twin
  can be. Identity comes from type and colour, not from the icons' style.
- **Not Material Symbols.** MDI is about twice the size and covers far more home-automation devices, and Home Assistant
  names its icons in it. Its strokes are heavier than Material Symbols' default weight, so it reads better from a metre
  away. Material Symbols is also the set current Android draws with.
- **No brand logos.** MDI also carries companies' logos; none of them is used.
- **Monochrome.** An icon takes the one colour its place gives it (see [Colour](#colour)): `on_surface` on the surfaces,
  `on_primary_container` on the accent, `primary` when selected, `on_surface_variant` for an info icon or an unselected
  category. Colour comes from the state, never from the icon.

| In `icons.rs`   | MDI file         | In `icons.rs`       | MDI file            |
| --------------- | ---------------- | ------------------- | ------------------- |
| `ALARM`         | `alarm`          | `LIGHTBULB`         | `lightbulb`         |
| `ARROW_LEFT`    | `arrow-left`     | `LIGHTBULB_OUTLINE` | `lightbulb-outline` |
| `BRIGHTNESS`    | `brightness-6`   | `PLUS`              | `plus`              |
| `CHEVRON_DOWN`  | `chevron-down`   | `RESTART`           | `restart`           |
| `CHEVRON_RIGHT` | `chevron-right`  | `TAG_OUTLINE`       | `tag-outline`       |
| `CHEVRON_UP`    | `chevron-up`     | `VOLUME`            | `volume-high`       |
| `CLOSE`         | `close`          | `WEATHER_NIGHT`     | `weather-night`     |
| `COG`           | `cog`            | `WEB`               | `web`               |
| `DELETE`        | `delete-outline` | `WIFI`              | `wifi`              |
| `ETHERNET`      | `ethernet`       |                     |                     |

### Sizes

| Size  | Used in                                      |
| ----- | -------------------------------------------- |
| 32 px | tiles and nav tiles, the time wheel's arrows |
| 30 px | categories                                   |
| 24 px | list rows, chevrons, buttons, the slider     |

### On and off

Filled when on, outline when off, as Android's Quick Settings draw them: an LED tile shows `lightbulb` when on and
`lightbulb-outline` when off. A toggle's icon is therefore a pair, and the control draws the one its state needs; an
icon that never shows a state stays single. Where MDI has no outline twin for an icon that shows a state, one is drawn
in MDI's style.

### Shipping icons

A widget carries its own icons. Each icon is compiled in on its own, and the caller registers the ones it draws, so a
widget's package holds only those. Components never use the icons the device itself bundles, which change only with an
update of the BMC application.

To add an icon: take its SVG from the same MDI release into `assets/mdi/`, and add a constant for it in
[`icons.rs`](../../bmc-render/forge-ui/src/icons.rs), with its outline twin if a toggle will show it. Then check its
winding: outlines counter-clockwise and holes clockwise, as `include_svg!` asks. MDI's files don't always follow this,
and a contour wound the other way draws a pixel too fat and closes small cutouts, so reverse it. Reversing keeps the
shape, so the icon is still the one MDI draws.

### Not decided yet

- **An outline moon.** MDI has no outline twin for `weather-night`, so a Night mode tile shows the same moon on and off
  until one is drawn.
- **The whole set or one icon at a time.** Bundling all of Material Design Icons would let the Home Assistant tile draw
  any entity's icon without fetching it from Home Assistant; then the library would draw from that bundle too.

## Shape

### Principles

- **Rounded corners.** The Forge brand manual draws square corners, 1 px borders and all-caps buttons. That part of it
  is out of date for the screens and is not used, nor is the Forge mark's 30° chamfer, nor any slanted or diagonal
  shape.
- **Material 3's shapes**, without Material 3 Expressive's shape morphing: a shape does not change when its control is
  pressed or switched.
- **Few radii, chosen to nest.** Where one shape sits inside or around another, both curves share one centre.
- **Constants, not theme values.** Layouts are built around the radii, so they are not themeable.

### Radii

| Radius               | Value      | Used for                                                                                                          |
| -------------------- | ---------- | ----------------------------------------------------------------------------------------------------------------- |
| `RADIUS_LARGE`       | 20 px      | tiles and nav tiles, a list group's ends, the time wheel's band, the QR card's brackets, a dialog at compact size |
| `RADIUS_SMALL`       | 6 px       | where a list group's rows meet, a skeleton's bars                                                                 |
| `pill`               | height / 2 | pill and round buttons, the slider, switches, day chips, the selected category, the AM/PM pills                   |
| `RADIUS_EXTRA_LARGE` | 28 px      | a dialog at its regular size; none when it fills the whole viewport                                               |

### Nested corners

Where a shape wraps another, its radius is the inner radius plus the distance between them, so both curves share one
centre:

- **The QR card.** Its brackets take the tile radius, 20 px, and stand 16 px off the code, so the finder eyes' corners
  are 20 − 16 = 4 px. The eyes' hole and core are square. A bracket sits on each of the four corners, 4 px wide, with 30
  px arms.
- **The nav tile's outline**, 3 px wide, is drawn on the tile radius less half its width, so its outer edge follows the
  tile's 20 px corner.

### Lines

- **No separator lines.** Rows, groups and zones are split by space, never by a 1 px rule.
- **An outline only where it means something:** a nav tile's 3 px outline sets it apart from a toggle tile, and an off
  switch's 2 px outline draws its track. Nothing casts a shadow.

### In code

[`bmc_forge_ui::shape`](../../bmc-render/forge-ui/src/shape.rs): `RADIUS_LARGE`, `RADIUS_SMALL`, and `pill(height)` for
the radius that turns a shape of that height into a pill.

## Tone of voice and imagery

The voice as a whole and the imagery are not defined yet. Until they are, this section records the wording the device
uses, so that new screens match it.

### Wording

| Pattern                  | Wording                                                                                                                                            | Example                                                                                |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| The state                | a bold "On" or "Off" on a tile; a detail follows a middle dot                                                                                      | "On · Rainbow"                                                                         |
| A wait                   | the action's verb in "-ing" and "…", shown only after 300 ms without an answer                                                                     | "Turning on…", "Deleting…", "Saving…"                                                  |
| A failure                | "Couldn't" and the action; a tile shows it for a few seconds, a dialog keeps it in its text                                                        | "Couldn't turn on", "Couldn't save the alarm"                                          |
| Why a control cannot act | "Needs" and what is missing, where the state word would stand                                                                                      | "Needs Wi-Fi", "Needs the clock set"                                                   |
| A hold                   | at rest, how long to hold and what it does; while held, a countdown and how to stop                                                                | "Hold 5 s to restart the Deck", "Restarting in 3 s · release to cancel"                |
| A question               | the title asks about one action, the text says what happens, the confirming button repeats the title's verb and the other keeps things as they are | "Delete alarm?" · "Cancel" / "Delete"; "Discard changes?" · "Keep editing" / "Discard" |
| Facts in one line        | joined by a middle dot                                                                                                                             | "On · Rainbow", "Restarting in 3 s · release to cancel"                                |
| An ellipsis              | one character, "…", never three dots                                                                                                               | "Turning on…"                                                                          |
| Contractions             | used, as people speak                                                                                                                              | "can't", "couldn't", "won't"                                                           |
| Case                     | sentence case, as in [Typography](#case)                                                                                                           | "Add alarm", "Edit alarm"                                                              |

### Translation

Every string a person reads goes through the translation catalogue (`format_message!`); English is the default. German
runs longest, so write for the room a control has (see [Length](#length)).

### Imagery

Nothing is decided. The system screens use no photographs or illustrations; the icons and the QR card are the only
pictures they draw.

### Not decided yet

- **The voice as a whole, and the imagery.**
- **Seconds and durations.** A hold writes its seconds with a space, "5 s", while a duration uses the locale's short
  units from the translation library without one, "9h 30m", "1d 8h". One form should win.

## Tokens

A token is a named value: a colour role, a type role, a radius, a gap. Components take every colour, type and radius
from a token by name and never hold a raw one, so a value changes in one place. The gaps lay out screens; a component's
own inner measures are named constants beside its code (see [Spacing](#spacing)).

### One source, for now: the library

The library is the only token source today. Its modules hold the values, and this definition mirrors them:

| Tokens       | Where                                                                     | Themeable |
| ------------ | ------------------------------------------------------------------------- | --------- |
| Colour roles | [`theme`](../../bmc-render/forge-ui/src/theme/mod.rs): `Scheme`, `Accent` | yes       |
| Type roles   | [`typography`](../../bmc-render/forge-ui/src/typography.rs): `TypeRole`   | no        |
| Radii        | [`shape`](../../bmc-render/forge-ui/src/shape.rs)                         | no        |
| Spacing      | [`spacing`](../../bmc-render/forge-ui/src/spacing.rs)                     | no        |

Only colours are themeable, through `Theme`; the rest are constants, because layouts are built around them. A change to
a value lands in the library and in this definition in the same commit.

### Later: one file for every surface

The web app, and perhaps the manuals, will need the same values, and they cannot read Rust. The plan is one
platform-neutral token file that every surface reads or is generated from, the library included. The W3C Design Tokens
Community Group format is the candidate.

### Not decided yet

- **The token file's format, parser and place.** Parsing a standardised format is the developer's call, as is whether
  the library's constants are generated from the file or checked against it.
- **What else reads it:** the web app's styles, and the design book's pictures and tables.

## Base and departures from Material 3

Forge Material is Material 3 in its dark scheme. Where this definition says nothing, Material 3 applies; where it says
something else, it says why.

### Taken from Material 3

- **How things work:** tiles that toggle as Android's Quick Settings do, sliders for continuous values, switches for on
  and off, list rows, centred and full-screen dialogs, Back at the top left and ✕ at the top right.
- **The colour role names** of the dark scheme, with `primary` as the light tone and `primary_container` as the fill.
- **Elevation by tone:** surfaces rise through lighter container greys, as Material 3's dark scheme does.
- **The shapes:** rounded corners, pills, and a dialog's 28 px corner, Material 3's extra-large.
- **The press ripple** from the finger, as Android draws it.
- **Sentence case** for every label.

### Left out or changed

| Material 3                                                          | Forge Material                                                             | Why                                                                                  |
| ------------------------------------------------------------------- | -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Material 3 Expressive: shapes that morph, springy motion            | shapes stay as they are; motion only acknowledges a touch                  | the Deck's GPU cannot run it smoothly, and stutter is what makes a device look cheap |
| colour taken from the wallpaper                                     | one accent from a curated list                                             | a light accent of our own, checked for contrast                                      |
| Roboto, Google Sans                                                 | Braiins Deck Sans                                                          | the brand's face, with its numerals as the signature                                 |
| Material Symbols                                                    | Material Design Icons                                                      | see [Icons](#icons)                                                                  |
| shadows on raised components                                        | none; tone only                                                            | the brand draws no shadows, and the GPU is weak                                      |
| a 32 % scrim behind a dialog                                        | black at 60 %, the `scrim` role                                            | 32 % barely shows on the near-black screen                                           |
| a dialog that fades and scales in                                   | a dialog that opens at once                                                | a fade would redraw the whole page under it on every step                            |
| a pressed state layer at 10 %; the ripple finishing in about 150 ms | the state layer at 16 %; a 700 ms spread that finishes over 350 ms on lift | chosen on the Deck: the faster finish read as too quick                              |
| disabled content at 38 % and container at 12 % opacity              | the whole control at 40 %, blended opaque                                  | translucent shapes would show their seams where they overlap                         |
| a 52 × 32 switch with an icon in its thumb                          | 64 × 36, a 20 px thumb off and 28 px on, no icon                           | our own drawing, one of the details that make the Deck look like itself              |
| a long press for a second action                                    | a hold with a visible ring, and one action per control                     | the Deck has no haptics to say when a long press has registered                      |
| a snackbar at the bottom                                            | the failure told in place, on the control that failed                      | a bottom snackbar is one of the tells of a stock Android device                      |
| the dial time picker                                                | a time wheel with arrows                                                   | a dial in a dialog ran at 7–10 fps on the Deck, while the wheel moves only text      |

### Our own additions

Material 3 has no counterpart for these; [States and motion](#states-and-motion) and [Components](#components) define
them:

- **The hold ring** around a control's icon, with a countdown in words.
- **The disabled shake:** a disabled control shakes when pressed and lights up the reason it cannot act.
- **The pending rule:** a control shows the state asked for at once, and says it is waiting only after 300 ms.
- **The QR card** with the accent's corner brackets.
- **Day chips** as round toggles.

## Familiarity and distinctiveness

The Deck has two goals that look like they pull against each other: anyone who has used a phone should know how to
operate it, and nobody should take it for another cheap Android tablet. They don't conflict, because they apply to
different layers.

- **Interaction is familiar.** How things are reached, pressed, dragged and dismissed follows what people already know
  from Android and iOS. Learning curves don't belong on a clock that is touched half-asleep at 6 a.m.
- **Identity is our own.** What the screen looks like at a glance — type, colour, icons, the signature details — belongs
  to Forge and to no phone vendor.

A "cheap Android tablet" is recognised by a few tells, not by Material itself: stutter and lag, stock Roboto and the
default Material colours, untouched system icons, Android's status and navigation bars, an app-icon grid, white dialogs
and snackbars. Avoid those, and Material underneath stops being visible.

### How the phone vendors handle it

Every big Android vendor keeps Android's way of working and draws its own identity on top; they differ in what that
identity is made of. Google's Material 3 Expressive builds it from shapes that morph, springy motion and colour taken
from the wallpaper. Samsung, Xiaomi and OnePlus lean on blur and translucency, and their skins converge on Apple's
glass: a trend rather than an identity, and one the Deck's GPU cannot draw anyway.

Nothing stands out with the cheapest means. It keeps Android's interaction untouched, skips Material 3 Expressive, and
builds its identity from typography, a strict black, white and grey palette with one red accent, and its own monochrome
icons. None of that costs GPU time, so the Deck follows it: Deck Sans and its numerals play the part of Nothing's
dot-matrix face, though legible at every size; the palette is neutral greys with one rust accent; surfaces are flat,
raised only by tone; and Quick Settings behave as people know them. Of Nothing's levers, only the icons are left alone.
The Deck's LEDs could one day play the part of Nothing's Glyph lights; that is decided elsewhere, and press feedback
never uses them.

### Rules

Familiar, kept as people know it:

- swipe down from the top for the tray, an upward swipe or ✕ to close it;
- tiles that toggle on a tap and open detail on their chevron;
- sliders for continuous values, switches for on and off, Back top-left;
- list rows, confirmations and pickers behaving the way their Material counterparts do.

Distinct, owned by Forge:

- Deck Sans everywhere, its numerals as the signature;
- the Forge palette: neutral dark surfaces, warm white text and one accent, never dynamic colour;
- our own press feedback, the state word ("On" / "Off") on tiles, and our own switch drawing.

Never:

- Android's system chrome: its status bar, navigation bar, app grid or the look of its Settings;
- Roboto or stock Material colours;
- blur, glass or translucency;
- snackbars at the bottom or white dialogs over a dark screen;
- an animation the Deck cannot run smoothly. On this hardware, stutter is what makes it look cheap; nothing else does so
  as much.

### Sources

- [Material 3 Expressive deep dive (Android Authority)](https://www.androidauthority.com/google-material-3-expressive-features-changes-availability-supported-devices-3556392/)
- [Android 16 QPR1 with Material 3 Expressive (9to5Google)](https://9to5google.com/2025/09/03/android-16-qpr1-pixel/)
- [One UI 8.5 Quick Panel (Samsung Magazine)](https://samsungmagazine.eu/en/2026/06/03/nejvetsi-novinka-one-ui-8-5/)
- [One UI 8.5 features (Gizmochina)](https://www.gizmochina.com/2026/05/02/5-one-ui-8-5-features-i-cant-wait-to-use/)
- [HyperOS 4 rollout and design (Techloy)](https://www.techloy.com/xiaomi-hyperos-4-update-rollout-schedule/)
- [HyperOS 4 on Android 17 (Android Headlines)](https://www.androidheadlines.com/2026/11/xiaomi-hyperos-4-android-17-rollout.html)
- [OxygenOS 16 features (Fonearena)](https://www.fonearena.com/blog/466806/oneplus-oxygenos-16-features-device-list.html)
- [OnePlus exits the US and Europe (9to5Google)](https://9to5google.com/2026/07/16/oneplus-us-europe-shut-down-official/)
- [Nothing Phone (4a) review: software (GSMArena)](https://www.gsmarena.com/nothing_phone_4a-review-2948p4.php)
- [Nothing OS 4.0 (Androidayuda)](https://en.androidayuda.com/news/Mobile/Nothing-presents-Nos-4-0-all-the-new-features-that-change-the-experience/)

## Device constraints

What the hardware and the platform allow shapes every rule above. These are the facts the design rests on.

### Screens

- **The Deck:** 1280 × 480, landscape. The components are sized for it.
- **A widget draws inside its own viewport:** the whole screen or one tile of the Deck's widget grid, down to 638 px
  wide for a medium tile. The same widget also runs on the BMM boards, BMM101 at 480 × 320 and the narrower BMM100, and
  on the round BFM100.
- **A component that adapts picks its size from the viewport alone**, as the dialog does, since a widget cannot measure
  its text.

### Reading and touching

- **Read from about a metre away**, often in a dark room and often half-asleep: hence text of 18 px and more, and
  contrast that is measured rather than judged by eye.
- **Touched by a finger at arm's length:** a touch target is at least 48 px. Buttons, round buttons and the slider are
  48 px tall, day chips 56, categories 68 and tiles 104. The switch, at 36 px, is the one exception today.
- **No haptics:** nothing tells the finger that a long press has registered, so a hold shows its progress as a ring
  instead.
- **A warm night filter is planned;** colours are checked for the day only until it exists.

### Drawing

- **A weak GPU:** no blur, no glass, no shadows. Stutter is what makes a device look cheap, more than anything else.
- **About 30 frames a second:** overlays redraw every 33 ms, so a frame with a press ripple has to fit that budget.
- **The surface draws every step of a motion itself**, rebuilding its tree each frame; only what changed is repainted.
  Components never hand the renderer an animation to play.
- **Rules learnt on the Deck:**
  - anything that changes as a finger moves must not sit on top of large shapes; a change on a tap is cheap;
  - moving text keeps one glyph size and fades by colour, never scales: scaled text snaps to whole pixel sizes, and
    every new size is rasterised mid-drag;
  - an editor with moving parts goes on a full-screen page, not in a dialog over a busy page; a dialog holds a short
    question, or a form small enough to sit still.
- **A canvas clips to its rectangle**, not to its rounded corners, so a ripple is clipped to its control's outline.

### What a widget can use

- **The library is compiled into each widget**, and the device receives only the drawn tree. A new component or a
  changed look ships with the widget, never with an update of the BMC application.
- **Only drawing primitives the device already has:** paths, circles, arcs, rectangles, text and SVG. A new primitive
  needs a protocol change that lands on the device first; an older device would drop the widget's whole frame.
- **Never the device's built-in components** (its button, switcher, progress bar and the like), whose look changes only
  with an update of the BMC application.
- **Fonts are the device's; icons travel with the widget** (see [Icons](#icons)).
- **Widgets run in an interpreter:** rebuilding the tree every frame of a ripple is accepted, and optimised only if it
  shows.

### Not decided yet

- **The components' sizes on BMM101** and the other smaller screens.
- **The switch's touch target.** Its 36 px track is its whole touch area, under the 48 px the rule asks; either the
  switch reaches further than it draws, or the row around it takes the touch.

## Spacing and elevation

### Spacing

Screens are laid out with four gaps on a 4 px grid:

| Token           | Value | Used for                                          |
| --------------- | ----- | ------------------------------------------------- |
| `ROW_GAP`       | 4 px  | between the rows of a list group                  |
| `GAP_SMALL`     | 8 px  | small gaps inside a block, such as between pills  |
| `BLOCK_GAP`     | 16 px | between blocks of a screen, such as between tiles |
| `SCREEN_MARGIN` | 24 px | from the screen's edge                            |

They are for laying out screens around the components. A component keeps its own inner measures, such as a row's padding
or the gap between an icon and its label, as constants beside its code; only the list group takes `ROW_GAP` from this
scale.

**Gaps are our separators.** Groups, rows and zones are told apart by the space between them and by their tone, never by
a line: no rule between list rows, no divider between groups, no border around a pane. A list group is one shape split
by 4 px gaps, with large corners at its ends and small ones where rows meet (see [Shape](#shape)).

The desktops show the two ways. KDE Plasma's System Settings draws a rule under every sidebar row, a band behind every
section header and a border around every pane, and the lines end up louder than the content they divide. GNOME's
Settings leans on space and grouped cards instead, and keeps its hairlines to the rows inside a card and a few between
sidebar groups. We go one step further and keep none. The [guide](README.md#spacing-and-elevation) shows both screens
side by side.

### Elevation

Surfaces rise by tone, as in Material 3's dark scheme, and nothing casts a shadow. From the bottom:

| Step | Role                        | What sits there                         |
| ---- | --------------------------- | --------------------------------------- |
| 0    | `surface`                   | the screen                              |
| 1    | `surface_container_low`     | list rows                               |
| 2    | `surface_container`         | a dialog's panel, an off switch's track |
| 3    | `surface_container_highest` | off tiles, buttons, a slider's track    |
| on   | `primary_container`         | what is on or chosen: the accent's fill |

A control sits at least a step above what it lies on: the buttons of a dialog (step 3) on its panel (step 2). A dialog
lifts itself off the page by sinking the page instead: the page behind it lies under the `scrim`, black at 60 %.

### In code

[`bmc_forge_ui::spacing`](../../bmc-render/forge-ui/src/spacing.rs) holds the four gaps; the elevation steps are the
colour roles in [`theme`](../../bmc-render/forge-ui/src/theme/mod.rs).

## States and motion

### Rules

1. **A pressable control shows a press.** Nothing should be silent under the finger; two controls still are: the switch,
   which shows only its new state, and the time wheel's AM and PM pills.
2. **A press never changes how the state looks.** No inversion and no fill swap: a white on tile that turned dark under
   the finger would read as switched off. The press is a **ripple**, the state layer (`on_surface` at 16 %) as a circle
   spreading from the finger, over an off and an on fill alike. The time wheel's arrows are the exception: they hold no
   state, and fill an accent pill while pressed (see [Time wheel](#time-wheel)).
3. **A hold shows as a ring around the control's icon**, 6 px from it and 6 px wide, with round caps, filling clockwise
   from the top: in the accent's fill on a control that is off, in warm black on one that is on. The icon sits at the
   control's edge, so the finger rarely covers it.
4. **The words say what a hold does:** at rest how long to hold and what it does, while held a countdown and how to stop
   (see [Tone of voice](#wording)).
5. **A control does one thing:** a tap or a hold, never both, and there is no long press. Without haptics nothing tells
   the finger a long press has registered, and a second action on the same control cannot be found.
6. **The surface draws every step itself**, rebuilding its tree each frame; components never hand the renderer an
   animation to play.
7. **Press feedback has no colour of its own**, the wheel's arrows aside (rule 2): no colour sweeps, which a warm night
   filter would wash out and which compete with the state's colours; no glow, which reads as dated text effects and
   needs blur; no LEDs, which belong to the user's light effects. Sound is out of scope for now.

### States

| State             | Look                                                                                                     | Timing                                                           |
| ----------------- | -------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- |
| Pressed           | the ripple spreads from the finger, from 8 % of its reach to the farthest corner                         | 700 ms while the finger stays down, ease-out cubic               |
| Lifted            | the ripple finishes spreading while it fades                                                             | 350 ms                                                           |
| Slid off          | no toggle; the ripple stops where it is and fades                                                        | 150 ms                                                           |
| Pending           | the state asked for shows at once; nothing moves; the state word becomes "Turning on…"                   | the words only after 300 ms without an answer                    |
| Failed            | the control flips back and says why ("Couldn't turn on")                                                 | for a few seconds                                                |
| Disabled          | the whole control at 40 % over the surface; its reason stands where the state word would ("Needs Wi-Fi") | —                                                                |
| Disabled, pressed | no ripple and no toggle; the control shakes sideways while its reason lights up to full                  | 6 px, four swings dying out over 320 ms; lit 600 ms, dims 400 ms |
| Hold at rest      | the hint at 70 %, blended into the control's own fill, so it keeps 4.5:1 on the accent                   | —                                                                |
| Holding           | the ripple at once; then the ring fills while the words count down                                       | the ring appears after 200 ms; fills over the hold's length      |
| Hold done         | the ring stays full, so the completion reads                                                             | 300 ms                                                           |
| Let go early      | the ring drains back, the control shakes as a disabled one does, and the hint lights up                  | drains over 300 ms                                               |

Only the toggle tile and the hold row shake today: the other controls, disabled, simply show no ripple. A failure is the
caller's to show, through the state word.

Selection is a state too, but not a motion: a selected category sits on the selection tint and its title turns bold (see
[Colour](#derived-colours) and [Typography](#weight)).

### Other motion

- **Dialogs open and close at once**, with no fade; the page behind sinks under the scrim in the same frame.
- **The time wheel follows the finger one to one.** On a lift it coasts and settles onto a row, ease-out cubic; a tap on
  a faded row rolls to it; its arrows step by one, and held they repeat. Its motion lives with the caller.
- **Nothing moves on its own.** There is no idle animation, no shimmer on a loading row, no springy settle.

### In code

[`bmc_forge_ui::motion`](../../bmc-render/forge-ui/src/motion/mod.rs): `Ripple`, `Hold` and `Shake` hold each motion's
state. Each keeps when it started and is sampled at the `now` the caller passes, a `Duration` on the caller's monotonic
clock, so a frame arriving late after an idle stretch draws only the time that really passed. An overlay reads its
`Instant`; a widget has no clock to read until the host offers one, and adds up its frames' time meanwhile. Each says
whether it still moves, so the caller knows to ask for another frame. A component takes the motion as a sampled value
(the ripple's centre, radius and opacity; the ring's share; the shake's offset) and only draws it.

### Not decided yet

- **A loading indicator.** Alternatives are drawn and stored, but none is picked until a screen needs one; a late list
  shows its skeleton rows meanwhile.
- **The time wheel's feel on the Deck:** how far it coasts, how fast it settles, and whether its arrows are visible
  enough at rest.
- **The slider while dragged:** today the state layer covers the whole track, a choice made while building the library
  and not yet confirmed.

## Components

Every component is a plain struct of values with a `view` method that takes the theme and returns the drawn tree; a few
take more, such as the dialog's page and viewport and the pill button's backdrop (`view_on`), and the pager returns
nothing while one page holds everything. It holds no state and does no I/O: the caller passes strings already
translated, gives each touchable part its key and decides what a tap does, and owns the motion, handing the component a
sampled ripple, ring or shake (see [States and motion](#states-and-motion)). Two small enums recur: `Toggle` (`Off`,
`On`) and `Availability` (`Enabled`, `Disabled`).

Each component has a gallery scene at the Deck's size showing all its states side by side. The capture of those scenes
is the review record of what the device draws:
`just gallery::capture "$PWD/bmc-render/forge-ui/gallery/capture.toml" forge-ui`.

### Switch

On or off, for a setting in a list row. 64 × 36. On: the accent's fill with a 28 px warm-white thumb at the right. Off:
a 2 px `outline` ring around `surface_container`, with a 20 px `outline` thumb at the left. It flips the moment it is
tapped; disabled, it is drawn at 40 %.

### Icon button

A round button with an icon alone: Back, ✕, the pager's arrows. A 48 px circle in `surface_container_highest` with a 24
px icon. Pressed: the ripple. Disabled: `surface_container` with the icon in `outline_variant`.

### Pill button

A button with words: Settings, Add alarm, a dialog's actions. 48 px tall, a full pill, its label in `label` type, 24 px
of padding at either end, or 20 px before an optional 24 px icon that sits 8 px from the label. A button with an icon
alone is the round icon button.

- **Tonal**, in `surface_container_highest`, for most buttons; **filled**, in the accent, for the one action a dialog
  confirms.
- **Pending:** while its request is out, it reads its pending label, such as "Deleting…", set by the caller after 300
  ms.
- **Disabled:** `on_surface` at 12 % for its body and 38 % for its label, blended over what it lies on, so it keeps a
  body a step above a dialog's panel as well as above the screen.

### Toggle tile

Something to switch on and off from a grid, as in Quick Settings: LED, Night mode. 104 px tall, as wide as its column. A
32 px icon at the left, then the title and, under it, the state in bold ("On", "Off") with an optional detail after a
middle dot.

The icon is centred 50 px from the left edge and the words start at 92 px, ending 20 px short of the right edge, where
the corner's rounding begins, so a long title ellipsises before it. The nav tile places its icon and words the same way.

- **On** fills with the accent and shows the icon filled; **off** is `surface_container_highest` with the icon in
  outline (see [On and off](#on-and-off)).
- **Tap or hold:** a tile does one or the other. A hold tile, such as Restart, shows its hint where the state would be
  and fills the ring.
- **Pending, failed, disabled and let go early** as in [States](#states).

### Nav tile

A tile that opens a page rather than switching something: Alarms. Laid out as a toggle tile, but with no fill: a 3 px
`outline_variant` outline, a supporting line under the title, and a 24 px chevron 24 px from the right edge, the words
ending 16 px before it. With no supporting line, the title alone centres on the tile. Pressed: the ripple.

### Slider

A continuous value: brightness, volume. 48 px tall, a full pill, as wide as its place. The accent's fill runs from the
left to the value over a `surface_container_highest` track. A 24 px icon is centred 30 px from the left end. An optional
number, such as the percentage, ends 20 px short of the right end, in Title. Only a number: a widget cannot measure
text, but Deck Sans's digits are all 0.6 em wide, so the slider knows a number's width from its digits. While dragged,
the state layer covers the track. Disabled at 40 %.

Neither the icon nor the number ever lies across the fill's edge: warm black reads only on the fill and warm white only
on the track, and the renderer cannot split a glyph between them. So each moves to one side, as Android's sliders move
their icon:

- **The icon** sits in its place in warm black once the fill is 60 px long, room for it with 18 px on either side. Below
  that it rides the track in warm white, 18 px ahead of the fill's edge.
- **The number** stays at the right end in warm white until the fill comes within 20 px of its first digit. Then it
  turns warm black and rides inside the fill, ending 20 px before the fill's edge, back at the right end when the slider
  is full.

### List group and list row

A settings list. A group is one shape: rows 4 px apart, 20 px corners at its ends and 6 px where rows meet, in
`surface_container_low`. A row is 64 px tall, or 88 px where the caller lays content of its own over the row, as the
alarm list does; it has 24 px of padding.

- **Leading:** the title, with an optional 24 px icon 16 px before it.
- **Trailing,** 16 px after the words: nothing; a switch with a key of its own, as available as its row; a value the row
  only shows, such as an IP address; or, for a row that opens a page, its value if it has one and a chevron, 8 px apart.
  Beside a value the title keeps its whole width, and the value takes what is left, ending in "…" when it runs out: a
  title is ours and is kept short enough to leave a value room, while a value, such as a network's name, can be any
  length.
- **Pressed:** the ripple, clipped to the row's shape. **Disabled:** at 40 %, no ripple.
- **Skeleton:** while the data is late, a row of the same shape with static bars in `surface_container_highest`, as the
  QR card's skeleton: one bar where its title would be, at either height, and one where its trailing control would be.
  Nothing moves and nothing answers a touch; the caller decides when to show it (the alarm list, after 300 ms).

### Hold row

A row that acts once held, on a settings page: Reconfigure Wi-Fi, Restart. 88 px tall, as a tall list row, and as wide
as its column, in `surface_container_low` with 20 px corners. A 48 px disc in `surface_container_highest` is centred 52
px from the left edge, with a 24 px icon on it; the hold ring goes round the disc. The words start at 100 px and end 24
px short of the right edge: the title, and under it a caption for the hint.

- **The hint** rests in `on_surface_variant`. While the row is held, and once it has failed, the words count down or say
  why at full `on_surface`, in bold. A hold let go early lights the hint the same way as it shakes, turning bold once
  half lit: a caption can turn bold, where the toggle tile's status, bold already, can only turn brighter.
- **Pressed:** the ripple. **Disabled:** at 40 %, no ripple and no ring; a press shakes it and lights its reason.
- It takes the toggle tile's status and feedback, so a page drives both from the same motion values.

### Category item

One entry of the Settings app's category list: Alarms, Display, Sound. 288 × 68: a 30 px icon, the title, and a
supporting line under it ("2 set · next at 06:30"). The icon is centred 44 px from the left edge and the words start at
88 px, ending 20 px short of the right edge. Selected: the selection tint as a pill behind it, the icon in the light
accent (`primary`) and the title bold. Unselected: the icon and title in `on_surface_variant`, the supporting line in
`outline`. With no supporting line, the title alone centres on the item. Pressed: the ripple.

### Header bar

The top of a page. 48 px tall: an optional Back button 20 px before the title, the title in `headline` type centred on
its capitals, an optional pill button 16 px beside the title (Add alarm), and ✕ at the far right.

### Pager

Pages through a list too long for the screen. A 64 px column of two 56 px round arrows, 10 px above and below the page
number the caller passes, already localised ("1/2", `body_small` in `on_surface_variant`), centred on the list beside
it. An arrow with nowhere to go shows no press. With one page it draws nothing.

### QR card

A QR code to open the device's page on a phone. Light modules straight on the surface, with no plate: an inverted code,
level M, with a 4-module quiet zone. Phones scan it as it is drawn. The finder eyes are rounded and nest inside the
accent's corner brackets (see [Nested corners](#nested-corners)). With nothing to encode yet, it draws a skeleton of the
same size: brackets and eyes in `surface_container_highest`, no modules, on the grid of a LAN address so the code that
arrives later lands its eyes in the same place.

A widget leaves encoding the code to the host instead of spending its own fuel on it. The host draws the eyes square,
and its code spans the card, so the brackets cross the quiet zone at the card's edge rather than 16 px off the code.

### Dialog

A centred question or a small form over the caller's own viewport. The page beneath sinks under the `scrim`, which takes
every tap the panel does not: a tap outside the panel sends the caller's key, or nothing. A panel that covers the whole
viewport leaves no outside to tap.

| Size    | When                                           | Padding | From the edges           | Corner | Title / text              |
| ------- | ---------------------------------------------- | ------- | ------------------------ | ------ | ------------------------- |
| Regular | at least 480 × 320, such as the Deck or BMM101 | 40 px   | 24 px, at most 560 wide  | 28 px  | `headline` / `body_small` |
| Compact | at least 400 px wide, and every round viewport | 24 px   | 12 px                    | 20 px  | `title` / `caption`       |
| Fill    | anything smaller                               | 20 px   | none: the whole viewport | none   | `title` / `caption`       |

- **Inside the panel** the title sits 16 px above the content and the actions 24 px below it.
- **Actions** are pill buttons at the right, 12 px apart, the dismissing one (tonal) left of the confirming one
  (filled); a destructive action in a form, such as Delete, sits at the far left.
- **A form** brings its own content and states its own size; it exists only where that size fits.
- **A dialog over a dialog** is the second built over the first, which then sinks under its scrim as a page does.
- It opens and closes at once, and the size comes from the viewport alone, since a widget cannot measure its text.

### Time wheel

A time of day, for an alarm. Two wheels, hours and minutes, each 152 px wide and three rows of 72 px, with the colon
between them in a 40 px column.

- **The middle row** sits on an 80 px band in the selection tint, its digits 64 px SemiBold and the colon in the light
  accent; the rows above and below fade to 30 %.
- **Arrows** above and below each wheel, 12 px from it: bare 32 px chevrons in `on_surface_variant`, in the light accent
  while their wheel rolls, and on an accent pill while pressed. Each answers over 152 × 48.
- **12 h** adds AM and PM as two 88 × 48 pills, 8 px apart, 24 px beside the minutes, labelled in `caption` type; the
  selected one in the accent and bold. They show no press yet.
- The caller drives the drag, the coast and the settle, and hands the wheel how far it has rolled.
- **The time rolls as a clock's does:** minutes rolled past 59 or 00 move the hour, and an hour crossing noon or
  midnight moves the lit pill from AM to PM or back, while the wheel is still rolling. The wheel also gives the time a
  lift or a tap leaves: an arrow steps by one, or to the next multiple of five once the caller hurries a held one, the
  minutes carrying into the hour either way.

### Day chips

Seven round toggles, one per weekday, for an alarm's repeat days. 56 px circles 12 px apart, 464 px in all, each with a
two-letter label in `caption` type. Lit: the accent's fill with the label bold. Unlit: `surface_container_highest` with
the label in `on_surface_variant`. Each chip is its own toggle and flips at the tap. The caller sets the order from the
locale's first day of the week and passes the names; the chips know nothing about alarms.

### Tile body

Not used on its own: the rounded body that tiles, nav tiles, round buttons, category items, list rows, hold rows and day
chips are drawn on, with the ripple clipped to its corners and the hold ring around its icon.

## The library

Forge Material on the device is the crate [`bmc-forge-ui`](../../bmc-render/forge-ui/), in `bmc-render/forge-ui/`. It
depends on the UI primitives (`bmc-ui`), the macro that embeds the icons, `palette` for blending colours and measuring
their contrast, and `qrcodegen`, the QR encoder the device's own QR uses; nothing else.

### Why the look ships with the widget

Each widget and overlay compiles its own copy of the library and sends the device only the drawn tree. A new component,
a new parameter or a changed look is a library change shipped with the widget, never a new device API, an update of the
BMC application or a protocol change. The device draws primitives; the Forge look lives above them.

Android made the same move for the same reason. Its widgets once shipped with the operating system, so a fix or a new
attribute waited for an OS update; AndroidX, then Jetpack Compose with its Material library, moved the UI into a library
each app bundles, and left the platform to draw.

The device's built-in components (its button, switcher, progress bar and the like) existed because animating in a widget
was not feasible. With the surface drawing every frame, it is, so they are being left behind: existing widgets move onto
the library as they are next touched.

### Trade-offs, accepted

- **Each widget bundles its own copy.** Our widgets are rebuilt and updated together, so their copies do not drift.
  Third-party widgets may draw their own UI; that is theirs to decide.
- **A fix needs a rebuild** of the widgets that use the component, not one update of the BMC application.
- **Size:** every widget carries the code it uses and the icons it registers; unused components are dropped when it is
  linked. The whole library was estimated at 30–80 kB per widget.
- **System-wide settings travel as data:** the resolved theme, night mode, a future text size. A data interface rarely
  needs a protocol change, unlike a drawing one.

### Adding a component

A component lands in the library with:

- its own module, a struct of plain values with `view(&self, theme)`, drawn from primitives the device already has;
- a gallery scene showing every state at the Deck's size, and a shot of it in the capture recipe;
- tests of its behaviour, not of its exact drawing;
- its entry under [Components](#components) here, and the guide's picture refreshed.

## Where the design lives

The design of the device UI is kept in **this repository**, next to the code that implements it. Figma is not its source
of truth.

### Why the repository

- **People and AI work on the same files.** An agent reads and edits Markdown and SVG as text, and a person refines an
  SVG in a vector editor of their choice, such as Inkscape. The agent generates, a person refines, and the agent
  continues from the refined file.
- **Design and code change together.** A merge request carries the design change, the implementation and the gallery
  capture side by side, and one review covers all three. The design cannot drift away from the code unnoticed.
- **History and diffs.** Git records who changed what and why, as it does for code.
- **No export step for assets.** Icons drawn in the design are the files the device renders.
- **No account, licence or lock-in.** Anyone with a clone can open the design.

### What Figma is still for

Figma stays where people outside the team work, such as marketing. Figma imports SVG, so a screen can be handed over one
way. Anything decided in Figma that affects the device comes back as a change here.

| Figma                           | Here                                                                       |
| ------------------------------- | -------------------------------------------------------------------------- |
| Components and variants         | the library's components, each with a gallery scene showing all its states |
| Auto layout                     | layout rules in this definition and in code                                |
| Live collaboration and comments | merge requests and their review threads                                    |
| Clickable prototypes            | single-file HTML prototypes, as the settings tray had                      |

### Where in the repository

- **`docs/design/forge-design-language.md`**, this **definition**: every value, rule and reason, in text. A change lands
  in the library and here in the same commit.
- **`docs/design/README.md`**, the **guide**: the same language in pictures, for people, with the key values named in
  its words.
- **`docs/design/*.svg`**, the guide's pictures, and **`docs/design/examples/`**, screenshots from elsewhere, each
  credited where it is shown.
- **The gallery scenes** beside each component in `bmc-render/forge-ui/gallery/`: the record of what the device draws.

How the guide is published, and whether it moves to a brand repository of its own, is not decided yet
([Open questions](#open-questions)).

### Rules for the files

- **Drawn at real size.** A picture draws the Deck at 1 px to 1 px, so measurements read straight off the file; a zoomed
  detail says so.
- **Text stays text.** Labels use the real typeface (Braiins Deck Sans from `assets/fonts/`) and are never converted to
  outlines, so they stay editable and readable to an agent.
- **Colours come from the roles.** Every control drawn uses the values in [Colour](#colour). Only a picture's canvas and
  its annotations may use other greys.
- **Real icons only.** A picture draws the library's MDI icons, never stand-ins that a reader could take for the set.
- **Named groups.** Groups carry meaningful ids (`tile-on`, `wheel-band`), so an agent and a person talk about the same
  element.
- **Generated, then owned.** A script may generate a picture's first version, kept out of the repository in `.tmp/`.
  Once a person has edited the picture, the file is the source and is never regenerated over.
- **Values change in step.** A value that changes in the library changes in this definition and in the pictures that
  show it, in the same commit.
- **Renders on demand, with one exception.** PNG previews are produced into `.tmp/` when needed; only the guide's
  component sheet, a gallery capture, and the credited screenshots in `examples/` are committed (as LFS files); the
  sheet is refreshed whenever a component's look changes.

## Open questions

Everything not decided yet, by section. Each is answered in its own section once it is.

- **Colour:** a colour for alarms; the night palette; a light scheme ([Colour](#not-decided-yet)).
- **Typography:** a setting for larger text; the face for the web app and the manuals ([Typography](#typography)).
- **Icons:** an outline moon; the whole MDI set or one icon at a time ([Icons](#icons)).
- **Tone of voice and imagery:** the voice as a whole and the imagery; how seconds and durations are written
  ([Tone of voice and imagery](#tone-of-voice-and-imagery)).
- **Tokens:** the token file's format, parser and place, and what else reads it ([Tokens](#tokens)).
- **Device constraints:** the components' sizes on BMM101; the switch's touch target
  ([Device constraints](#device-constraints)).
- **States and motion:** a loading indicator; the time wheel's feel on the Deck; the slider while dragged
  ([States and motion](#states-and-motion)).
- **Where the design lives:** how the guide is published, and whether it moves to a brand repository; a tidy step for
  hand-edited SVGs that strips editor noise without merging their structure; whether a check lists any colour in a
  picture that is not a role.
