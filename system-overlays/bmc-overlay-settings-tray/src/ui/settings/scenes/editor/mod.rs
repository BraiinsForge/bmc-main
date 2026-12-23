// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! Settings › Scenes › a scene's editor: the Deck's screen drawn large, with its widgets on the
//! slot grid and the arrows that move one, a picker of the installed widgets, and the controls
//! of a tapped one.

use std::time::Duration;

use bmc_forge_ui::pager::{Pager, PagerArrow};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::shape::{RADIUS_LARGE, RADIUS_SMALL, Radii, pill};
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, ROW_GAP, SCREEN_MARGIN};
use bmc_forge_ui::tile_body::TileBody;
use bmc_forge_ui::{Availability, IconButton, PillButton, Scheme, TypeRole};
use bmc_intl::{Intl, format_message, runs};
use bmc_render::ui::{
    CrossAlign, Draw, Easing, FontWeight, Justify, LoopMode, Node, Span, SvgId, canvas, col, props,
    row, touchable,
};
use bmc_system_overlay::{InstalledWidget, ListedScene, ListedWidget, SlotGrid, WidgetSize};

use super::super::SettingsScreen;
use super::{over_the_whole, pill_button, refused_style, scene_label, whole, widget_names};
pub use crate::scenes::editor::grid::Cell;
use crate::scenes::editor::grid::{Direction, Layout, Spot, Step};
use crate::scenes::editor::{
    CLOSE_KEY, DELETE_CANCEL_KEY, DELETE_CONFIRM_KEY, DELETE_KEY, PICKER_CANCEL_KEY,
    PICKER_COLUMNS, PICKER_DOWN_KEY, PICKER_PAGE_SIZE, PICKER_ROWS, PICKER_UP_KEY, REMOVE_KEY,
    SAVE_KEY, STAGE_KEY, at_capacity, block_key, cell_key, move_key, pick_key, picker_pages,
    resize_key,
};
use crate::ui::parts::{gap, line};

/// Inside the drawn screen's edge, and between its slots.
const SLOT_GAP: f32 = 8.0;
const PLUS_SIZE: f32 = 40.0;
/// Room for a name and a line under it.
const TILE_HEIGHT: f32 = 88.0;
const BLOCK_OUTLINE: f32 = 2.0;
const BLINK_OUTLINE: f32 = 3.0;
/// How much of the error colour a blinking widget's fill shows over the surface, at rest and at its peak.
const BLINK_FILL: f32 = 0.25;
const BLINK_PEAK: f32 = 0.5;
/// Half a blink: brightening, or fading back.
const BLINK_SWING: Duration = Duration::from_millis(200);
const ARROW_SIZE: f32 = 52.0;
const ARROW_ICON: f32 = 26.0;
const ARROW_RING: f32 = 2.0;
/// How much of the accent an arrow that moves the widget shows, as its fill and its ring.
const ARROW_FILL: f32 = 0.22;
const ARROW_RING_STRENGTH: f32 = 0.55;
/// Between the drawn screen and the arrows beside it.
const STAGE_GAP: f32 = 40.0;
/// Between ✕ and the title, as in the alarm editor.
const TITLE_GAP: f32 = 20.0;
/// Between Delete scene and Add or Save, as in the alarm editor.
const ACTION_GAP: f32 = 12.0;

/// The editor as this frame draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneEditorView {
    /// `None` for a new scene, which Add makes.
    pub scene: Option<String>,
    /// The scene's revision the draft started from; a save names it.
    pub revision: u32,
    /// The grid the draft is laid out on.
    pub grid: SlotGrid,
    /// The draft: the scene's widgets as Add or Save would leave them.
    pub widgets: Vec<ListedWidget>,
    /// How many of the scene's widgets run already; `None` while it is switched off,
    /// which runs none of the draft's.
    pub running: Option<usize>,
    /// The free slot the open picker fills.
    pub picker: Option<Cell>,
    pub picker_page: usize,
    /// The tapped widget, whose controls take the bar.
    pub selected: Option<String>,
    /// Asking whether to delete the scene.
    pub confirm_delete: bool,
    /// Add or Save is out to bmc.
    pub saving: bool,
    pub refusal: Option<EditorRefusal>,
    /// The widgets a refused move or resize ran into, blinking.
    pub blinking: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorRefusal {
    CapacityFull,
    /// A preview is open or the widgets are reloading, so the same change may pass a moment later.
    Busy,
    /// A widget of the draft is no longer installed, or does not draw at its size.
    Unavailable,
    /// The draft's widgets do not fit the grid, which the editor should never let happen.
    Invalid,
    Failed,
    /// The scene was changed elsewhere since the draft began, which now shows it as it is.
    Conflict,
}

/// The editor's scene as bmc listed it, if it has one yet.
#[must_use]
fn listed<'a>(scenes: &'a [ListedScene], editor: &SceneEditorView) -> Option<&'a ListedScene> {
    let id = editor.scene.as_deref()?;
    scenes.iter().find(|scene| scene.id == id)
}

/// The whole page: the bar, then the screen or the picker.
pub(in crate::ui::settings) fn page(screen: &SettingsScreen<'_>, editor: &SceneEditorView) -> Node {
    let scenes = screen.scenes.scenes.as_deref().unwrap_or_default();
    let widgets = editor.widgets.as_slice();
    let inner_width = screen.width - 2.0 * SCREEN_MARGIN;
    let selected = editor
        .selected
        .as_deref()
        .and_then(|id| widgets.iter().find(|widget| widget.id == id));
    let full = at_capacity(editor, screen.scenes.widget_room);
    let (bar, body) = if let Some(cell) = editor.picker {
        (
            picker_bar(screen, editor, inner_width),
            picker(screen, editor, cell, widgets, inner_width),
        )
    } else {
        let bar = match selected {
            Some(widget) => widget_bar(screen, editor, scenes, widget, inner_width),
            None => top_bar(screen, editor, scenes, inner_width),
        };
        let stage = Stage {
            editor,
            widgets,
            selected,
            full,
        };
        let height =
            screen.height - 2.0 * SCREEN_MARGIN - bmc_forge_ui::header_bar::HEIGHT - BLOCK_GAP;
        (bar, stage.view(screen, inner_width, height))
    };
    col(
        props!(
            width: screen.width,
            height: screen.height,
            padding: SCREEN_MARGIN,
            gap: BLOCK_GAP,
            background: screen.theme.scheme.surface,
        ),
        [bar, body],
    )
}

fn title(screen: &SettingsScreen<'_>, words: String) -> Node {
    line(TypeRole::TITLE.style(screen.theme.scheme.on_surface), words)
}

/// The room between a bar's words and its buttons, where a refusal shows for a while.
fn spacer(screen: &SettingsScreen<'_>, editor: &SceneEditorView) -> Node {
    let refusal = editor.refusal.map(|refusal| {
        col(
            props!(flex: 1),
            [Node::Paragraph {
                props: props!(),
                base_style: refused_style(screen),
                spans: vec![Span::plain(refusal_words(screen.intl, refusal))],
            }],
        )
    });
    row(
        props!(flex: 1, cross_align: CrossAlign::Center),
        [gap(BLOCK_GAP)]
            .into_iter()
            .chain(refusal)
            .chain([gap(BLOCK_GAP)]),
    )
}

fn bar(width: f32, parts: impl IntoIterator<Item = Node>) -> Node {
    row(
        props!(width: width, height: bmc_forge_ui::header_bar::HEIGHT, cross_align: CrossAlign::Center),
        parts,
    )
}

/// ✕ and the scene's title, then Delete scene and Add or Save;
/// the question in their place while deleting.
fn top_bar(
    screen: &SettingsScreen<'_>,
    editor: &SceneEditorView,
    scenes: &[ListedScene],
    width: f32,
) -> Node {
    if editor.confirm_delete {
        return delete_question(screen, listed(scenes, editor), width);
    }
    let mut parts = leading(screen, editor, scenes);
    parts.push(spacer(screen, editor));
    let delete = format_message!(
        screen.intl,
        default_message: "Delete scene",
        description: "Scene editor, the bar of the scene: the button that asks whether to delete the scene",
    );
    parts.extend([
        PillButton {
            icon: screen.icons.delete,
            ..pill_button(screen, &delete, DELETE_KEY, Emphasis::Tonal)
        }
        .view(screen.theme),
        gap(ACTION_GAP),
        save_button(screen, editor),
    ]);
    bar(width, parts)
}

/// ✕, which leaves without saving, and the title: the start of every bar but the picker's.
fn leading(
    screen: &SettingsScreen<'_>,
    editor: &SceneEditorView,
    scenes: &[ListedScene],
) -> Vec<Node> {
    vec![
        icon_button(screen, screen.icons.close, CLOSE_KEY),
        gap(TITLE_GAP),
        title(screen, editor_title(screen.intl, editor, scenes)),
    ]
}

fn icon_button(screen: &SettingsScreen<'_>, icon: Option<SvgId>, key: &str) -> Node {
    IconButton {
        icon,
        availability: Availability::Enabled,
        ripple: screen.ripple(key),
        key,
    }
    .view(screen.theme)
}

/// Add on a new scene, Save on one that exists: sends the draft, reading Adding… or Saving… meanwhile.
fn save_button(screen: &SettingsScreen<'_>, editor: &SceneEditorView) -> Node {
    let intl = screen.intl;
    let (label, pending) = if editor.scene.is_some() {
        (
            format_message!(
                intl,
                default_message: "Save",
                description: "Scene editor, the button that saves the changes to the scene",
            ),
            format_message!(
                intl,
                default_message: "Saving…",
                description: "Scene editor, the Save button while the Deck saves the scene",
            ),
        )
    } else {
        (
            format_message!(
                intl,
                default_message: "Add",
                description: "Scene editor on a new scene, the button that adds the scene, with no widget in it too",
            ),
            format_message!(
                intl,
                default_message: "Adding…",
                description: "Scene editor on a new scene, the Add button while the Deck adds the scene",
            ),
        )
    };
    PillButton {
        emphasis: Emphasis::Filled,
        pending: editor.saving.then_some(pending.as_str()),
        ripple: screen.ripple(SAVE_KEY),
        ..PillButton::new(&label, SAVE_KEY)
    }
    .view(screen.theme)
}

/// "New scene", or the scene's place in the list.
fn editor_title(intl: &Intl, editor: &SceneEditorView, scenes: &[ListedScene]) -> String {
    let place = editor
        .scene
        .as_deref()
        .and_then(|id| scenes.iter().position(|scene| scene.id == id));
    if let Some(index) = place {
        format_message!(
            intl,
            default_message: "Scene {number}",
            description: "Scene editor, the title of an existing scene: its place in the scene list, counted from 1; number is a whole number",
            values: { number: whole(index + 1) },
        )
    } else {
        format_message!(
            intl,
            default_message: "New scene",
            description: "Scene editor, the title while making a new scene",
        )
    }
}

/// Whether to delete the scene, named by its widgets, with Delete before Cancel.
fn delete_question(screen: &SettingsScreen<'_>, scene: Option<&ListedScene>, width: f32) -> Node {
    let intl = screen.intl;
    let theme = screen.theme;
    let names = scene.map(widget_names).unwrap_or_default();
    let question = if names.is_empty() {
        format_message!(
            intl,
            default_message: "Delete this empty scene?",
            description: "Scene editor, the question beside Delete and Cancel after Delete scene was tapped on a scene with no installed widget",
        )
    } else {
        let widgets = scene_label(intl, &names);
        format_message!(
            intl,
            default_message: "Delete the scene with {widgets}?",
            description: "Scene editor, the question beside Delete and Cancel after Delete scene was tapped; widgets names the scene's widgets as the scene list does, such as \"Clock, Weather +2 more\"",
            values: { widgets: widgets.as_str() },
        )
    };
    let delete = format_message!(
        intl,
        default_message: "Delete",
        description: "Scene editor, asked whether to delete the scene: the button that deletes it and its widgets",
    );
    let cancel = format_message!(
        intl,
        default_message: "Cancel",
        description: "Scene editor, asked whether to delete the scene: the button that keeps it",
    );
    bar(
        width,
        [
            col(
                props!(flex: 1),
                [line(
                    TypeRole::BODY.style(theme.scheme.on_surface),
                    question,
                )],
            ),
            gap(BLOCK_GAP),
            PillButton {
                icon: screen.icons.delete,
                ..pill_button(screen, &delete, DELETE_CONFIRM_KEY, Emphasis::Tonal)
            }
            .view(theme),
            gap(GAP_SMALL),
            pill_button(screen, &cancel, DELETE_CANCEL_KEY, Emphasis::Filled).view(theme),
        ],
    )
}

/// A size's name with its slots across and down, the slots in a `<dim>` stretch.
fn size_words(intl: &Intl, size: WidgetSize) -> String {
    match size {
        WidgetSize::Small => format_message!(
            intl,
            default_message: "Small <dim>1×1</dim>",
            description: "Scene editor, a widget size: one slot across and one down, an eighth of the screen; <dim> marks the slots across and down, drawn lighter, and may move",
            values: { dim: bmc_intl::bold },
        ),
        WidgetSize::Medium => format_message!(
            intl,
            default_message: "Medium <dim>2×1</dim>",
            description: "Scene editor, a widget size: two slots across and one down, a quarter of the screen; <dim> marks the slots across and down, drawn lighter, and may move",
            values: { dim: bmc_intl::bold },
        ),
        WidgetSize::Large => format_message!(
            intl,
            default_message: "Large <dim>2×2</dim>",
            description: "Scene editor, a widget size: two slots across and two down, half the screen; <dim> marks the slots across and down, drawn lighter, and may move",
            values: { dim: bmc_intl::bold },
        ),
        WidgetSize::Full => format_message!(
            intl,
            default_message: "Full screen",
            description: "Scene editor, a widget size: the whole screen",
        ),
    }
}

/// A size's name without its slots, which a picker tile has no room for.
fn size_name(intl: &Intl, size: WidgetSize) -> String {
    let name: String = runs(&size_words(intl, size))
        .into_iter()
        .filter(|run| !run.bold)
        .map(|run| run.text)
        .collect();
    name.trim().to_owned()
}

/// A placed widget's size, under its name in the drawing.
fn placed_size(intl: &Intl, size: WidgetSize) -> String {
    match size {
        WidgetSize::Small => format_message!(
            intl,
            default_message: "Small · 1×1",
            description: "Scene editor, under a placed widget's name in the drawing of the screen: its size, one slot across and one down",
        ),
        WidgetSize::Medium => format_message!(
            intl,
            default_message: "Medium · 2×1",
            description: "Scene editor, under a placed widget's name in the drawing of the screen: its size, two slots across and one down",
        ),
        WidgetSize::Large => format_message!(
            intl,
            default_message: "Large · 2×2",
            description: "Scene editor, under a placed widget's name in the drawing of the screen: its size, two slots across and two down",
        ),
        WidgetSize::Full => format_message!(
            intl,
            default_message: "Full screen",
            description: "Scene editor, under the name of a full-screen scene's widget in the drawing of the screen: its size",
        ),
    }
}

/// A placed widget's name, or that its package is gone.
fn display_name(intl: &Intl, widget: &ListedWidget) -> String {
    if widget.name.is_empty() {
        format_message!(
            intl,
            default_message: "Not installed",
            description: "Scene editor, the name shown for a placed widget whose package is no longer on the Deck",
        )
    } else {
        widget.name.clone()
    }
}

/// The Deck's screen with its widgets and free slots, and the arrows beside it.
struct Stage<'a> {
    editor: &'a SceneEditorView,
    widgets: &'a [ListedWidget],
    /// The tapped widget, which quiets the free slots and wakes the arrows.
    selected: Option<&'a ListedWidget>,
    /// The Deck runs as many widgets as it can, so the free slots take none.
    full: bool,
}

impl Stage<'_> {
    /// The drawing as large as `width` and `height` leave it at its own 8:3, the arrows beside it.
    fn view(&self, screen: &SettingsScreen<'_>, width: f32, height: f32) -> Node {
        let beside = 3.0 * ARROW_SIZE + STAGE_GAP;
        let canvas_height = height.min((width - beside) * 3.0 / 8.0);
        col(
            props!(width: width, height: height, cross_align: CrossAlign::Center),
            [row(
                props!(cross_align: CrossAlign::Center),
                [
                    self.grid(screen, canvas_height * 8.0 / 3.0, canvas_height),
                    gap(STAGE_GAP),
                    self.arrows(screen),
                ],
            )],
        )
    }

    fn layout(&self) -> Layout<'_> {
        Layout {
            grid: self.editor.grid,
            widgets: self.widgets,
        }
    }

    /// The drawn screen: a widget's block for each placed one, a + on each free slot.
    fn grid(&self, screen: &SettingsScreen<'_>, canvas_width: f32, canvas_height: f32) -> Node {
        let layout = self.layout();
        let SlotGrid { columns, rows } = layout.grid;
        let slot_width = (canvas_width - SLOT_GAP * f32::from(columns + 1)) / f32::from(columns);
        let slot_height = (canvas_height - SLOT_GAP * f32::from(rows + 1)) / f32::from(rows);
        let frame = |spot: Spot| {
            let (span_columns, span_rows) = layout.span(spot);
            (
                slot_origin(spot.col, slot_width),
                slot_origin(spot.row, slot_height),
                slot_extent(span_columns, slot_width),
                slot_extent(span_rows, slot_height),
            )
        };
        let mut layers = Vec::new();
        // Under the widgets' and slots' own keys, so it answers only a tap between them.
        let mut keys = vec![touchable(STAGE_KEY, over_the_whole(), [])];
        for widget in self.widgets {
            let (x, y, width, height) = frame(Spot::of(widget));
            layers.push(block(screen, self.editor, widget, (x, y, width, height)));
            keys.push(touchable(
                &block_key(&widget.id),
                props!(inset_left: x, inset_top: y, width: width, height: height),
                [],
            ));
        }
        let scheme = &screen.theme.scheme;
        let quiet = self.full || self.selected.is_some();
        let plus = if quiet {
            scheme.outline_variant
        } else {
            scheme.on_surface_variant
        };
        for cell in layout.free_cells() {
            let (x, y, width, height) = frame(Spot {
                size: WidgetSize::Small,
                row: cell.row,
                col: cell.col,
            });
            let key = cell_key(cell.row, cell.col);
            let mut draws = TileBody {
                width,
                height,
                radii: Radii::new(RADIUS_SMALL),
                fill: Some(scheme.surface_container),
                ripple: screen.ripple(&key),
                ring: None,
            }
            .draws(screen.theme);
            draws.push(
                Draw::svg_id(
                    (width - PLUS_SIZE) / 2.0,
                    (height - PLUS_SIZE) / 2.0,
                    PLUS_SIZE,
                    PLUS_SIZE,
                    screen.icons.add,
                    plus,
                )
                .with_anti_alias(),
            );
            keys.push(touchable(
                &key,
                props!(inset_left: x, inset_top: y, width: width, height: height),
                draws,
            ));
        }
        layers.extend(keys);
        col(
            props!(
                width: canvas_width,
                height: canvas_height,
                background: scheme.surface_container_low,
                border_radius: RADIUS_LARGE,
                border_width: 2.0,
                border_color: scheme.outline_variant,
            ),
            layers,
        )
    }

    /// Four round arrows in a cross, which move the tapped widget a slot at a time.
    /// One that fills the screen has nowhere to go, so they stay inert.
    fn arrows(&self, screen: &SettingsScreen<'_>) -> Node {
        let icons = &screen.icons;
        let arrow = |direction: Direction| {
            let icon = match direction {
                Direction::Up => icons.move_up,
                Direction::Left => icons.move_left,
                Direction::Right => icons.move_right,
                Direction::Down => icons.move_down,
            };
            let state = self
                .selected
                .filter(|widget| widget.size != WidgetSize::Full)
                .map(|widget| matches!(self.layout().move_step(widget, direction), Step::To(_)));
            arrow_button(screen, icon, move_key(direction), state)
        };
        let empty = || gap(ARROW_SIZE);
        col(
            props!(),
            [
                row(props!(), [empty(), arrow(Direction::Up), empty()]),
                row(
                    props!(),
                    [arrow(Direction::Left), empty(), arrow(Direction::Right)],
                ),
                row(props!(), [empty(), arrow(Direction::Down), empty()]),
            ],
        )
    }
}

/// One of the move arrows. `state`: `None` with no widget to move, which leaves it inert;
/// else whether the move has room.
fn arrow_button(
    screen: &SettingsScreen<'_>,
    icon: Option<SvgId>,
    key: &str,
    state: Option<bool>,
) -> Node {
    let scheme = &screen.theme.scheme;
    let accent = &screen.theme.accent;
    let (fill, glyph, ring) = if state == Some(true) {
        (
            scheme.faded(accent.primary_container, ARROW_FILL),
            accent.primary,
            scheme.faded(accent.primary, ARROW_RING_STRENGTH),
        )
    } else {
        (
            scheme.surface_container_low,
            scheme.surface_container_highest,
            scheme.surface_container,
        )
    };
    let mut draws = TileBody {
        width: ARROW_SIZE,
        height: ARROW_SIZE,
        radii: Radii::new(pill(ARROW_SIZE)),
        fill: None,
        ripple: screen.ripple(key).filter(|_| state.is_some()),
        ring: None,
    }
    .draws(screen.theme);
    let offset = (ARROW_SIZE - ARROW_ICON) / 2.0;
    draws.push(Draw::svg_id(offset, offset, ARROW_ICON, ARROW_ICON, icon, glyph).with_anti_alias());
    let face = if state.is_some() {
        touchable(key, over_the_whole(), draws)
    } else {
        canvas(over_the_whole(), draws)
    };
    col(
        props!(
            width: ARROW_SIZE,
            height: ARROW_SIZE,
            background: fill,
            border_radius: pill(ARROW_SIZE),
            border_width: if state == Some(true) { ARROW_RING } else { 1.0 },
            border_color: ring,
        ),
        [face],
    )
}

fn refusal_words(intl: &Intl, refusal: EditorRefusal) -> String {
    match refusal {
        EditorRefusal::CapacityFull => format_message!(
            intl,
            default_message: "The Deck runs as many widgets as it can. Remove one from another scene first.",
            description: "Scene editor, in the bar for a few seconds after a widget could not be added because the Deck already runs as many widgets as it can",
        ),
        EditorRefusal::Busy => format_message!(
            intl,
            default_message: "The Deck is busy right now. Try again in a moment.",
            description: "Scene editor, in the bar for a few seconds after a change was refused because a scene is open in preview or widgets are being installed",
        ),
        EditorRefusal::Unavailable => format_message!(
            intl,
            default_message: "A widget here is no longer installed or can't be this size. Change it and try again.",
            description: "Scene editor, in the bar for a few seconds after a save was refused because one of the scene's widgets was uninstalled meanwhile or does not draw at the size chosen",
        ),
        EditorRefusal::Invalid => format_message!(
            intl,
            default_message: "These widgets don't fit the screen this way. Move one and try again.",
            description: "Scene editor, in the bar for a few seconds after a save was refused because a widget reaches past the screen or onto another one",
        ),
        EditorRefusal::Failed => format_message!(
            intl,
            default_message: "Couldn't save the change. Try again.",
            description: "Scene editor, in the bar for a few seconds after the Deck failed to save a change to the scene",
        ),
        EditorRefusal::Conflict => format_message!(
            intl,
            default_message: "This scene was changed elsewhere, so it now shows as it is. Make your change again.",
            description: "Scene editor, in the bar for a few seconds after a save was refused because the scene was changed elsewhere, for example in the web app, while it was being edited; the editor then shows the scene as saved, without the change just made",
        ),
    }
}

/// Where slot `index` starts, from the drawn screen's edge.
fn slot_origin(index: u8, slot: f32) -> f32 {
    SLOT_GAP + f32::from(index) * (slot + SLOT_GAP)
}

fn slot_extent(count: u8, slot: f32) -> f32 {
    f32::from(count) * slot + f32::from(count.saturating_sub(1)) * SLOT_GAP
}

/// A placed widget: its name and size on a raised tone in a neutral outline,
/// filled in the accent while it is tapped, and blinking red while it is in the way.
fn block(
    screen: &SettingsScreen<'_>,
    editor: &SceneEditorView,
    widget: &ListedWidget,
    (x, y, width, height): (f32, f32, f32, f32),
) -> Node {
    let scheme = &screen.theme.scheme;
    let accent = &screen.theme.accent;
    let selected = editor.selected.as_deref() == Some(widget.id.as_str());
    let blinking = editor.blinking.contains(&widget.id);
    let (fill, ink, quiet, outline, outline_width) = if blinking {
        (
            scheme.faded(scheme.error, BLINK_FILL),
            scheme.on_surface,
            scheme.on_surface,
            scheme.error,
            BLINK_OUTLINE,
        )
    } else if selected {
        (
            accent.primary_container,
            accent.on_primary_container,
            accent.on_primary_container,
            accent.primary_container,
            0.0,
        )
    } else {
        (
            scheme.surface_container_highest,
            scheme.on_surface,
            scheme.on_surface_variant,
            scheme.outline_variant,
            BLOCK_OUTLINE,
        )
    };
    let flash = blinking.then(|| blink(screen, width, height));
    col(
        props!(
            inset_left: x,
            inset_top: y,
            width: width,
            height: height,
            padding: BLOCK_GAP,
            gap: ROW_GAP,
            background: fill,
            border_radius: RADIUS_SMALL,
            border_width: outline_width,
            border_color: outline,
            cross_align: CrossAlign::Center,
            justify_content: Justify::Center,
        ),
        flash.into_iter().chain([
            line(
                TypeRole::LABEL.style(ink),
                display_name(screen.intl, widget),
            ),
            line(
                TypeRole::CAPTION.style(quiet),
                placed_size(screen.intl, widget.size),
            ),
        ]),
    )
}

/// The red that pulses inside a widget in the way's outline: brighter and back twice while it blinks.
fn blink(screen: &SettingsScreen<'_>, width: f32, height: f32) -> Node {
    let scheme = &screen.theme.scheme;
    let swing = u32::try_from(BLINK_SWING.as_millis()).unwrap_or(u32::MAX);
    let draws = TileBody {
        width: width - 2.0 * BLINK_OUTLINE,
        height: height - 2.0 * BLINK_OUTLINE,
        radii: Radii::new(RADIUS_SMALL - BLINK_OUTLINE),
        fill: Some(scheme.faded(scheme.error, BLINK_FILL)),
        ripple: None,
        ring: None,
    }
    .draws(screen.theme)
    .into_iter()
    .map(|draw| {
        draw.animate_color(
            scheme.faded(scheme.error, BLINK_FILL),
            scheme.faded(scheme.error, BLINK_PEAK),
            swing,
            Easing::EaseInOut,
            LoopMode::PingPong,
        )
    });
    canvas(
        props!(
            inset_top: BLINK_OUTLINE,
            inset_right: BLINK_OUTLINE,
            inset_bottom: BLINK_OUTLINE,
            inset_left: BLINK_OUTLINE,
        ),
        draws,
    )
}

/// The bar while a widget is tapped: ✕ and the title, the sizes it supports,
/// then Delete widget in Delete scene's place and Add or Save.
fn widget_bar(
    screen: &SettingsScreen<'_>,
    editor: &SceneEditorView,
    scenes: &[ListedScene],
    widget: &ListedWidget,
    width: f32,
) -> Node {
    let intl = screen.intl;
    let theme = screen.theme;
    let widgets = editor.widgets.as_slice();
    let installed = screen.scenes.installed.as_deref().unwrap_or_default();
    let supported: &[WidgetSize] = installed
        .iter()
        .find(|candidate| candidate.id == widget.widget_type)
        .map_or(&[], |candidate| &candidate.sizes);
    let remove = format_message!(
        intl,
        default_message: "Delete widget",
        description: "Scene editor, the bar of a tapped widget: the button that takes the widget out of the scene",
    );
    let mut parts = leading(screen, editor, scenes);
    let sizes: Vec<WidgetSize> = WidgetSize::ALL
        .into_iter()
        .filter(|size| supported.contains(size))
        .collect();
    if !sizes.is_empty() {
        parts.push(gap(BLOCK_GAP));
    }
    for size in sizes {
        let fits = size == widget.size
            || matches!(
                Layout {
                    grid: editor.grid,
                    widgets
                }
                .resize(widget, size),
                Step::To(_)
            );
        parts.extend([
            size_pill(screen, size, size == widget.size, fits),
            gap(GAP_SMALL),
        ]);
    }
    parts.push(spacer(screen, editor));
    parts.extend([
        PillButton {
            icon: screen.icons.delete,
            ..pill_button(screen, &remove, REMOVE_KEY, Emphasis::Tonal)
        }
        .view(theme),
        gap(ACTION_GAP),
        save_button(screen, editor),
    ]);
    bar(width, parts)
}

/// A size to resize to: filled while chosen, dim where it has no room, which a tap still tries.
fn size_pill(screen: &SettingsScreen<'_>, size: WidgetSize, chosen: bool, fits: bool) -> Node {
    let scheme = &screen.theme.scheme;
    let accent = &screen.theme.accent;
    let (fill, ink, dim) = if chosen {
        (
            accent.primary_container,
            accent.on_primary_container,
            Scheme::faded_over(accent.primary_container, accent.on_primary_container, 0.7),
        )
    } else if fits {
        (
            scheme.surface_container_highest,
            scheme.on_surface,
            scheme.on_surface_variant,
        )
    } else {
        (
            scheme.surface_container,
            scheme.outline,
            scheme.outline_variant,
        )
    };
    let key = resize_key(size);
    let spans = runs(&size_words(screen.intl, size))
        .into_iter()
        .map(|run| Span {
            weight: run.bold.then_some(FontWeight::REGULAR),
            color: run.bold.then_some(dim),
            ..Span::plain(run.text)
        })
        .collect();
    let height = bmc_forge_ui::pill_button::HEIGHT;
    row(
        props!(
            height: height,
            background: fill,
            border_radius: pill(height),
            cross_align: CrossAlign::Center,
        ),
        [
            gap(BLOCK_GAP),
            Node::Paragraph {
                props: props!(),
                base_style: TypeRole::LABEL.style(ink),
                spans,
            },
            gap(BLOCK_GAP),
            touchable(key, over_the_whole(), []),
        ],
    )
}

/// The installed widgets, a page at a time, each greyed where it fits nowhere covering `cell`.
fn picker(
    screen: &SettingsScreen<'_>,
    editor: &SceneEditorView,
    cell: Cell,
    widgets: &[ListedWidget],
    width: f32,
) -> Node {
    let intl = screen.intl;
    let theme = screen.theme;
    let installed = screen.scenes.installed.as_deref().unwrap_or_default();
    let layout = Layout {
        grid: editor.grid,
        widgets,
    };
    let choices = layout.choices(installed, cell);
    let pages = picker_pages(choices.len());
    let page = editor.picker_page.min(pages - 1);
    let page_label = format_message!(
        intl,
        default_message: "{page}/{count}",
        description: "Scene editor, the widget picker: between its up and down arrows, the page shown and how many there are, such as 2/3; page and count are whole numbers",
        values: { page: (page + 1).to_string(), count: pages.to_string() },
    );
    let pager = Pager {
        page,
        count: pages,
        label: &page_label,
        up: PagerArrow {
            icon: screen.icons.chevron_up,
            ripple: screen.ripple(PICKER_UP_KEY),
            key: PICKER_UP_KEY,
        },
        down: PagerArrow {
            icon: screen.icons.chevron_down,
            ripple: screen.ripple(PICKER_DOWN_KEY),
            key: PICKER_DOWN_KEY,
        },
        height: picker_rows_height(),
    }
    .view(theme);
    let tiles_width = match pager {
        Some(_) => width - bmc_forge_ui::pager::WIDTH - 2.0 * BLOCK_GAP,
        None => width,
    };
    #[expect(clippy::cast_precision_loss, reason = "a row holds a handful of tiles")]
    let tile_width =
        (tiles_width - BLOCK_GAP * (PICKER_COLUMNS - 1) as f32) / PICKER_COLUMNS as f32;
    let shown: Vec<_> = choices
        .into_iter()
        .skip(page * PICKER_PAGE_SIZE)
        .take(PICKER_PAGE_SIZE)
        .collect();
    let tiles = shown.chunks(PICKER_COLUMNS).map(|chunk| {
        row(
            props!(gap: BLOCK_GAP),
            chunk
                .iter()
                .map(|&(widget, spot)| tile(screen, widget, spot.is_some(), tile_width)),
        )
    });
    let grid = col(props!(width: tiles_width, gap: BLOCK_GAP), tiles);
    match pager {
        Some(pager) => row(props!(width: width), [grid, gap(2.0 * BLOCK_GAP), pager]),
        None => grid,
    }
}

/// The picker's title and Cancel, in place of the editor's bar.
fn picker_bar(screen: &SettingsScreen<'_>, editor: &SceneEditorView, width: f32) -> Node {
    let intl = screen.intl;
    let cancel = format_message!(
        intl,
        default_message: "Cancel",
        description: "Scene editor, the widget picker: the button that closes it without placing a widget",
    );
    let heading = format_message!(
        intl,
        default_message: "Choose a widget",
        description: "Scene editor, the title over the installed widgets, one of which goes in the free space tapped",
    );
    bar(
        width,
        [
            title(screen, heading),
            spacer(screen, editor),
            pill_button(screen, &cancel, PICKER_CANCEL_KEY, Emphasis::Tonal).view(screen.theme),
        ],
    )
}

#[expect(clippy::cast_precision_loss, reason = "a page holds a handful of rows")]
fn picker_rows_height() -> f32 {
    let rows = PICKER_ROWS;
    rows as f32 * TILE_HEIGHT + (rows - 1) as f32 * BLOCK_GAP
}

/// The sizes `widget` comes in, smallest first.
fn sizes_line(intl: &Intl, widget: &InstalledWidget) -> String {
    let sizes: Vec<String> = WidgetSize::ALL
        .into_iter()
        .filter(|size| widget.sizes.contains(size))
        .map(|size| size_name(intl, size))
        .collect();
    sizes.join(" · ")
}

/// One widget to pick, greyed and inert where it does not fit.
fn tile(screen: &SettingsScreen<'_>, widget: &InstalledWidget, fits: bool, width: f32) -> Node {
    let theme = screen.theme;
    let scheme = &theme.scheme;
    let key = pick_key(&widget.id);
    let (fill, name, note) = if fits {
        (
            scheme.surface_container,
            scheme.on_surface,
            scheme.on_surface_variant,
        )
    } else {
        (
            scheme.surface_container_low,
            scheme.outline,
            scheme.outline_variant,
        )
    };
    let body = TileBody {
        width,
        height: TILE_HEIGHT,
        radii: Radii::new(RADIUS_SMALL),
        fill: Some(fill),
        ripple: screen.ripple(&key).filter(|_| fits),
        ring: None,
    }
    .draws(theme);
    let hit = fits.then(|| touchable(&key, over_the_whole(), []));
    col(
        props!(width: width, height: TILE_HEIGHT, padding: BLOCK_GAP, gap: ROW_GAP, justify_content: Justify::Center),
        [canvas(over_the_whole(), body)]
            .into_iter()
            .chain(hit)
            .chain([
                line(TypeRole::BODY.style(name), widget.name.clone()),
                line(
                    TypeRole::CAPTION.style(note),
                    sizes_line(screen.intl, widget),
                ),
            ]),
    )
}
