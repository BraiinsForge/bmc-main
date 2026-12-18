# home-assistant-tile

The Home Assistant Tile widget: one entity as a card, with the controls its size has room for, after the frontend's tile
card. It talks to Home Assistant through the [`home-assistant`](../lib/home-assistant/README.md) library.

## Layout

| Module           | What it is                                                                                                  |
| ---------------- | ----------------------------------------------------------------------------------------------------------- |
| `fixtures`       | Sizes, settings and contexts to stage a tile at, shared by the gallery scenes and the tests.                |
| `interaction`    | What lasts between frames: requests Home Assistant has yet to confirm, the card's tap and hold, the notice. |
| `present`        | One module per group of domains, each a tile built from the entity; `Group` maps the library's `Domain`s.   |
| `present::level` | What the groups with − and + around a bar share: the steps, the percentages, the value shown.               |
| `view`           | The card and the blocks, drawn from plain values, with no Home Assistant types.                             |
| `lib.rs` glue    | Follows the entity, sends requests, settles them on answers and reports. It names no domain.                |

## Words

- **Domain** is Home Assistant's: `light`, `scene`. The library's `Domain` enum lists the ones it knows.
- **Group** is the Tile's: domains that share a tile, such as `momentary` for button, input_button, scene and script,
  `switch` for the entities that are on or off, or `reading` for sensor and binary_sensor.
- **Card action** is what a tap or a hold on the card fires, under the tap and hold settings.
- **Slot** is where a value the user asked for is shown until Home Assistant confirms it, such as a brightness.

## A group's tile

Each group module splits its tile into up to three types:

- `Kind`, the domains it covers, and what never changes for one: its services, its copy, its icon and colour. A group of
  one domain has none;
- `State`, what Home Assistant reports of an entity now, read with `State::read` from the entity, and the kind in a
  group that has one; a group that shows a number at the entity's display precision says so in `Group::reads_precision`,
  and its `State::read` takes the `Precision` the glue looks up, as a group that shows temperatures does the
  `TemperatureUnit` with `Group::reads_temperature_unit`;
- `Tile`, its `Presenter` for one frame, built with `Tile::new` from the state and the `Context`, and the kind where a
  block calls a service and the state does not tell it.

A group whose domains differ in what they read and do, as the thermostats do, keeps a `State` and a `Tile` per domain in
a submodule each, such as `present/thermostat/water_heater/`. Its `Kind` picks the submodule in `Kind::tile`, and the
rows they share sit in the group module.

A `Tile` gets a `Context`: what is pending, the gesture, the name, any notice, the `Reach`, the room and the end of a
range the user selected. It builds its blocks with `enabled: context.can_act()`, its card action with
`present::card_action`, which is `CardAction::Unset` with neither a tap nor a hold set, so the glue tells a touch on the
card "No action set", or `CardAction::None` where it has none, and its card with `present::card`. The card says
"Reconnecting…" or "Unavailable" in place of the state and drops its colour, so a tile handles neither itself.
`present::showing` decides whether a frame shows the tile at all: until the entity's first state arrives, the glue draws
the card `present::loading` makes with `Group::skeleton`, in the layout the group's tile takes, and any problem with
`present::problem` on the `Card::centred` layout. A time on the line, such as a button's last press, is a `Line::Since`,
which the host words in the device language and keeps current.

A group with blocks lays them out with `Card::with_rows`, or with `Card::reading_over_rows` where a fullscreen card
shows a reading large over them, as many rows as `Room::fit` finds the card has room for, each one control high: beside
the centred block on a wide card, under it on a tall one, and none on a narrow card one row high.

```rust
pub trait Presenter {
    fn view(&self, touches: &Touches) -> Node;
    fn touched(&self, touches: &Touches) -> Option<Outcome>;
    fn card_action(&self) -> CardAction;
    /// The LED strip's colour after a change made on the tile; none leaves it dark.
    fn led(&self) -> Option<Color> {
        None
    }
}
```

A touch either asks Home Assistant for something, `Outcome::Request`, or changes only what the tile shows,
`Outcome::Select`: the end of a range − and + move, which the glue keeps in its state and hands back in the `Context`
until another entity is followed.

A request comes from `Request::flip`, `number`, `range`, `choice` or `no_value`, which also say when it ends: on Home
Assistant's next report for an on or off, on the call's answer and a report since it went out for a number, a range or a
choice, and on the answer for the rest.

## Adding a domain

1. Library: `domain/<name>.rs` with its `ATTRIBUTES`, readers and service builders, named after the service. Test the
   readers on an entity built with `Entity::tracked(state, attributes, ATTRIBUTES)`.
2. Library: a `Domain` variant, with its arms in `Domain::of` and `Domain::attributes`.
3. Tile: a `Kind` in the group it joins, or a new `present/<group>.rs` with `State` and `Tile`, split into
   `present/<group>/mod.rs` and `tests.rs` once its tests outgrow the file, a `Kind` once it covers two domains, its
   slots as `Slot` consts and its icons from `assets/mdi/`. In a group with a submodule per domain, it is a new
   submodule and the new `Kind`'s arms.
4. Tile: its arm in `Group::of`, and for a new group a `Group` variant and its arms in `Group::icon`,
   `Group::reads_precision`, `Group::reads_temperature_unit`, `Group::skeleton` and `Group::tile`. The compiler points
   at each.
5. Gallery: `gallery/home_assistant_tile_<group>.scene.rs` on the shared `fixtures`, its
   `home-assistant-tile-<group>.capture.toml`, and one more scene in `EXPECTED_SCENE_COUNT` in
   `scripts/check_gallery_lints.py`; a domain with a submodule of its own gets a scene of its own, named after it.
6. `just validate`, then `just wasm::scenes home-assistant-tile` for the shots.

The tests and the gallery build entities and call IDs with the library's `testing` feature.
