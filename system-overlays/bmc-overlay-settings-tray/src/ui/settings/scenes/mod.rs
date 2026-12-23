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

//! Settings › Scenes: the scenes in cycling order, each to edit or to switch on or off,
//! and a reorder mode that moves them.

pub mod editor;
#[cfg(test)]
mod tests;

use bmc_forge_ui::list::PADDING;
use bmc_forge_ui::pager::{self, PagerArrow};
use bmc_forge_ui::pill_button::Emphasis;
use bmc_forge_ui::shape::{RADIUS_LARGE, RADIUS_SMALL, Radii, pill};
use bmc_forge_ui::spacing::{BLOCK_GAP, GAP_SMALL, ROW_GAP};
use bmc_forge_ui::state::Toggle;
use bmc_forge_ui::tile_body::TileBody;
use bmc_forge_ui::{Availability, Pager, PillButton, Switch, TypeRole};
use bmc_intl::{Intl, format_message};
use bmc_render::ui::{
    CrossAlign, FontWeight, Justify, Node, PropsData, SvgId, TextStyle, canvas, col, props, row,
    text, touchable,
};
use bmc_system_overlay::{InstalledWidget, ListedScene};

use super::SettingsScreen;
use crate::scenes::{
    self, MOVE_DOWN_KEY, MOVE_TO_BOTTOM_KEY, MOVE_TO_TOP_KEY, MOVE_UP_KEY, NEW_SCENE_KEY,
    PAGE_DOWN_KEY, PAGE_SIZE, PAGE_UP_KEY, REORDER_KEY,
};
use crate::ui::parts::{gap, line};

/// Five single-line rows fill a page, with room for a second line in any of them.
const ROW_HEIGHT: f32 = 60.0;
const NUMBER_WIDTH: f32 = 40.0;
/// The switch's touch area: the row's right end, well wider than the switch.
const SWITCH_ZONE: f32 = 112.0;
/// Between the row's touch area and the switch's, where a tap does nothing,
/// so one meant for the switch never opens the editor.
const DEAD_GAP: f32 = 24.0;
const CONTROLS_WIDTH: f32 = 200.0;
const CHIP_HEIGHT: f32 = 28.0;
const CHIP_PADDING: f32 = 12.0;

/// What the compositor said about the scenes, and how the list shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneData {
    /// `None` until the first list arrives.
    pub scenes: Option<Vec<ListedScene>>,
    /// `None` until the first list arrives.
    pub installed: Option<Vec<InstalledWidget>>,
    /// How many more widgets the Deck can run; `None` until bmc says.
    pub widget_room: Option<usize>,
    pub list: SceneListView,
    /// The editor, while it is open over the list.
    pub editor: Option<editor::SceneEditorView>,
}

/// The scene list's own state: the page, reorder mode, and the switches in flight or refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneListView {
    /// The page shown, counted from 0.
    pub page: usize,
    /// The scene just edited, standing out for a few seconds.
    pub highlighted: Option<String>,
    /// `Some` while reordering.
    pub reorder: Option<Reorder>,
    pub switching: Vec<PendingSwitch>,
    /// The switches that did not turn, while their rows say so.
    pub refused: Vec<RefusedSwitch>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reorder {
    /// The scene the move buttons move.
    pub selected: Option<String>,
}

/// A switch turned here that bmc has not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSwitch {
    pub id: String,
    /// The state it was turned to.
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedSwitch {
    pub id: String,
    pub refusal: Refusal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A preview is open or the widgets are reloading, so a tap a moment later may turn it.
    Busy,
    /// It did not turn to `enabled`, for a reason bmc did not name.
    Failed { enabled: bool },
    /// The Deck runs as many widgets as it can.
    CapacityFull,
}

/// Whether `scene`'s switch shows on: as it was turned here, or as bmc listed it.
#[must_use]
pub fn shows_on(switching: &[PendingSwitch], scene: &ListedScene) -> bool {
    switching
        .iter()
        .find(|switch| switch.id == scene.id)
        .map_or(scene.enabled, |switch| switch.enabled)
}

/// The page holding the scene on screen, or the first.
#[must_use]
pub fn current_page(scenes: &[ListedScene]) -> usize {
    scenes
        .iter()
        .position(|scene| scene.current)
        .map_or(0, scenes::page_of)
}

/// The line under Scenes in the category column: how many scenes take turns on screen.
pub(super) fn summary(screen: &SettingsScreen<'_>) -> Option<String> {
    let scenes = screen.scenes.scenes.as_deref()?;
    let on = scenes
        .iter()
        .filter(|scene| shows_on(&screen.scenes.list.switching, scene))
        .count();
    let count = scenes.len();
    Some(if on == count {
        format_message!(
            screen.intl,
            default_message: "{count, plural, one {{count} scene in rotation} other {All {count} in rotation}}",
            description: "Settings, under Scenes in the category list when every scene takes its turn on screen; count is how many scenes the Deck has",
            values: { count: whole(count) },
        )
    } else {
        format_message!(
            screen.intl,
            default_message: "{count, plural, other {{on} of {count} in rotation}}",
            description: "Settings, under Scenes in the category list: how many of the Deck's scenes take their turn on screen; on and count are whole numbers",
            values: { on: whole(on), count: whole(count) },
        )
    })
}

/// A button beside the title: New scene, and Reorder, which reads Done while reordering.
pub(super) struct HeaderAction {
    label: String,
    icon: Option<SvgId>,
    emphasis: Emphasis,
    key: &'static str,
}

impl HeaderAction {
    pub(super) fn button<'a>(&'a self, screen: &SettingsScreen<'_>) -> PillButton<'a> {
        PillButton {
            icon: self.icon,
            ..pill_button(screen, &self.label, self.key, self.emphasis)
        }
    }
}

pub(super) fn pill_button<'a>(
    screen: &SettingsScreen<'_>,
    label: &'a str,
    key: &'a str,
    emphasis: Emphasis,
) -> PillButton<'a> {
    PillButton {
        emphasis,
        ripple: screen.ripple(key),
        ..PillButton::new(label, key)
    }
}

/// New scene, then Reorder for two scenes or more; Done alone while reordering.
pub(super) fn header_actions(screen: &SettingsScreen<'_>) -> Vec<HeaderAction> {
    let Some(scenes) = screen.scenes.scenes.as_deref() else {
        return Vec::new();
    };
    if screen.scenes.list.reorder.is_some() {
        let done = format_message!(
            screen.intl,
            default_message: "Done",
            description: "Settings › Scenes, the button beside the title that leaves reorder mode",
        );
        return vec![HeaderAction {
            label: done,
            icon: None,
            emphasis: Emphasis::Filled,
            key: REORDER_KEY,
        }];
    }
    let new_scene = format_message!(
        screen.intl,
        default_message: "New scene",
        description: "Settings › Scenes, the button beside the title that opens the editor on a new scene",
    );
    let mut actions = vec![HeaderAction {
        label: new_scene,
        icon: screen.icons.add,
        emphasis: Emphasis::Tonal,
        key: NEW_SCENE_KEY,
    }];
    if scenes.len() >= 2 {
        actions.push(HeaderAction {
            label: format_message!(
                screen.intl,
                default_message: "Reorder",
                description: "Settings › Scenes, the button beside the title that lets the scenes be moved in the order they take turns on screen",
            ),
            icon: None,
            emphasis: Emphasis::Tonal,
            key: REORDER_KEY,
        });
    }
    actions
}

/// One scene's row as this frame draws it.
struct SceneRow<'a> {
    scene: &'a ListedScene,
    index: usize,
    title: String,
    /// A second line: why its switch did not turn.
    note: Option<String>,
    on: bool,
    /// Selected while reordering, or the scene just edited.
    tinted: bool,
    row_key: String,
    switch_key: String,
}

pub(super) fn page(screen: &SettingsScreen<'_>, width: f32) -> Node {
    let Some(scenes) = screen.scenes.scenes.as_deref() else {
        return col(props!(width: width), []);
    };
    let view = &screen.scenes.list;
    let pages = scenes::page_count(scenes.len());
    let page = view.page.min(pages - 1);
    let rows: Vec<SceneRow<'_>> = scenes
        .iter()
        .enumerate()
        .skip(page * PAGE_SIZE)
        .take(PAGE_SIZE)
        .map(|(index, scene)| scene_row(screen, scene, index))
        .collect();
    let pager = pager_view(screen, page, pages);
    let list_width = match pager {
        Some(_) => width - BLOCK_GAP - pager::WIDTH,
        None => width,
    };
    let list = match &view.reorder {
        Some(_) => {
            let rows_width = list_width - BLOCK_GAP - CONTROLS_WIDTH;
            row(
                props!(width: list_width),
                [
                    rows_view(screen, &rows, rows_width, true),
                    gap(BLOCK_GAP),
                    move_controls(screen, scenes),
                ],
            )
        }
        None => rows_view(screen, &rows, list_width, false),
    };
    match pager {
        Some(pager) => row(props!(width: width), [list, gap(BLOCK_GAP), pager]),
        None => list,
    }
}

fn pager_view(screen: &SettingsScreen<'_>, page: usize, pages: usize) -> Option<Node> {
    let label = format_message!(
        screen.intl,
        default_message: "{page}/{count}",
        description: "Settings › Scenes, between the scene list's up and down arrows: the page shown and how many there are, such as 2/3; page and count are whole numbers",
        values: { page: (page + 1).to_string(), count: pages.to_string() },
    );
    Pager {
        page,
        count: pages,
        label: &label,
        up: PagerArrow {
            icon: screen.icons.chevron_up,
            ripple: screen.ripple(PAGE_UP_KEY),
            key: PAGE_UP_KEY,
        },
        down: PagerArrow {
            icon: screen.icons.chevron_down,
            ripple: screen.ripple(PAGE_DOWN_KEY),
            key: PAGE_DOWN_KEY,
        },
        height: full_page_height(),
    }
    .view(screen.theme)
}

fn scene_row<'a>(
    screen: &SettingsScreen<'_>,
    scene: &'a ListedScene,
    index: usize,
) -> SceneRow<'a> {
    let intl = screen.intl;
    let view = &screen.scenes.list;
    let on = shows_on(&view.switching, scene);
    let refused = view.refused.iter().find(|refused| refused.id == scene.id);
    let note = refused.map(|refused| refusal_note(intl, refused.refusal));
    SceneRow {
        scene,
        index,
        title: scene_label(intl, &widget_names(scene)),
        note,
        on,
        tinted: view
            .reorder
            .as_ref()
            .and_then(|reorder| reorder.selected.as_deref())
            .or(view.highlighted.as_deref())
            == Some(scene.id.as_str()),
        row_key: scenes::row_key(&scene.id),
        switch_key: scenes::switch_key(&scene.id),
    }
}

/// The names of the scene's widgets whose packages are installed.
pub(super) fn widget_names(scene: &ListedScene) -> Vec<String> {
    scene
        .widgets
        .iter()
        .filter(|widget| !widget.name.is_empty())
        .map(|widget| widget.name.clone())
        .collect()
}

/// The scene's widgets by name: up to three, or the first two and how many more.
pub(super) fn scene_label(intl: &Intl, widgets: &[String]) -> String {
    match widgets {
        [] => format_message!(
            intl,
            default_message: "Empty scene",
            description: "Settings › Scenes, the title of a scene row whose scene holds no widget the Deck knows",
        ),
        [only] => only.clone(),
        [first, second] => format_message!(
            intl,
            default_message: "{first}, {second}",
            description: "Settings › Scenes, the title of a scene row: the names of its two widgets",
            values: { first: first.as_str(), second: second.as_str() },
        ),
        [first, second, third] => format_message!(
            intl,
            default_message: "{first}, {second}, {third}",
            description: "Settings › Scenes, the title of a scene row: the names of its three widgets",
            values: { first: first.as_str(), second: second.as_str(), third: third.as_str() },
        ),
        [first, second, rest @ ..] => format_message!(
            intl,
            default_message: "{first}, {second} {more, plural, other {+{more} more}}",
            description: "Settings › Scenes, the title of a scene row with four widgets or more: the names of the first two, then how many more it holds; more is a whole number",
            values: { first: first.as_str(), second: second.as_str(), more: whole(rest.len()) },
        ),
    }
}

/// Why a switch did not turn, in its row for a few seconds.
pub(super) fn refusal_note(intl: &Intl, refusal: Refusal) -> String {
    match refusal {
        Refusal::Busy => format_message!(
            intl,
            default_message: "Deck is busy, try again",
            description: "Settings › Scenes, in a scene's row for a few seconds after its switch could not turn because a scene is open in preview or widgets are being installed; a tap a moment later may work",
        ),
        Refusal::Failed { enabled: true } => format_message!(
            intl,
            default_message: "Couldn't turn on",
            description: "Settings › Scenes, in a scene's row for a few seconds after the Deck failed to switch the scene on",
        ),
        Refusal::Failed { enabled: false } => format_message!(
            intl,
            default_message: "Couldn't turn off",
            description: "Settings › Scenes, in a scene's row for a few seconds after the Deck failed to switch the scene off",
        ),
        Refusal::CapacityFull => format_message!(
            intl,
            default_message: "Too many widgets running",
            description: "Settings › Scenes, in a scene's row for a few seconds after switching it on was refused because the Deck already runs as many widgets as it can",
        ),
    }
}

/// A full page of rows, which the pager and the move buttons centre themselves on.
#[expect(clippy::cast_precision_loss, reason = "a page holds a handful of rows")]
fn full_page_height() -> f32 {
    PAGE_SIZE as f32 * ROW_HEIGHT + (PAGE_SIZE - 1) as f32 * ROW_GAP
}

fn rows_view(
    screen: &SettingsScreen<'_>,
    rows: &[SceneRow<'_>],
    width: f32,
    reordering: bool,
) -> Node {
    let last = rows.len().saturating_sub(1);
    col(
        props!(width: width, gap: ROW_GAP),
        rows.iter().enumerate().map(|(place, scene_row)| {
            let radii = Radii {
                top: if place == 0 {
                    RADIUS_LARGE
                } else {
                    RADIUS_SMALL
                },
                bottom: if place == last {
                    RADIUS_LARGE
                } else {
                    RADIUS_SMALL
                },
            };
            row_view(screen, scene_row, width, radii, reordering)
        }),
    )
}

/// A row's own touch area opens the editor, or selects the scene while reordering;
/// the switch has its own at the right end, a dead gap apart.
fn row_view(
    screen: &SettingsScreen<'_>,
    scene_row: &SceneRow<'_>,
    width: f32,
    radii: Radii,
    reordering: bool,
) -> Node {
    let theme = screen.theme;
    let scheme = &theme.scheme;
    let fill = if scene_row.tinted {
        theme.accent.selection_tint(scheme)
    } else {
        scheme.surface_container_low
    };
    let body = TileBody {
        width,
        height: ROW_HEIGHT,
        radii,
        fill: Some(fill),
        ripple: screen.ripple(&scene_row.row_key),
        ring: None,
    }
    .draws(theme);
    let trailing = if reordering {
        PADDING
    } else {
        DEAD_GAP + SWITCH_ZONE
    };
    let mut children = vec![
        canvas(over_the_whole(), body),
        touchable(
            &scene_row.row_key,
            props!(inset_top: 0.0, inset_bottom: 0.0, inset_left: 0.0, width: width - trailing),
            [],
        ),
    ];
    if !reordering {
        children.push(touchable(
            &scene_row.switch_key,
            props!(inset_top: 0.0, inset_bottom: 0.0, inset_right: 0.0, width: SWITCH_ZONE),
            [],
        ));
    }
    children.extend([
        gap(PADDING),
        number(screen, scene_row),
        words(screen, scene_row),
    ]);
    // Beside the words rather than in them, so a second line never moves it off the row's middle.
    if scene_row.scene.current {
        children.extend([gap(GAP_SMALL), now_chip(screen)]);
    }
    if reordering {
        children.push(gap(PADDING));
    } else {
        children.extend([
            gap(DEAD_GAP),
            col(
                props!(width: SWITCH_ZONE, cross_align: CrossAlign::Center),
                [Switch {
                    state: Toggle::from(scene_row.on),
                    availability: Availability::Enabled,
                    key: &scene_row.switch_key,
                }
                .view(theme)],
            ),
        ]);
    }
    row(
        props!(width: width, height: ROW_HEIGHT, cross_align: CrossAlign::Center),
        children,
    )
}

/// The scene's place in the order the scenes take turns, counted from 1.
fn number(screen: &SettingsScreen<'_>, scene_row: &SceneRow<'_>) -> Node {
    col(
        props!(width: NUMBER_WIDTH),
        [line(
            TypeRole::LABEL.style(screen.theme.scheme.on_surface_variant),
            (scene_row.index + 1).to_string(),
        )],
    )
}

/// The widgets' names, and under them why a switch did not turn.
fn words(screen: &SettingsScreen<'_>, scene_row: &SceneRow<'_>) -> Node {
    let scheme = &screen.theme.scheme;
    // A switched-off scene keeps its row but steps back.
    let ink = if scene_row.on {
        scheme.on_surface
    } else {
        Availability::Disabled.paint(scheme, scheme.on_surface)
    };
    let title = line(TypeRole::BODY.style(ink), scene_row.title.clone());
    let note = scene_row
        .note
        .as_ref()
        .map(|words| refused_line(screen, words.clone()));
    col(
        props!(flex: 1, justify_content: Justify::Center),
        std::iter::once(title).chain(note),
    )
}

/// "Now", filled in the accent, beside the scene on screen.
fn now_chip(screen: &SettingsScreen<'_>) -> Node {
    let accent = &screen.theme.accent;
    let label = format_message!(
        screen.intl,
        default_message: "Now",
        description: "Settings › Scenes, a small label beside the scene on screen at the moment",
    );
    row(
        props!(
            height: CHIP_HEIGHT,
            background: accent.primary_container,
            border_radius: pill(CHIP_HEIGHT),
            cross_align: CrossAlign::Center,
        ),
        [
            gap(CHIP_PADDING),
            text(
                label,
                TypeRole {
                    weight: FontWeight::BOLD,
                    ..TypeRole::CAPTION
                }
                .style(accent.on_primary_container),
            ),
            gap(CHIP_PADDING),
        ],
    )
}

/// To top, Up, Down and To bottom for the selected scene, each off where it cannot go.
fn move_controls(screen: &SettingsScreen<'_>, scenes: &[ListedScene]) -> Node {
    let intl = screen.intl;
    let icons = &screen.icons;
    let selected = screen
        .scenes
        .list
        .reorder
        .as_ref()
        .and_then(|reorder| reorder.selected.as_deref())
        .and_then(|id| scenes.iter().position(|scene| scene.id == id));
    let can_rise = selected.is_some_and(|index| index > 0);
    let can_sink = selected.is_some_and(|index| index + 1 < scenes.len());
    let moves = [
        (
            format_message!(
                intl,
                default_message: "To top",
                description: "Settings › Scenes in reorder mode, the button that moves the selected scene first in the order",
            ),
            icons.move_to_top,
            MOVE_TO_TOP_KEY,
            can_rise,
        ),
        (
            format_message!(
                intl,
                default_message: "Up",
                description: "Settings › Scenes in reorder mode, the button that moves the selected scene one place earlier in the order",
            ),
            icons.move_up,
            MOVE_UP_KEY,
            can_rise,
        ),
        (
            format_message!(
                intl,
                default_message: "Down",
                description: "Settings › Scenes in reorder mode, the button that moves the selected scene one place later in the order",
            ),
            icons.move_down,
            MOVE_DOWN_KEY,
            can_sink,
        ),
        (
            format_message!(
                intl,
                default_message: "To bottom",
                description: "Settings › Scenes in reorder mode, the button that moves the selected scene last in the order",
            ),
            icons.move_to_bottom,
            MOVE_TO_BOTTOM_KEY,
            can_sink,
        ),
    ];
    col(
        props!(
            width: CONTROLS_WIDTH,
            height: full_page_height(),
            gap: BLOCK_GAP,
            cross_align: CrossAlign::End,
            justify_content: Justify::Center,
        ),
        moves.iter().map(|(label, icon, key, can_move)| {
            PillButton {
                icon: *icon,
                availability: if *can_move {
                    Availability::Enabled
                } else {
                    Availability::Disabled
                },
                ripple: screen.ripple(key),
                ..PillButton::new(label, key)
            }
            .view(screen.theme)
        }),
    )
}

/// Why a tap did not do what it asked, for a few seconds.
fn refused_line(screen: &SettingsScreen<'_>, words: String) -> Node {
    line(refused_style(screen), words)
}

fn refused_style(screen: &SettingsScreen<'_>) -> TextStyle {
    let mut style = TypeRole::CAPTION.style(screen.theme.scheme.on_surface);
    style.weight = FontWeight::BOLD;
    style
}

/// A count as a message takes it.
pub(super) fn whole(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

pub(super) fn over_the_whole() -> PropsData {
    props!(inset_top: 0.0, inset_right: 0.0, inset_bottom: 0.0, inset_left: 0.0)
}
