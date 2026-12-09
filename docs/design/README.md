# Forge design language

How Braiins Forge products look and behave. They work the way people know from their phones, built on Material 3, and
they look like Forge: our type, our colour, one set of icons.

This guide shows the language in pictures. Exact values, rules and the reasons behind them are in the
[definition](forge-design-language.md), which is the source when the two differ.

## Colour

![The colour roles on the library's controls, each labelled with its name and value](colour-roles.svg)

Near-black screens, neutral greys and warm white text, with one accent: **Delicate White**, a warm off-white like aged
paper, with warm black on it. The accent marks what is on and what is selected. A lit control is clearly lighter than an
off one, and a word always says the state too, so nobody depends on seeing colour. Text on the accent reaches WCAG's
AAA. The accent is not one of the brand manual's oranges: the lighter ones are too weak under white text, and the darker
ones read as red, an error. A dark fill of any hue sits too close to the off grey, so the accent is light.
[Colour in the definition](forge-design-language.md#colour)

## Type

![The type scale, tabular figures, weight as selection, and the two centring rules](type.svg)

Everything is set in **Braiins Deck Sans**; its numerals, with the dotted zero, are the Deck's signature. Eight sizes,
none under 18 px, because the Deck is read from a metre away in the dark.
[Typography in the definition](forge-design-language.md#typography)

## Icons

![The icon set with its names in code, the sizes it is drawn at, and an icon pair on an on and an off tile](icons.svg)

One monochrome set, from Material Design Icons. A toggle's icon is filled when on and outline when off.
[Icons in the definition](forge-design-language.md#icons)

## Shape

![The radii at actual size, the QR card's nested corner at 4× zoom, and the square, bordered and slanted styles not used](shape.svg)

Rounded corners from a few radii: 20 px for tiles, 6 px where list rows meet, 28 px for a dialog, and full pills for
buttons and switches. Where one shape wraps another, both curves share a centre, as the QR card's brackets and eyes do.
The Forge brand manual's square corners, thin borders and slants are not used on screens.
[Shape in the definition](forge-design-language.md#shape)

## Voice

![The wording patterns on their controls: the state, a wait, a failure, a reason, a hold, a summary line and a question](voice.svg)

Plain words in sentence case. A control says its state in one word, says when it waits and when it failed, and a
question names the one action it asks about. The voice as a whole and the imagery are still to be defined.
[Tone of voice in the definition](forge-design-language.md#tone-of-voice-and-imagery)

## Spacing and elevation

![Elevation as tonal steps with a dialog over a page, and the spacing scale measured on a layout](spacing.svg)

Surfaces rise by tone, never by shadow, and a dialog lifts itself off the page by darkening it. Space keeps things
apart: 24 px from the edge, 16 between blocks, 8 inside them and 4 between list rows; there are no separator lines.
[Spacing and elevation in the definition](forge-design-language.md#spacing-and-elevation)

### Gaps are our separators

Never a line between rows, groups or panes: space and tone tell them apart.

![KDE Plasma System Settings: a rule under every sidebar row, a band behind every section header, a border around every pane](examples/kde-system-settings.png)

*Too many lines: KDE Plasma's System Settings, where the separators are louder than the settings.*

![GNOME Settings in Ubuntu 24.04: groups as cards apart, rows split by hairlines only inside a card](examples/gnome-settings.png)

*Better: GNOME's Settings groups by space and cards, keeping its hairlines to the rows inside a card and a few in the
sidebar. We drop those too.*

<sub>Screenshots, cropped:
[KDE System Settings 5.24](https://commons.wikimedia.org/wiki/File:KDE_Plasma_5.24_audio_settings_screenshot.png) by
VulcanSphere, and
[GNOME Settings in Ubuntu 24.04.1](https://commons.wikimedia.org/wiki/File:Ubuntu_24.04.1_LTS_GNOME_Settings_Sound_-_English.png)
by Connection confirmed, both from Wikimedia Commons under the GNU GPL 2.0 or later.</sub>

## States and motion

![A tile pressed, pending, disabled, holding off and on, and let go early; and a timeline of every motion](states.svg)

A press never changes how a control's state looks: it adds a ripple from the finger. A hold adds a ring around the icon
and counts down in words. A disabled tile shakes and says why. Nothing moves on its own.
[States and motion in the definition](forge-design-language.md#states-and-motion)

## Components

![Every component of the library in all its states, captured from the gallery at the Deck's size](components.png)

Every component of the library in all its states, as the device draws them: tiles, switches, sliders, buttons, list
rows, categories, the header bar, the pager, the QR card, dialogs, the time wheel and the day chips. The sheet is
captured from the gallery, so it shows the code rather than a drawing of it; it is refreshed whenever a component's look
changes. [Components in the definition](forge-design-language.md#components)
