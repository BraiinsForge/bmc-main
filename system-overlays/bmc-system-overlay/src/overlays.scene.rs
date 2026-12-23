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

//! Gallery previews for the system overlays.
//!
//! This file is *not* compiled by `bmc-system-overlay`;
//! it is discovered by the gallery build script and compiled
//! into the `bmc-gallery` scenes dylib, whose Cargo manifest
//! provides the `bmc_overlay_*` crates used below
//! (the same arrangement as `bmc-render/src/keyboard.scene.rs`).

use std::cell::RefCell;
use std::net::Ipv4Addr;
use std::thread::LocalKey;
use std::time::{Duration, Instant};

use bmc_gallery::prelude::*;

use bmc_overlay_alarm::{AlarmRenderState, AlarmView, RingMotion, render_alarm};
use bmc_overlay_device_info::fixtures;
use bmc_overlay_device_info::wifi_list::WifiList;
use bmc_overlay_device_info::{
    BrowserSetup, DeviceInfoRenderState, DeviceInfoView, FailedJoin, FlowKind, JoinFailure,
    LanguageSwitch, Link, ManualScreen, ManualWifi, SetupFinish, SetupMode, SetupSkip, SetupWays,
    TextEntry, TextFrame, Typing, Uplinks, WifiTap, render_device_info, render_text_entry,
};
use bmc_overlay_offline::{Connectivity, OfflineView, Status, decide, render_offline};
use bmc_overlay_settings_tray::ui::settings::clock::HourFormat;
use bmc_overlay_settings_tray::ui::{
    Action, BRIGHTNESS_UP_KEY, Hold, Phase, Status as TrayStatus, TrayLayout,
};
use bmc_overlay_settings_tray::{
    NightModeView, SettingsTrayRenderState, SettingsTrayView, render_settings_tray,
};
use bmc_overlay_upgrade::{Surface, SurfaceTier, UpgradeRenderState, UpgradeView, render_upgrade};
use bmc_platform::{HardwareProfile, Product};
use bmc_system_overlay::{
    AccessPoint, AlarmNextRing, Days, DeclineReason, DisplayShape, DownloadProgress, FrameKind,
    Language, Layering, ListedAlarm, NextFrame, OverlayFrame, OverlayViewport, RestartDeclined,
    RingKind, SettingsCaps, UpgradeKind, UpgradePhase, Weekday, WifiConnectDeclineReason,
    WifiConnectDeclined, WifiNetworkId, WifiSecurity,
};

scene_meta! { title: "Overlays" }

/// Deck display dimensions;
/// the fullscreen overlays render at this size.
const DISPLAY_W: u32 = 1_280;
const DISPLAY_H: u32 = 480;

/// One tray page: the surface the compositor would configure,
/// the capabilities it would advertise, and the sample data shown.
#[derive(Clone, Copy)]
struct TrayStage {
    viewport: OverlayViewport,
    caps: SettingsCaps,
    hostname: &'static str,
    ip: &'static str,
    ssid: &'static str,
    brightness: u8,
    product: Product,
}

const BMC100_TRAY: TrayStage = TrayStage {
    viewport: OverlayViewport {
        width: 1_280,
        height: 480,
        shape: DisplayShape::Rectangular,
    },
    caps: SettingsCaps {
        brightness: true,
        sound: true,
        wifi_setup: true,
    },
    hostname: "braiins-deck",
    ip: "192.168.1.42",
    ssid: "Braiins-WiFi",
    brightness: 70,
    product: Product::Bmc100,
};

const BMM101_TRAY: TrayStage = TrayStage {
    viewport: OverlayViewport {
        width: 480,
        height: 320,
        shape: DisplayShape::Rectangular,
    },
    caps: SettingsCaps {
        brightness: true,
        sound: false,
        wifi_setup: false,
    },
    hostname: "braiins-mini",
    ip: "10.0.0.42",
    ssid: "Workshop-WiFi",
    brightness: 55,
    product: Product::Bmm101,
};

const BFM100_TRAY: TrayStage = TrayStage {
    viewport: OverlayViewport {
        width: 480,
        height: 480,
        shape: DisplayShape::Round,
    },
    caps: SettingsCaps {
        brightness: true,
        sound: false,
        wifi_setup: true,
    },
    hostname: "braiins-frame",
    ip: "10.0.0.7",
    ssid: "Studio-WiFi",
    brightness: 60,
    product: Product::Bfm100,
};

/// A night-mode boundary as bmc sends it: on a 12-hour clock, in the gallery's language.
fn night_boundary(hour: u32, minute: u32) -> String {
    let time = chrono::NaiveTime::from_hms_opt(hour, minute, 0)
        .unwrap_or_else(|| panic!("BUG: {hour}:{minute:02} is no time of day"));
    intl().time(
        time,
        bmc_shared_time::time::TimeSystem::Hour12,
        bmc_intl::TimePrecision::Minute,
    )
}

/// The tray at rest on one stage: connected,
/// night mode scheduled, nothing held.
fn tray_view(stage: TrayStage, caps: SettingsCaps) -> SettingsTrayView {
    let mut view = SettingsTrayView {
        brightness: stage.brightness,
        hostname: Some(stage.hostname.to_owned()),
        ip: Some(stage.ip.to_owned()),
        wifi_signal: Some(-52),
        ssid: Some(stage.ssid.to_owned()),
        volume: 40,
        night_mode: Some(NightModeView {
            active: false,
            until: Some(night_boundary(22, 0)),
        }),
        ..SettingsTrayView::resting()
    };
    let board = HardwareProfile::for_product(stage.product).capabilities();
    view.cable.parks_setup_ap = board.cable_parks_setup_ap();
    view.offers_alarms = board.alarm_supported;
    view.with_caps(Some(caps))
}

/// Worst-case view: every control group visible at once
/// (volume, brightness, night mode, restart, the WiFi hold)
/// on the given stage.
fn all_groups_view(base: SettingsTrayView) -> SettingsTrayView {
    let mut view = base;
    view.show_volume = true;
    view.wifi_button = true;
    view.show_restart = true;
    view.night_mode = Some(NightModeView {
        active: true,
        until: Some(night_boundary(6, 30)),
    });
    view.status = None;
    view
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn offline_cell(view: OfflineView, flat: bool) -> CustomRenderFn {
    Box::new(move |r, _interaction, w, h, _delta| {
        draw_backdrop(r, w, h, flat);
        let intl = intl();
        render_offline(r, (w as u32, h as u32), view, &intl);
        // Still: `render_offline` is given no clock to move against.
        false
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn device_info_cell(
    view: DeviceInfoView,
    state_key: &'static LocalKey<RefCell<DeviceInfoStage>>,
    flat: bool,
    board: Board,
    flow_kind: FlowKind,
) -> CustomInputRenderFn {
    Box::new(move |r, interaction, w, h, delta_ms| {
        draw_backdrop(r, w, h, flat);
        let intl = intl();
        let (touch_regions, animating) = state_key.with_borrow_mut(|stage| {
            for event in interaction.frame_events() {
                if let Some(touch) = overlay_touch(*event) {
                    stage.render.push_touch(touch);
                }
            }
            let mut view = view.clone();
            let mut opens_on = None;
            if let DeviceInfoView::ChooseWifi {
                page,
                ways,
                failure,
                ..
            } = &mut view
            {
                opens_on = Some(*page);
                *page = stage.wifi_page(*page);
                if let SetupWays::Both { shown, .. } = ways {
                    *shown = stage.wifi_way.unwrap_or(*shown);
                }
                if stage.dismissed {
                    *failure = None;
                }
            }
            let frame = stage.clock.next_frame(delta_ms);
            let drawn = render_device_info(
                r,
                (w as u32, h as u32),
                &mut stage.render,
                &view,
                &intl,
                board.name,
                board.miner,
                flow_kind,
                // As on the device: a set-up device
                // redoing its Wi-Fi offers no switch.
                match (flow_kind, language()) {
                    (FlowKind::FirstBoot, Some(current)) => LanguageSwitch::Shown {
                        current: Some(current),
                    },
                    (FlowKind::FirstBoot, None) | (FlowKind::WifiReconfiguration, _) => {
                        LanguageSwitch::Hidden
                    }
                },
                frame,
            );
            stage.picked = drawn.picked;
            let moved = match (drawn.wifi_tap, opens_on) {
                (Some(WifiTap::ShowPage(page)), Some(opens_on)) => {
                    stage.wifi_turn = Some(WifiTurn { opens_on, page });
                    true
                }
                (Some(WifiTap::ShowMode(shown)), _) => {
                    stage.wifi_way = Some(shown);
                    true
                }
                (Some(WifiTap::DismissFailure), _) => {
                    stage.dismissed = true;
                    true
                }
                _ => false,
            };
            let touch_regions = stage
                .render
                .touch_regions()
                .map(|(key, rect)| (key.to_owned(), rect))
                .collect();
            // A page turn and a picked language each show on the frame after the one that saw them,
            // and a ripple asks for every frame it moves in.
            let shows_next = moved || drawn.picked.is_some();
            (
                touch_regions,
                shows_next || drawn.outcome.next == NextFrame::Rebuild,
            )
        });
        CustomFrame {
            animating,
            touch_regions,
        }
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn keyboard_cell(
    typing: Typing,
    state_key: &'static LocalKey<RefCell<KeyboardStage>>,
    flat: bool,
) -> CustomInputRenderFn {
    Box::new(move |r, interaction, w, h, delta_ms| {
        draw_backdrop(r, w, h, flat);
        let intl = intl();
        let touch_regions = state_key.with_borrow_mut(|stage| {
            for event in interaction.frame_events() {
                if let Some(touch) = overlay_touch(*event) {
                    stage.render.push_touch(touch);
                }
            }
            let entry = stage
                .entry
                .get_or_insert_with(|| TextEntry::new(typing.clone(), ""));
            let overlay_frame = stage.clock.next_frame(delta_ms);
            let frame = render_text_entry(
                r,
                (w as u32, h as u32),
                &mut stage.render,
                entry,
                &intl,
                overlay_frame,
            );
            // Its confirm and cancel keys start the card over,
            // as they leave the keyboard on the device.
            if matches!(frame, TextFrame::Confirmed(_) | TextFrame::Cancelled) {
                stage.entry = None;
            }
            stage
                .render
                .touch_regions()
                .map(|(key, rect)| (key.to_owned(), rect))
                .collect()
        });
        CustomFrame {
            // The cursor blinks.
            animating: true,
            touch_regions,
        }
    })
}

/// A keyboard card's retained state.
struct KeyboardStage {
    render: DeviceInfoRenderState,
    entry: Option<TextEntry>,
    clock: FrameClock,
}

impl KeyboardStage {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            render: DeviceInfoRenderState::new(now),
            entry: None,
            clock: FrameClock(now),
        }
    }
}

thread_local! {
    static WIFI_SETUP_PASSWORD: RefCell<KeyboardStage> = RefCell::new(KeyboardStage::new());
    static WIFI_SETUP_MANUAL_NAME: RefCell<KeyboardStage> = RefCell::new(KeyboardStage::new());
}

/// A device-info stage's retained state.
struct DeviceInfoStage {
    render: DeviceInfoRenderState,
    picked: Option<Language>,
    wifi_turn: Option<WifiTurn>,
    /// Overrides the card's opening way once its switch is tapped.
    wifi_way: Option<SetupMode>,
    /// The card's dialog was closed.
    dismissed: bool,
    clock: FrameClock,
}

/// The time a card's frames are drawn at, advanced by the gallery's frame steps:
/// a recording sets them to its frame rate, however long a frame takes to encode.
struct FrameClock(Instant);

impl FrameClock {
    /// The frame `delta_ms` after the last one.
    fn next_frame(&mut self, delta_ms: u32) -> OverlayFrame {
        self.0 += Duration::from_millis(delta_ms.into());
        OverlayFrame {
            kind: FrameKind::Fresh,
            layering: Layering::Unlayered,
            now: self.0,
        }
    }
}

/// The page the pager turned a network list to, from the one its card opens on.
#[derive(Clone, Copy)]
struct WifiTurn {
    opens_on: usize,
    page: usize,
}

impl DeviceInfoStage {
    fn new(now: Instant) -> Self {
        Self {
            render: DeviceInfoRenderState::new(now),
            picked: None,
            wifi_turn: None,
            wifi_way: None,
            dismissed: false,
            clock: FrameClock(now),
        }
    }

    /// The page a card opening on `opens_on` shows: where the pager turned it,
    /// unless the `Page` knob has since moved the page it opens on.
    fn wifi_page(&self, opens_on: usize) -> usize {
        self.wifi_turn
            .filter(|turn| turn.opens_on == opens_on)
            .map_or(opens_on, |turn| turn.page)
    }
}

render_states!(
    DeviceInfoStage;
    DI_SETUP_START,
    DI_SETUP_START_CABLE,
    DI_SETUP_START_PENDING,
    WIFI_SETUP_LIST,
    WIFI_SETUP_ONE_PAGE,
    WIFI_SETUP_REFRESHING,
    WIFI_SETUP_EMPTY,
    WIFI_SETUP_BROWSER,
    WIFI_SETUP_CLIENT_JOINED,
    WIFI_SETUP_AP_PENDING,
    WIFI_SETUP_OVER_CABLE,
    WIFI_SETUP_CONNECTING,
    WIFI_SETUP_JOIN_FAILED,
    WIFI_SETUP_BUSY,
    WIFI_SETUP_GONE,
    WIFI_SETUP_NO_PASSWORD,
    WIFI_SETUP_ENDED,
    WIFI_SETUP_MANUAL,
    WIFI_SETUP_MANUAL_READY,
    WIFI_SETUP_MANUAL_OPEN,
    WIFI_SETUP_MANUAL_SECURITY,
    DI_TURNING_AP_OFF,
    DI_SETUP_CONNECTING,
    DI_SETUP_CONNECTING_CABLE,
    DI_SETUP_CONNECTED,
    DI_SETUP_CONNECT_INFO,
    DI_SETUP_CONNECT_INFO_PENDING,
    DI_SKIP_SETUP,
    DI_SKIP_SETUP_FINISHING,
    DI_SKIP_SETUP_FAILED,
    DI_SKIP_SETUP_READY,
    DI_SETUP_COMPLETED,
    DI_SETUP_ERROR,
    DI_SETUP_ERROR_DISMISSIBLE,
    DI_SETUP_FATAL_RESTARTING,
    DI_SETUP_FATAL,
    DI_SETUP_FATAL_DISMISSIBLE,
    DI_UPGRADE_SUCCESS,
    DI_CONNECTING,
    DI_CONNECTING_CABLE,
    DI_SUCCESS,
    DI_FAILED,
    DI_FAILED_CABLE,
);

thread_local! {
    static ALARM_LABEL_RENDER_STATE: RefCell<AlarmRenderState> =
        RefCell::new(AlarmRenderState::new(Instant::now()));
    static ALARM_NO_LABEL_RENDER_STATE: RefCell<AlarmRenderState> =
        RefCell::new(AlarmRenderState::new(Instant::now()));
    static ALARM_12H_RENDER_STATE: RefCell<AlarmRenderState> =
        RefCell::new(AlarmRenderState::new(Instant::now()));
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn alarm_cell(
    view: AlarmView,
    state_key: &'static LocalKey<RefCell<AlarmRenderState>>,
    flat: bool,
) -> CustomRenderFn {
    Box::new(move |r, _interaction, w, h, _delta| {
        draw_backdrop(r, w, h, flat);
        let intl = intl();
        state_key.with_borrow_mut(|state| {
            render_alarm(
                r,
                (w as u32, h as u32),
                state,
                &view,
                &intl,
                OverlayFrame::unlayered(FrameKind::Fresh),
            );
        });
        // The rings run off a clock of their own, so this never comes to rest.
        true
    })
}

render_states!(
    UpgradeRenderState;
    FIRMWARE_PREPARING,
    FIRMWARE_KNOWN_DOWNLOAD,
    FIRMWARE_UNKNOWN_DOWNLOAD,
    FIRMWARE_VERIFYING,
    FIRMWARE_PACKAGES_REALIZING,
    FIRMWARE_PACKAGES_VERIFYING,
    FIRMWARE_PACKAGES_BUILDING,
    FIRMWARE_PACKAGES_ACTIVATING,
    FIRMWARE_APPLYING,
    FIRMWARE_REBOOTING,
    FIRMWARE_FAILURE,
    PACKAGE_PREPARING,
    PACKAGE_KNOWN_DOWNLOAD,
    PACKAGE_UNKNOWN_DOWNLOAD,
    PACKAGE_VERIFYING,
    PACKAGE_BUILDING,
    PACKAGE_ACTIVATING,
    PACKAGE_SUCCESS,
    PACKAGE_FAILURE,
);

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn upgrade_cell(
    view: UpgradeView,
    state_key: &'static LocalKey<RefCell<UpgradeRenderState>>,
    flat: bool,
    tier: SurfaceTier,
) -> CustomRenderFn {
    Box::new(move |r, _interaction, w, h, _delta| {
        draw_backdrop(r, w, h, flat);
        let surface = Surface {
            width: w as u32,
            height: h as u32,
            tier,
        };
        let intl = intl();
        state_key.with_borrow_mut(|state| {
            let _ = render_upgrade(
                r,
                surface,
                state,
                &view,
                &intl,
                OverlayFrame::unlayered(FrameKind::Fresh),
            );
        });
        // Handed a clock of its own, so it can animate
        // — the running phases never settle.
        true
    })
}

/// What a whole section shares: its caption and the surface its cards stage at.
/// The phase is the only thing that varies card to card.
#[derive(Clone, Copy)]
struct Section {
    title: &'static str,
    size: (u32, u32),
    tier: SurfaceTier,
}

fn upgrade_stage(
    ctx: &mut SceneCtx,
    ui: &mut Ui,
    section: Section,
    phase: &str,
    view: UpgradeView,
    state: &'static LocalKey<RefCell<UpgradeRenderState>>,
    flat: bool,
) {
    ui.heading(section.title);
    ui.label(phase);
    ctx.custom_stage(
        ui,
        section.size,
        upgrade_cell(view, state, flat, section.tier),
    );
}

render_states!(
    SettingsTrayRenderState;
    TRAY_RESTING,
    TRAY_NIGHT_MODE_ACTIVE,
    TRAY_NIGHT_MODE_UNSCHEDULED,
    TRAY_VOLUME_LOW,
    TRAY_VOLUME_HIGH,
    TRAY_PRESSED,
    TRAY_RESTART_HOLDING,
    TRAY_RESTART_PENDING,
    TRAY_RESTART_DECLINED,
    TRAY_WIFI_FAILED,
    TRAY_ALL_GROUPS,
    TRAY_SETUP,
    TRAY_WEAK_SIGNAL,
    TRAY_NO_SIGNAL,
    TRAY_OFFLINE,
    TRAY_CABLE,
    TRAY_CABLE_SETUP,
    TRAY_SETTINGS_ALARMS,
    TRAY_SETTINGS_NETWORK,
    TRAY_SETTINGS_NETWORK_ASKING,
    TRAY_SETTINGS_NETWORK_STARTING,
    TRAY_SETTINGS_NETWORK_QUESTION_FAILED,
    TRAY_SETTINGS_NETWORK_FAILED,
    TRAY_SETTINGS_NETWORK_SETUP,
    TRAY_SETTINGS_SYSTEM,
    TRAY_SETTINGS_SYSTEM_ASKING,
    TRAY_SETTINGS_SYSTEM_CONFIRMED,
    TRAY_SETTINGS_SYSTEM_QUESTION_DECLINED,
    TRAY_SETTINGS_SYSTEM_RESTARTING,
    TRAY_SETTINGS_SYSTEM_DECLINED,
    TRAY_SETTINGS_SYSTEM_FAILED,
    TRAY_ALARMS_EMPTY,
    TRAY_ALARMS_THREE,
    TRAY_ALARMS_PAGE_1,
    TRAY_ALARMS_PAGE_2,
    TRAY_ALARMS_LOADING,
    TRAY_ALARMS_SWITCH_FAILED,
    TRAY_ALARMS_SWITCH_FAILED_12_HOUR,
    TRAY_ALARMS_12_HOUR,
    TRAY_ALARMS_SNOOZED,
    TRAY_ALARM_EDITOR_NEW,
    TRAY_ALARM_EDITOR_EXISTING,
    TRAY_ALARM_EDITOR_HOLDING,
    TRAY_ALARM_EDITOR_WHEEL_ROLL,
    TRAY_ALARM_EDITOR_12H,
    TRAY_ALARM_EDITOR_SAVING,
    TRAY_ALARM_EDITOR_FAILED,
    TRAY_ALARM_EDITOR_CONFIRM,
    TRAY_ALARM_EDITOR_DISCARD,
    TRAY_ALARM_EDITOR_OVERWRITE,
    TRAY_ALARM_EDITOR_SNOOZED,
    TRAY_SCENES_THREE,
    TRAY_SCENES_ONE_OFF,
    TRAY_SCENES_LAST_ON,
    TRAY_SCENES_REFUSED,
    TRAY_SCENES_LONG_LABEL,
    TRAY_SCENES_TWINS,
    TRAY_SCENES_SINGLE,
    TRAY_SCENES_ON_CURRENT,
    TRAY_SCENES_REORDER,
    TRAY_SCENES_EDITED,
    TRAY_SCENE_EDITOR_NEW,
    TRAY_SCENE_EDITOR_PICKER,
    TRAY_SCENE_EDITOR_FILLED,
    TRAY_SCENE_EDITOR_SELECTED,
    TRAY_SCENE_EDITOR_CONFIRM,
    TRAY_SCENE_EDITOR_REFUSED,
    TRAY_SCENE_EDITOR_CONFLICT,
    TRAY_SCENE_EDITOR_BUSY,
    TRAY_SCENE_EDITOR_RESIZE_NO_ROOM,
    TRAY_SCENE_EDITOR_FULL_DECK,
    TRAY_SCENE_EDITOR_BLINK,
    TRAY_SCENE_EDITOR_EDGE_BLINK,
    TRAY_SCENE_EDITOR_PICKER_PAGES,
    TRAY_SCENE_EDITOR_NEW_DRAFTED,
    TRAY_SCENE_EDITOR_SAVING,
    TRAY_SCENE_EDITOR_FULLSCREEN_PICKED,
);

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stage hands its cell a size in whole positive logical pixels"
)]
fn settings_tray_cell(
    view: SettingsTrayView,
    shape: DisplayShape,
    state_key: &'static LocalKey<RefCell<SettingsTrayRenderState>>,
    flat: bool,
) -> CustomRenderFn {
    Box::new(move |r, _interaction, w, h, _delta| {
        draw_backdrop(r, w, h, flat);
        let viewport = OverlayViewport {
            width: w as u32,
            height: h as u32,
            shape,
        };
        let intl = intl();
        state_key.with_borrow_mut(|state| {
            let _ = render_settings_tray(
                r,
                viewport,
                state,
                &view,
                &intl,
                OverlayFrame::unlayered(FrameKind::Fresh),
            );
        });
        // Reveal and press feedback are timed off the clock it is handed, and it
        // reports taps rather than whether either is still running.
        true
    })
}

/// The corner status: the offline chip,
/// or the mining-status pickaxe where the platform mines.
/// Both are translucent and always sit over a widget on the device,
/// so the backdrop stands in for one by default.
#[scene(default)]
fn offline(ctx: &mut SceneCtx, ui: &mut Ui) {
    let flat = ctx.toggle("Flat backdrop", true).get();
    let offline = ctx.toggle("Offline", false).get();
    let mining = ctx.radio("Mining", &["Tuning", "Ok", "Low"], 0).get();
    let status = match mining {
        0 => Status::Tuning,
        1 => Status::Ok,
        _ => Status::Low,
    };
    let connectivity = if offline {
        Connectivity::Offline
    } else {
        Connectivity::Online
    };
    let view = decide(connectivity, Some(status));

    ui.heading("Corner status");
    ui.label("the overlay's own 160×48 surface");
    ctx.custom_stage(ui, (160_u32, 48_u32), offline_cell(view, flat));

    ui.heading("On a BMM101 display");
    ui.label("480×320, the indicator in its corner");
    ctx.custom_stage(ui, (480_u32, 320_u32), offline_cell(view, flat));
}

#[expect(
    clippy::too_many_arguments,
    reason = "one stage, spelled out: the heading, the caption, the view, its flow, and where it renders"
)]
fn device_info_stage(
    ctx: &mut SceneCtx,
    ui: &mut Ui,
    board: Board,
    heading: &str,
    caption: &str,
    view: DeviceInfoView,
    flow_kind: FlowKind,
    state: &'static LocalKey<RefCell<DeviceInfoStage>>,
    flat: bool,
) {
    ui.heading(heading);
    ui.label(caption);
    // Input, for the setup screens' language switch; the other screens ignore it.
    let cell = device_info_cell(view, state, flat, board, flow_kind);
    let _ = ctx.custom_stage_input(ui, board.size, cell);
    // The stage draws before it returns, so this frame's pick is already in.
    if let Some(picked) = state.with_borrow_mut(|stage| stage.picked.take()) {
        let written = ctx.set_global(LANGUAGE, picked);
        assert!(
            written,
            "BUG: the window bar declares no {} control",
            LANGUAGE.label()
        );
    }
}

/// The product a device-info stage renders for: its panel,
/// and what the compositor tells the overlay
/// over `deck_platform_v1` on the device.
#[derive(Clone, Copy)]
struct Board {
    size: (u32, u32),
    name: &'static str,
    miner: bool,
    uplinks: Uplinks,
}

fn board(product: Product) -> Board {
    let profile = HardwareProfile::for_product(product);
    let caps = profile.capabilities();
    Board {
        size: (
            profile.display.logical_width,
            profile.display.logical_height,
        ),
        name: product.display_name(),
        miner: caps.mining_supported,
        uplinks: Uplinks {
            wifi: caps.wifi_supported,
            ethernet: caps.ethernet_supported,
        },
    }
}

/// Every heading `device_info_screens` can stage, in flow order.
/// The `Screen` knob picks one of them, which is how a capture gets a single card.
const DEVICE_INFO_SCREENS: &[&str] = &[
    "All",
    "SetupStart",
    "SetupStart (cable)",
    "SetupStart (AP pending)",
    "TurningApOff",
    "SetupConnecting",
    "SetupConnected",
    "SetupConnecting (cable)",
    "SetupConnectInfo",
    "SetupConnectInfo (IP pending)",
    "SkipSetup",
    "SkipSetup (finishing)",
    "SkipSetup (failed)",
    "SkipSetup (ready)",
    "SetupCompleted",
    "SetupError",
    "SetupError (dismissible)",
    "SetupFatal (restarting)",
    "SetupFatal",
    "SetupFatal (dismissible)",
    "UpgradeSuccess",
    "Connecting",
    "Connecting (cable)",
    "Success",
    "Failed",
    "Failed (cable)",
];

/// The screens a set-up device redoing its Wi-Fi shows under its own eyebrow,
/// which the `Wi-Fi reconfiguration` knob stages alone.
const RECONFIGURATION_SCREENS: &[&str] = &[
    "SetupStart",
    "SetupStart (AP pending)",
    "TurningApOff",
    "SetupConnecting",
    "SetupConnected",
    "SetupError",
    "SetupError (dismissible)",
];

/// One card per screen of the device-info flows a product can show:
/// the first-boot setup sequence over its setup AP and over its cable,
/// the error states, and the operational connect-info sequence.
/// The `Wi-Fi reconfiguration` knob shows the screens that name that flow instead.
#[expect(
    clippy::too_many_lines,
    reason = "a flat catalogue: one stage per screen, which reads worse split \
              across helpers than listed in flow order"
)]
fn device_info_screens(ctx: &mut SceneCtx, ui: &mut Ui, product: Product) {
    let flat = ctx.toggle("Flat backdrop", false).get();
    let flow_kind = if ctx.toggle("Wi-Fi reconfiguration", false).get() {
        FlowKind::WifiReconfiguration
    } else {
        FlowKind::FirstBoot
    };
    let picked = DEVICE_INFO_SCREENS[ctx.select("Screen", DEVICE_INFO_SCREENS, 0).get()];
    let board = board(product);
    let Uplinks { wifi, ethernet } = board.uplinks;
    let ap = Some(AccessPoint {
        ssid: format!("{} AP", board.name),
        setup_url: "http://10.0.0.21/".to_owned(),
    });
    let cable = Some(AccessPoint {
        ssid: String::new(),
        setup_url: "http://192.168.1.42/".to_owned(),
    });
    let ip = Ipv4Addr::new(192, 168, 1, 42);
    let joined = || Link::Wifi {
        ssid: Some("Braiins-WiFi".to_owned()),
    };
    // What the connect screens wait on where a product could do either.
    let link = || if wifi { joined() } else { Link::Cable };
    let mut stage = |heading: &str, caption, view, state| {
        // Not a `debug_assert`: captures run a release build, which is where a
        // heading the knob cannot pick would go unnoticed as an empty page.
        assert!(
            DEVICE_INFO_SCREENS.contains(&heading),
            "{heading} is not in DEVICE_INFO_SCREENS, so no capture can pick it"
        );
        // Only a board with Wi-Fi can redo it.
        let reaches = flow_kind == FlowKind::FirstBoot
            || (wifi && RECONFIGURATION_SCREENS.contains(&heading));
        if reaches && (picked == "All" || picked == heading) {
            device_info_stage(
                ctx, ui, board, heading, caption, view, flow_kind, state, flat,
            );
        }
    };

    if wifi {
        stage(
            "SetupStart",
            "AP SSID",
            DeviceInfoView::SetupStart {
                ap,
                uplinks: board.uplinks,
            },
            &DI_SETUP_START,
        );
    }
    if ethernet {
        stage(
            "SetupStart (cable)",
            "cable in before setup: the wizard address alone",
            DeviceInfoView::SetupStart {
                ap: cable,
                uplinks: board.uplinks,
            },
            &DI_SETUP_START_CABLE,
        );
    }
    stage(
        "SetupStart (AP pending)",
        match (wifi, ethernet) {
            (true, false) => "AP still coming up",
            (true, true) => "AP still coming up, or plug the cable in",
            (false, _) => "no Wi-Fi to offer: waiting for the cable",
        },
        DeviceInfoView::SetupStart {
            ap: None,
            uplinks: board.uplinks,
        },
        &DI_SETUP_START_PENDING,
    );
    if ethernet {
        stage(
            "TurningApOff",
            "Wi-Fi skipped over the cable; the AP is being torn down",
            DeviceInfoView::TurningApOff,
            &DI_TURNING_AP_OFF,
        );
    }
    if wifi {
        stage(
            "SetupConnecting",
            "joining the chosen network",
            DeviceInfoView::SetupConnecting { link: joined() },
            &DI_SETUP_CONNECTING,
        );
        stage(
            "SetupConnected",
            "network joined",
            DeviceInfoView::SetupConnected {
                ssid: Some("Braiins-WiFi".to_owned()),
            },
            &DI_SETUP_CONNECTED,
        );
    }
    if ethernet {
        stage(
            "SetupConnecting (cable)",
            "no join under way: waiting for the cable's address",
            DeviceInfoView::SetupConnecting { link: Link::Cable },
            &DI_SETUP_CONNECTING_CABLE,
        );
    }
    stage(
        "SetupConnectInfo",
        "device-setup URL + IP QR",
        DeviceInfoView::SetupConnectInfo {
            ip: Some(ip),
            link: link(),
            skip: if board.miner {
                SetupSkip::Unavailable
            } else {
                SetupSkip::Offered
            },
        },
        &DI_SETUP_CONNECT_INFO,
    );
    if wifi {
        stage(
            "SetupConnectInfo (IP pending)",
            "no station address yet",
            DeviceInfoView::SetupConnectInfo {
                ip: None,
                link: joined(),
                skip: SetupSkip::Unavailable,
            },
            &DI_SETUP_CONNECT_INFO_PENDING,
        );
    }
    if !board.miner {
        stage(
            "SkipSetup",
            "the settings step's Continue with defaults, its dialog asking first",
            DeviceInfoView::SetupConnectInfo {
                ip: Some(ip),
                link: link(),
                skip: SetupSkip::Asking,
            },
            &DI_SKIP_SETUP,
        );
        stage(
            "SkipSetup (finishing)",
            "confirmed; the setup-completed screen follows",
            DeviceInfoView::SetupConnectInfo {
                ip: Some(ip),
                link: link(),
                skip: SetupSkip::Finishing,
            },
            &DI_SKIP_SETUP_FINISHING,
        );
        stage(
            "SkipSetup (failed)",
            "the device did not finish; the dialog asks to try again",
            DeviceInfoView::SetupConnectInfo {
                ip: Some(ip),
                link: link(),
                skip: SetupSkip::Failed,
            },
            &DI_SKIP_SETUP_FAILED,
        );
        stage(
            "SkipSetup (ready)",
            "finished on the device; the way to the tray",
            DeviceInfoView::SetupCompleted {
                finish: SetupFinish::OnDevice,
            },
            &DI_SKIP_SETUP_READY,
        );
    }
    stage(
        "SetupCompleted",
        "wizard finished",
        DeviceInfoView::SetupCompleted {
            finish: SetupFinish::InBrowser,
        },
        &DI_SETUP_COMPLETED,
    );
    if wifi {
        stage(
            "SetupError",
            "join failed; the AP screen returns",
            DeviceInfoView::SetupError { dismissible: false },
            &DI_SETUP_ERROR,
        );
        stage(
            "SetupError (dismissible)",
            "operational join failed: closes on touch or after 5 s",
            DeviceInfoView::SetupError { dismissible: true },
            &DI_SETUP_ERROR_DISMISSIBLE,
        );
    }
    stage(
        "SetupFatal (restarting)",
        "bmc restarts or resets the device",
        DeviceInfoView::SetupFatal {
            restarting: true,
            dismissible: false,
        },
        &DI_SETUP_FATAL_RESTARTING,
    );
    stage(
        "SetupFatal",
        "mid-setup: the wizard is unfinished, so it holds",
        DeviceInfoView::SetupFatal {
            restarting: false,
            dismissible: false,
        },
        &DI_SETUP_FATAL,
    );
    stage(
        "SetupFatal (dismissible)",
        "setup done: closes on touch or after a minute",
        DeviceInfoView::SetupFatal {
            restarting: false,
            dismissible: true,
        },
        &DI_SETUP_FATAL_DISMISSIBLE,
    );
    stage(
        "UpgradeSuccess",
        "first boot after a firmware upgrade",
        DeviceInfoView::UpgradeSuccess,
        &DI_UPGRADE_SUCCESS,
    );
    if wifi {
        stage(
            "Connecting",
            "operational boot, waiting for IP",
            DeviceInfoView::Connecting { link: joined() },
            &DI_CONNECTING,
        );
    }
    if ethernet {
        stage(
            "Connecting (cable)",
            "operational boot with no station configured",
            DeviceInfoView::Connecting { link: Link::Cable },
            &DI_CONNECTING_CABLE,
        );
    }
    stage(
        "Success",
        "IP acquired",
        DeviceInfoView::Success { ip },
        &DI_SUCCESS,
    );
    if wifi {
        stage(
            "Failed",
            "no IP before timeout",
            DeviceInfoView::Failed { link: joined() },
            &DI_FAILED,
        );
    }
    if ethernet {
        stage(
            "Failed (cable)",
            "no IP before timeout, no station to blame",
            DeviceInfoView::Failed { link: Link::Cable },
            &DI_FAILED_CABLE,
        );
    }
}

// A directory per product, each staging the screens that product can show at its own panel.
// One module each, because a scene's place in the sidebar tree
// comes from the `scene_meta` title of the module it lives in.
mod device_info_bmc100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::device_info_screens;

    scene_meta! { title: "Overlays / Device Info / BMC100" }

    #[scene("Device Info", default)]
    fn bmc100(ctx: &mut SceneCtx, ui: &mut Ui) {
        device_info_screens(ctx, ui, Product::Bmc100);
    }
}

mod device_info_bmm101 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::device_info_screens;

    scene_meta! { title: "Overlays / Device Info / BMM101" }

    #[scene("Device Info", default)]
    fn bmm101(ctx: &mut SceneCtx, ui: &mut Ui) {
        device_info_screens(ctx, ui, Product::Bmm101);
    }
}

mod device_info_bmm100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::device_info_screens;

    scene_meta! { title: "Overlays / Device Info / BMM100" }

    #[scene("Device Info", default)]
    fn bmm100(ctx: &mut SceneCtx, ui: &mut Ui) {
        device_info_screens(ctx, ui, Product::Bmm100);
    }
}

/// Every heading `wifi_setup_screens` can stage; the `Screen` knob picks one.
const WIFI_SETUP_SCREENS: &[&str] = &[
    "All",
    "Networks",
    "One page",
    "Refreshing",
    "Nothing found",
    "Browser",
    "Client joined",
    "AP pending",
    "Over the cable",
    "Password",
    "Other network",
    "Network name",
    "Ready to connect",
    "Open network",
    "Security",
    "Connecting",
    "Join failed",
    "Busy",
    "Network gone",
    "No password",
    "Setup ended",
];

/// A card per state. A tap on a card's switch shows its other way.
/// It draws on the device-info overlay's surface, which owns the setup screens.
#[expect(
    clippy::too_many_lines,
    reason = "a flat catalogue: one card per setup state, which reads worse \
              split across helpers than listed in one place"
)]
fn wifi_setup_screens(ctx: &mut SceneCtx, ui: &mut Ui, product: Product) {
    let flow_kind = if ctx.toggle("Wi-Fi reconfiguration", false).get() {
        FlowKind::WifiReconfiguration
    } else {
        FlowKind::FirstBoot
    };
    let picked = WIFI_SETUP_SCREENS[ctx.select("Screen", WIFI_SETUP_SCREENS, 0).get()];
    // The page every list opens on, the last one where a list has fewer;
    // the full fixture scan fills three on either panel.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole-step slider between 1 and 3"
    )]
    let opening_page = ctx.slider("Page", 1.0, 1.0, 3.0, 1.0).get() as usize - 1;
    let board = board(product);
    let ap = AccessPoint {
        ssid: format!("{} AP", board.name),
        setup_url: "http://10.0.0.21/".to_owned(),
    };
    let setup_ssid = Some(ap.ssid.as_str());
    let networks = WifiList::new(fixtures::scan(&ap.ssid), setup_ssid);
    // One page's worth, once the setup AP and the second sighting are dropped.
    let few_networks = WifiList::new(fixtures::scan(&ap.ssid).into_iter().take(6), setup_ssid);
    let one_page = WifiList::new(fixtures::scan(&ap.ssid).into_iter().take(3), setup_ssid);
    let both = |joined, shown| SetupWays::Both {
        browser: BrowserSetup::through(&ap, joined),
        shown,
    };
    let list = |networks, page, ways, failure, state| {
        WifiSetupScreen::View(
            DeviceInfoView::ChooseWifi {
                networks,
                page,
                refreshing: false,
                ways,
                uplinks: board.uplinks,
                failure,
            },
            state,
        )
    };
    // The fixture scan's strongest secured network, the one the cards type for.
    let picked_network = "HomeNet";
    // One no scan lists, typed in by hand.
    let hidden_network = "MyHiddenNet";
    let failed = |why| {
        Some(FailedJoin {
            ssid: Some(picked_network.to_owned()),
            why,
        })
    };
    let declined = |reason| failed(JoinFailure::Declined(WifiConnectDeclined::Reason(reason)));
    let failure_card = |heading, caption, failure, state| WifiSetupCard {
        heading,
        caption,
        screen: list(
            networks.clone(),
            opening_page,
            both(false, SetupMode::OnDevice),
            failure,
            state,
        ),
    };
    let cards = [
        WifiSetupCard {
            heading: "Networks",
            caption: "nearby networks, a page at a time, the browser's way a switch away",
            screen: list(
                networks.clone(),
                opening_page,
                both(false, SetupMode::OnDevice),
                None,
                &WIFI_SETUP_LIST,
            ),
        },
        WifiSetupCard {
            heading: "One page",
            caption: "a list that fits one page: no pager",
            screen: list(
                one_page,
                0,
                both(false, SetupMode::OnDevice),
                None,
                &WIFI_SETUP_ONE_PAGE,
            ),
        },
        WifiSetupCard {
            heading: "Refreshing",
            caption: "Refresh tapped: its glyph turns until the scan is in",
            screen: WifiSetupScreen::View(
                DeviceInfoView::ChooseWifi {
                    networks: networks.clone(),
                    page: opening_page,
                    refreshing: true,
                    ways: both(false, SetupMode::OnDevice),
                    uplinks: board.uplinks,
                    failure: None,
                },
                &WIFI_SETUP_REFRESHING,
            ),
        },
        WifiSetupCard {
            heading: "Nothing found",
            caption: "no network found yet; the device keeps looking",
            screen: list(
                WifiList::default(),
                0,
                both(false, SetupMode::OnDevice),
                None,
                &WIFI_SETUP_EMPTY,
            ),
        },
        WifiSetupCard {
            heading: "Browser",
            caption: "switched to the browser's way: the code joins the setup AP",
            screen: list(
                few_networks.clone(),
                opening_page,
                both(false, SetupMode::Browser),
                None,
                &WIFI_SETUP_BROWSER,
            ),
        },
        WifiSetupCard {
            heading: "Client joined",
            caption: "a client joined the AP: the code opens the setup wizard",
            screen: list(
                few_networks.clone(),
                opening_page,
                both(true, SetupMode::Browser),
                None,
                &WIFI_SETUP_CLIENT_JOINED,
            ),
        },
        WifiSetupCard {
            heading: "AP pending",
            caption: "networks found before the AP is up: the browser's way still starting",
            screen: list(
                few_networks.clone(),
                opening_page,
                SetupWays::DeviceOnly,
                None,
                &WIFI_SETUP_AP_PENDING,
            ),
        },
        WifiSetupCard {
            heading: "Password",
            caption: "a secured network tapped: its password typed on the device",
            screen: WifiSetupScreen::Keyboard {
                typing: Typing::Password {
                    network: WifiNetworkId::new(0),
                    ssid: picked_network.to_owned(),
                },
                state: &WIFI_SETUP_PASSWORD,
            },
        },
        WifiSetupCard {
            heading: "Other network",
            caption: "Other… tapped: a network typed in by hand, Connect waiting on it",
            screen: WifiSetupScreen::View(
                DeviceInfoView::ManualWifi(ManualWifi::blank()),
                &WIFI_SETUP_MANUAL,
            ),
        },
        WifiSetupCard {
            heading: "Network name",
            caption: "the form's name tapped: typed on the device, Done back to the form",
            screen: WifiSetupScreen::Keyboard {
                typing: Typing::ManualName,
                state: &WIFI_SETUP_MANUAL_NAME,
            },
        },
        WifiSetupCard {
            heading: "Ready to connect",
            caption: "a name and a password: Connect joins",
            screen: WifiSetupScreen::View(
                DeviceInfoView::ManualWifi(ManualWifi {
                    ssid: hidden_network.to_owned(),
                    password_set: true,
                    ..ManualWifi::blank()
                }),
                &WIFI_SETUP_MANUAL_READY,
            ),
        },
        WifiSetupCard {
            heading: "Open network",
            caption: "security None: no password row, Connect joins on the name alone",
            screen: WifiSetupScreen::View(
                DeviceInfoView::ManualWifi(ManualWifi {
                    ssid: hidden_network.to_owned(),
                    security: WifiSecurity::None,
                    ..ManualWifi::blank()
                }),
                &WIFI_SETUP_MANUAL_OPEN,
            ),
        },
        WifiSetupCard {
            heading: "Security",
            caption: "the form's security tapped: a tap picks and returns",
            screen: WifiSetupScreen::View(
                DeviceInfoView::ManualWifi(ManualWifi {
                    ssid: hidden_network.to_owned(),
                    screen: ManualScreen::Security,
                    ..ManualWifi::blank()
                }),
                &WIFI_SETUP_MANUAL_SECURITY,
            ),
        },
        WifiSetupCard {
            heading: "Connecting",
            caption: "Connect tapped: the device joins the network",
            screen: WifiSetupScreen::View(
                DeviceInfoView::SetupConnecting {
                    link: Link::Wifi {
                        ssid: Some(picked_network.to_owned()),
                    },
                },
                &WIFI_SETUP_CONNECTING,
            ),
        },
        failure_card(
            "Join failed",
            "the join started and did not connect: back on the list until closed",
            failed(JoinFailure::Failed),
            &WIFI_SETUP_JOIN_FAILED,
        ),
        failure_card(
            "Busy",
            "the device refused: another join or a switch to the cable is under way",
            declined(WifiConnectDeclineReason::Busy),
            &WIFI_SETUP_BUSY,
        ),
        failure_card(
            "Network gone",
            "the device refused: the network left its last scan",
            declined(WifiConnectDeclineReason::UnknownNetwork),
            &WIFI_SETUP_GONE,
        ),
        failure_card(
            "No password",
            "the device refused: Connect with an empty password",
            declined(WifiConnectDeclineReason::MissingPassword),
            &WIFI_SETUP_NO_PASSWORD,
        ),
        failure_card(
            "Setup ended",
            "the device refused: its Wi-Fi setup ended meanwhile",
            declined(WifiConnectDeclineReason::NotInSetup),
            &WIFI_SETUP_ENDED,
        ),
    ];
    // Only a board with a port sets up over a cable.
    let over_cable = board.uplinks.ethernet.then(|| WifiSetupCard {
        heading: "Over the cable",
        caption: "the setup runs over the cable: the browser's way offers the address",
        screen: list(
            few_networks,
            opening_page,
            SetupWays::Both {
                browser: BrowserSetup::OverCable {
                    url: ap.setup_url.clone(),
                },
                shown: SetupMode::Browser,
            },
            None,
            &WIFI_SETUP_OVER_CABLE,
        ),
    });
    ctx.wrapping_flow_with(
        ui,
        cards
            .into_iter()
            .chain(over_cable)
            .filter(|card| card.picked_by(picked)),
        |_| px(board.size.0),
        |ctx, ui, card| card.stage(ctx, ui, board, flow_kind),
    );
}

/// One card: the heading the `Screen` knob picks it by, and what the screen shows.
struct WifiSetupCard {
    heading: &'static str,
    caption: &'static str,
    screen: WifiSetupScreen,
}

enum WifiSetupScreen {
    View(DeviceInfoView, &'static LocalKey<RefCell<DeviceInfoStage>>),
    Keyboard {
        typing: Typing,
        state: &'static LocalKey<RefCell<KeyboardStage>>,
    },
}

impl WifiSetupCard {
    /// Whether the `Screen` knob's `picked` heading stages this card.
    fn picked_by(&self, picked: &str) -> bool {
        // Not a `debug_assert`, for the same reason as the device-info catalogue's.
        assert!(
            WIFI_SETUP_SCREENS.contains(&self.heading),
            "{} is not in WIFI_SETUP_SCREENS, so no capture can pick it",
            self.heading
        );
        picked == "All" || picked == self.heading
    }

    fn stage(self, ctx: &mut SceneCtx, ui: &mut Ui, board: Board, flow_kind: FlowKind) {
        match self.screen {
            WifiSetupScreen::View(view, state) => device_info_stage(
                ctx,
                ui,
                board,
                self.heading,
                self.caption,
                view,
                flow_kind,
                state,
                false,
            ),
            WifiSetupScreen::Keyboard { typing, state } => {
                ui.heading(self.heading);
                ui.label(self.caption);
                let _ = ctx.custom_stage_input(ui, board.size, keyboard_cell(typing, state, false));
            }
        }
    }
}

// The products with Wi-Fi to set up; the BMM100 has none.
mod wifi_setup_bmc100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::wifi_setup_screens;

    scene_meta! { title: "Overlays / Wi-Fi Setup / BMC100" }

    #[scene("Wi-Fi Setup", default)]
    fn bmc100(ctx: &mut SceneCtx, ui: &mut Ui) {
        wifi_setup_screens(ctx, ui, Product::Bmc100);
    }
}

mod wifi_setup_bmm101 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::wifi_setup_screens;

    scene_meta! { title: "Overlays / Wi-Fi Setup / BMM101" }

    #[scene("Wi-Fi Setup", default)]
    fn bmm101(ctx: &mut SceneCtx, ui: &mut Ui) {
        wifi_setup_screens(ctx, ui, Product::Bmm101);
    }
}

/// A tray state's caption, its view, and what the card keeps between frames.
type TrayCard = (
    &'static str,
    SettingsTrayView,
    &'static LocalKey<RefCell<SettingsTrayRenderState>>,
);

/// Settings open on `category`'s page.
fn settings_page(
    stage: TrayStage,
    caps: SettingsCaps,
    category: bmc_overlay_settings_tray::ui::settings::Category,
) -> SettingsTrayView {
    let mut view = tray_view(stage, caps);
    view.screen = bmc_overlay_settings_tray::ui::settings::Screen::Settings(category);
    view.product_name = Some("Braiins Deck".to_owned());
    view
}

/// One card for each Settings page and its states: the Network and System questions and the alarm list's.
#[expect(
    clippy::too_many_lines,
    reason = "a flat catalogue: one card per state, which reads worse split \
              across helpers than listed page by page"
)]
fn settings_cards(stage: TrayStage, caps: SettingsCaps) -> Vec<TrayCard> {
    use bmc_overlay_settings_tray::ui::settings::RequestView;
    use bmc_overlay_settings_tray::ui::settings::alarms::{AlarmData, Failure, RefusedSwitch};
    use bmc_overlay_settings_tray::ui::settings::confirm::{ConfirmView, Question};
    use bmc_overlay_settings_tray::ui::settings::system::RestartHint;
    use bmc_overlay_settings_tray::ui::settings::{Category, ReconfigureHint};
    let on = |category| settings_page(stage, caps, category);
    let alarms = |list: Option<Vec<ListedAlarm>>, edit: fn(&mut SettingsTrayView)| {
        let mut view = on(Category::Alarms);
        view.alarm_data = AlarmData {
            alarms: list,
            now: alarm_cards_now(),
            ..AlarmData::default()
        };
        edit(&mut view);
        view
    };
    let network = |edit: fn(&mut SettingsTrayView)| {
        let mut view = on(Category::Network);
        edit(&mut view);
        view
    };
    let system = |edit: fn(&mut SettingsTrayView)| {
        let mut view = on(Category::System);
        edit(&mut view);
        view
    };
    vec![
        (
            "Settings › Alarms, before the list arrives",
            on(Category::Alarms),
            &TRAY_SETTINGS_ALARMS,
        ),
        (
            "Settings › Network",
            network(|_| {}),
            &TRAY_SETTINGS_NETWORK,
        ),
        (
            "Settings › Network, asking to start setup",
            network(|view| {
                view.confirm = Some(ConfirmView {
                    question: Question::ReconfigureWifi,
                    answer: RequestView::Idle,
                });
            }),
            &TRAY_SETTINGS_NETWORK_ASKING,
        ),
        (
            "Settings › Network, setup starting",
            network(|view| {
                view.confirm = Some(ConfirmView {
                    question: Question::ReconfigureWifi,
                    answer: RequestView::Pending,
                });
            }),
            &TRAY_SETTINGS_NETWORK_STARTING,
        ),
        (
            "Settings › Network, setup failed in the question",
            network(|view| {
                view.confirm = Some(ConfirmView {
                    question: Question::ReconfigureWifi,
                    answer: RequestView::Failed(None),
                });
            }),
            &TRAY_SETTINGS_NETWORK_QUESTION_FAILED,
        ),
        (
            "Settings › Network, setup failed",
            network(|view| view.reconfigure = ReconfigureHint::Failed),
            &TRAY_SETTINGS_NETWORK_FAILED,
        ),
        (
            "Settings › Network, setup running",
            network(|view| {
                view.setup_ssid = Some("Braiins-Deck-Setup-A1B2C3".to_owned());
                view.reconfigure = ReconfigureHint::SetupRunning;
            }),
            &TRAY_SETTINGS_NETWORK_SETUP,
        ),
        ("Settings › System", system(|_| {}), &TRAY_SETTINGS_SYSTEM),
        (
            "Settings › System, asking to restart",
            system(|view| {
                view.confirm = Some(ConfirmView {
                    question: Question::Restart,
                    answer: RequestView::Idle,
                });
            }),
            &TRAY_SETTINGS_SYSTEM_ASKING,
        ),
        (
            "Settings › System, restart confirmed",
            system(|view| {
                view.confirm = Some(ConfirmView {
                    question: Question::Restart,
                    answer: RequestView::Pending,
                });
            }),
            &TRAY_SETTINGS_SYSTEM_CONFIRMED,
        ),
        (
            "Settings › System, restart declined in the question",
            system(|view| {
                view.confirm = Some(ConfirmView {
                    question: Question::Restart,
                    answer: RequestView::Failed(Some(bmc_intl::format_lazy(
                        &intl(),
                        &DeclineReason::UpgradeInProgress.sentence(),
                    ))),
                });
            }),
            &TRAY_SETTINGS_SYSTEM_QUESTION_DECLINED,
        ),
        (
            "Settings › System, restarting",
            system(|view| view.restart = RestartHint::Restarting),
            &TRAY_SETTINGS_SYSTEM_RESTARTING,
        ),
        (
            "Settings › System, restart declined",
            system(|view| {
                view.restart = RestartHint::Declined(RestartDeclined::Reason(
                    DeclineReason::UpgradeInProgress,
                ));
            }),
            &TRAY_SETTINGS_SYSTEM_DECLINED,
        ),
        (
            "Settings › System, restart failed",
            system(|view| view.restart = RestartHint::Failed),
            &TRAY_SETTINGS_SYSTEM_FAILED,
        ),
        (
            "Settings › Alarms, none",
            alarms(Some(Vec::new()), |_| {}),
            &TRAY_ALARMS_EMPTY,
        ),
        (
            "Settings › Alarms, three",
            alarms(Some(three_alarms()), |_| {}),
            &TRAY_ALARMS_THREE,
        ),
        (
            "Settings › Alarms, seven on page 1",
            alarms(Some(seven_alarms()), |_| {}),
            &TRAY_ALARMS_PAGE_1,
        ),
        (
            "Settings › Alarms, seven on page 2",
            alarms(Some(seven_alarms()), |view| view.alarm_list.page = 1),
            &TRAY_ALARMS_PAGE_2,
        ),
        (
            "Settings › Alarms, waiting for the list",
            alarms(None, |view| view.alarm_list.skeleton = true),
            &TRAY_ALARMS_LOADING,
        ),
        (
            "Settings › Alarms, a switch failed",
            alarms(Some(seven_alarms()), |view| {
                view.alarm_list.refused = vec![RefusedSwitch {
                    id: "workday".to_owned(),
                    enabled: false,
                    failure: Failure::NotScheduled,
                }];
            }),
            &TRAY_ALARMS_SWITCH_FAILED,
        ),
        (
            "Settings › Alarms, switches failed on a 12-hour clock",
            alarms(Some(three_alarms()), |view| {
                view.alarm_data.clock = HourFormat::H12;
                view.alarm_list.refused = vec![
                    RefusedSwitch {
                        id: "workday".to_owned(),
                        enabled: false,
                        failure: Failure::NotScheduled,
                    },
                    RefusedSwitch {
                        id: "weekend".to_owned(),
                        enabled: true,
                        failure: Failure::NotScheduled,
                    },
                ];
            }),
            &TRAY_ALARMS_SWITCH_FAILED_12_HOUR,
        ),
        (
            "Settings › Alarms, 12-hour clock",
            alarms(Some(three_alarms()), |view| {
                view.alarm_data.clock = HourFormat::H12;
            }),
            &TRAY_ALARMS_12_HOUR,
        ),
        (
            "Settings › Alarms, one snoozed",
            alarms(Some(three_alarms_one_snoozed()), |_| {}),
            &TRAY_ALARMS_SNOOZED,
        ),
    ]
}

/// `page` with the alarm editor open over it, at the moment the alarm cards are drawn for.
fn with_alarm_editor(
    page: &SettingsTrayView,
    clock: HourFormat,
    editor: bmc_overlay_settings_tray::ui::settings::alarms::editor::EditorView,
) -> SettingsTrayView {
    use bmc_overlay_settings_tray::ui::settings::alarms::AlarmData;
    use bmc_system_overlay::ListedAlarm;

    let alarm = |id: &str, hour, minute, days| ListedAlarm {
        id: id.to_owned(),
        hour,
        minute,
        days,
        enabled: true,
        next_ring: None,
    };
    let now = alarm_cards_now();
    let mut view = page.clone();
    view.alarm_data = AlarmData {
        alarms: Some(vec![
            alarm("a1", 6, 30, ALARM_WEEKDAYS),
            alarm("a2", 8, 0, ALARM_WEEKENDS),
        ]),
        clock,
        draft_ring: Some(draft_ring_at(now, editor.draft)),
        now,
        ..AlarmData::default()
    };
    view.editor = Some(editor);
    view
}

const ALARM_WEEKDAYS: Days = bmc_overlay_settings_tray::ui::settings::clock::Weekday::WEEKDAYS;
const ALARM_WEEKENDS: Days = bmc_overlay_settings_tray::ui::settings::clock::Weekday::WEEKENDS;

#[expect(
    clippy::too_many_lines,
    reason = "a flat catalogue: one card per editor state, which reads worse split \
              across helpers than listed in one place"
)]
fn alarm_editor_cards(alarms_page: &SettingsTrayView) -> Vec<TrayCard> {
    use bmc_forge_ui::time_wheel::{Arrow, Roll, Step, StepField};
    use bmc_overlay_settings_tray::Draft;
    use bmc_overlay_settings_tray::ui::settings::RequestView;
    use bmc_overlay_settings_tray::ui::settings::alarms::Failure;
    use bmc_overlay_settings_tray::ui::settings::alarms::editor::{
        EditorKind, EditorView, QuestionView,
    };

    let morning = Draft {
        hour: 6,
        minute: 30,
        days: ALARM_WEEKDAYS,
    };
    let editing = |clock, editor| with_alarm_editor(alarms_page, clock, editor);
    let existing = EditorView {
        kind: EditorKind::Existing,
        draft: morning,
        next_ring: None,
        save: RequestView::Idle,
        question: None,
        pressed: None,
        roll: None,
    };
    vec![
        (
            "Settings › Alarms, a new alarm",
            editing(
                HourFormat::H24,
                EditorView {
                    kind: EditorKind::New,
                    draft: Draft {
                        hour: 7,
                        minute: 0,
                        days: Days::empty(),
                    },
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_NEW,
        ),
        (
            "Settings › Alarms, editing an alarm",
            editing(HourFormat::H24, existing.clone()),
            &TRAY_ALARM_EDITOR_EXISTING,
        ),
        (
            "Settings › Alarms, holding the minute's up arrow",
            editing(
                HourFormat::H24,
                EditorView {
                    pressed: Some(Arrow {
                        field: StepField::Minute,
                        step: Step::Up,
                    }),
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_HOLDING,
        ),
        (
            "Settings › Alarms, the minute wheel between two rows",
            editing(
                HourFormat::H24,
                EditorView {
                    roll: Some(Roll {
                        field: StepField::Minute,
                        offset: 30.0,
                    }),
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_WHEEL_ROLL,
        ),
        (
            "Settings › Alarms, editing on a 12-hour clock",
            editing(HourFormat::H12, existing.clone()),
            &TRAY_ALARM_EDITOR_12H,
        ),
        (
            "Settings › Alarms, saving",
            editing(
                HourFormat::H24,
                EditorView {
                    save: RequestView::Pending,
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_SAVING,
        ),
        (
            "Settings › Alarms, the save failed",
            editing(
                HourFormat::H24,
                EditorView {
                    save: RequestView::Failed(Failure::NotSaved),
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_FAILED,
        ),
        (
            "Settings › Alarms, confirming a delete",
            editing(
                HourFormat::H24,
                EditorView {
                    question: Some(QuestionView::Delete(RequestView::Idle)),
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_CONFIRM,
        ),
        (
            "Settings › Alarms, closing with changes",
            editing(
                HourFormat::H24,
                EditorView {
                    draft: Draft {
                        minute: 45,
                        ..morning
                    },
                    question: Some(QuestionView::Discard),
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_DISCARD,
        ),
        (
            "Settings › Alarms, saving over a change from the web app",
            editing(
                HourFormat::H24,
                EditorView {
                    draft: Draft {
                        minute: 45,
                        ..morning
                    },
                    question: Some(QuestionView::Overwrite),
                    ..existing.clone()
                },
            ),
            &TRAY_ALARM_EDITOR_OVERWRITE,
        ),
        (
            "Settings › Alarms, editing a snoozed alarm",
            editing(
                HourFormat::H24,
                EditorView {
                    next_ring: three_alarms_one_snoozed()[0].next_ring,
                    ..existing
                },
            ),
            &TRAY_ALARM_EDITOR_SNOOZED,
        ),
    ]
}

/// When `draft` would ring after `now`, as bmc would answer on a device whose clock reads UTC.
fn draft_ring_at(
    now: std::time::SystemTime,
    draft: bmc_overlay_settings_tray::Draft,
) -> std::time::SystemTime {
    const DAY: u64 = 24 * 60 * 60;
    // 1 January 1970 was a Thursday, the fourth day of a week from Monday.
    const EPOCH_WEEKDAY: u64 = 3;
    let week = [
        Days::Monday,
        Days::Tuesday,
        Days::Wednesday,
        Days::Thursday,
        Days::Friday,
        Days::Saturday,
        Days::Sunday,
    ];
    let now_secs = now
        .duration_since(std::time::UNIX_EPOCH)
        .expect("BUG: the cards are drawn after 1970")
        .as_secs();
    let today = now_secs.div_euclid(DAY);
    let time_of_day = u64::from(draft.hour) * 3_600 + u64::from(draft.minute) * 60;
    let day = (today..=today + 7)
        .find(|day| {
            let rings_that_day = draft.days.is_empty()
                || usize::try_from((day + EPOCH_WEEKDAY) % 7)
                    .is_ok_and(|weekday| draft.days.contains(week[weekday]));
            rings_that_day && day * DAY + time_of_day > now_secs
        })
        .expect("BUG: an alarm rings within a week");
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(day * DAY + time_of_day)
}

/// The moment the alarm cards are drawn for: Monday 21:00.
fn alarm_cards_now() -> std::time::SystemTime {
    const NOW_UNIX: u64 = 1_765_227_600;
    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(NOW_UNIX)
}

/// An alarm that rings next on `next`'s weekday, its minutes from now, or that is off with no `next`.
fn sample_alarm(
    id: &str,
    (hour, minute): (u32, u32),
    days: Days,
    next: Option<(Weekday, u64)>,
) -> ListedAlarm {
    ListedAlarm {
        id: id.to_owned(),
        hour,
        minute,
        days,
        enabled: next.is_some(),
        next_ring: next.map(|(weekday, in_minutes)| AlarmNextRing {
            utc: alarm_cards_now() + std::time::Duration::from_secs(in_minutes * 60),
            weekday,
            kind: RingKind::Scheduled,
        }),
    }
}

/// One on weekdays, one once, and one off.
fn three_alarms() -> Vec<ListedAlarm> {
    vec![
        sample_alarm(
            "workday",
            (6, 30),
            ALARM_WEEKDAYS,
            Some((Weekday::Tuesday, 570)),
        ),
        sample_alarm(
            "dentist",
            (8, 15),
            Days::empty(),
            Some((Weekday::Tuesday, 675)),
        ),
        sample_alarm("weekend", (9, 0), ALARM_WEEKENDS, None),
    ]
}

fn seven_alarms() -> Vec<ListedAlarm> {
    let mut alarms = three_alarms();
    alarms.extend([
        sample_alarm(
            "gym",
            (7, 0),
            Days::Monday | Days::Wednesday | Days::Friday,
            Some((Weekday::Wednesday, 2_040)),
        ),
        sample_alarm("nap", (14, 0), Days::Sunday, None),
        sample_alarm(
            "pills",
            (20, 0),
            Days::all(),
            Some((Weekday::Tuesday, 1_380)),
        ),
        sample_alarm(
            "early",
            (5, 0),
            Days::Thursday,
            Some((Weekday::Thursday, 3_360)),
        ),
    ]);
    alarms
}

/// The three alarms, the weekday one snoozed this morning: it rings again in 4 minutes.
fn three_alarms_one_snoozed() -> Vec<ListedAlarm> {
    let mut alarms = three_alarms();
    alarms[0].next_ring = Some(AlarmNextRing {
        utc: alarm_cards_now() + std::time::Duration::from_mins(4),
        weekday: Weekday::Monday,
        kind: RingKind::Snoozed,
    });
    alarms
}

/// The stage's capabilities, each with a knob that starts at what the stage has.
fn caps_knobs(ctx: &mut SceneCtx, stage: TrayStage) -> SettingsCaps {
    SettingsCaps {
        brightness: ctx
            .toggle("Brightness capability", stage.caps.brightness)
            .get(),
        // Only a stage with a speaker offers the knob: the compact layout
        // draws no volume control, so on BMM101 it would change nothing.
        sound: stage.caps.sound && ctx.toggle("Sound capability", true).get(),
        wifi_setup: ctx
            .toggle("Wi-Fi setup capability", stage.caps.wifi_setup)
            .get(),
    }
}

/// The Settings pages in their states. A scene apart from the main page's and the alarm editor's:
/// all three in one column outgrow the texture a capture renders into.
fn settings_screens(ctx: &mut SceneCtx, ui: &mut Ui, stage: TrayStage) {
    let flat = ctx.toggle("Flat backdrop", false).get();
    let caps = caps_knobs(ctx, stage);
    tray_cards(
        ctx,
        ui,
        stage,
        flat,
        "Settings",
        &settings_cards(stage, caps),
    );
}

fn alarm_editor_screens(ctx: &mut SceneCtx, ui: &mut Ui, stage: TrayStage) {
    use bmc_overlay_settings_tray::ui::settings::Category;
    let flat = ctx.toggle("Flat backdrop", false).get();
    let cards = alarm_editor_cards(&settings_page(stage, stage.caps, Category::Alarms));
    tray_cards(ctx, ui, stage, flat, "Alarm editor", &cards);
}

/// A scene for the Settings › Scenes cards.
fn listed_scene(
    id: &str,
    widgets: &[&str],
    enabled: bool,
    current: bool,
) -> bmc_system_overlay::ListedScene {
    bmc_system_overlay::ListedScene {
        id: id.to_owned(),
        revision: 0,
        widgets: widgets
            .iter()
            .zip(0..)
            .map(|(&name, col)| {
                placed_widget(
                    &format!("{id}-{col}"),
                    name,
                    bmc_system_overlay::WidgetSize::Small,
                    0,
                    col,
                )
            })
            .collect(),
        enabled,
        current,
    }
}

fn three_scenes() -> Vec<bmc_system_overlay::ListedScene> {
    vec![
        listed_scene("1", &["Clock"], true, false),
        listed_scene("2", &["Weather", "Bitcoin Price"], true, true),
        listed_scene("3", &["Photo Frame"], true, false),
    ]
}

/// Nine scenes, every third off, with the scene on screen seventh.
fn nine_scenes() -> Vec<bmc_system_overlay::ListedScene> {
    (1..=9)
        .map(|n| {
            let name = format!("Widget {n}");
            listed_scene(&n.to_string(), &[name.as_str()], n % 3 != 0, n == 7)
        })
        .collect()
}

fn scene_cards(scenes_page: &SettingsTrayView) -> Vec<TrayCard> {
    use bmc_overlay_settings_tray::ui::settings::scenes::{
        Refusal, RefusedSwitch, Reorder, SceneData, SceneListView, current_page,
    };
    let with = |scenes: Vec<bmc_system_overlay::ListedScene>, list: SceneListView| {
        let mut view = scenes_page.clone();
        view.scenes = SceneData {
            scenes: Some(scenes),
            installed: Some(installed_widgets()),
            widget_room: None,
            list,
            editor: None,
        };
        view
    };
    let first_page = SceneListView::default;
    let mut one_off = three_scenes();
    one_off[2].enabled = false;
    let last_on = vec![
        listed_scene("1", &["Clock"], false, false),
        listed_scene("2", &["Weather", "Bitcoin Price"], true, true),
        listed_scene("3", &["Photo Frame"], false, false),
    ];
    let refused = SceneListView {
        refused: vec![RefusedSwitch {
            id: "2".to_owned(),
            refusal: Refusal::Busy,
        }],
        ..first_page()
    };
    let mut long_label = three_scenes();
    long_label[0] = listed_scene(
        "1",
        &[
            "Clock",
            "Weather",
            "Bitcoin Price",
            "Mining Pool Stats",
            "Formula 1",
            "SpaceX Launch",
        ],
        true,
        false,
    );
    let twins = vec![
        listed_scene("1", &["Clock", "Weather"], true, true),
        listed_scene("2", &["Photo Frame"], true, false),
        listed_scene("3", &["Clock", "Weather"], true, false),
    ];
    let single = vec![listed_scene("1", &["Clock", "Weather"], true, true)];
    let on_current = SceneListView {
        page: current_page(&nine_scenes()),
        ..first_page()
    };
    let reordering = SceneListView {
        reorder: Some(Reorder {
            selected: Some("4".to_owned()),
        }),
        ..first_page()
    };
    let edited = SceneListView {
        page: 1,
        highlighted: Some("8".to_owned()),
        ..first_page()
    };
    vec![
        (
            "Settings › Scenes, three, one on screen",
            with(three_scenes(), first_page()),
            &TRAY_SCENES_THREE,
        ),
        (
            "Settings › Scenes, one skipped",
            with(one_off, first_page()),
            &TRAY_SCENES_ONE_OFF,
        ),
        (
            "Settings › Scenes, only one on: it may still go off",
            with(last_on.clone(), first_page()),
            &TRAY_SCENES_LAST_ON,
        ),
        (
            "Settings › Scenes, a switch refused: the Deck is busy",
            with(last_on, refused),
            &TRAY_SCENES_REFUSED,
        ),
        (
            "Settings › Scenes, a long widget list",
            with(long_label, first_page()),
            &TRAY_SCENES_LONG_LABEL,
        ),
        (
            "Settings › Scenes, two with the same widgets",
            with(twins, first_page()),
            &TRAY_SCENES_TWINS,
        ),
        (
            "Settings › Scenes, a single scene",
            with(single, first_page()),
            &TRAY_SCENES_SINGLE,
        ),
        (
            "Settings › Scenes, nine, opened on the one on screen",
            with(nine_scenes(), on_current),
            &TRAY_SCENES_ON_CURRENT,
        ),
        (
            "Settings › Scenes, reordering, the fourth selected",
            with(nine_scenes(), reordering),
            &TRAY_SCENES_REORDER,
        ),
        (
            "Settings › Scenes, back from editing the eighth: it stands out",
            with(nine_scenes(), edited),
            &TRAY_SCENES_EDITED,
        ),
    ]
}

fn placed_widget(
    id: &str,
    name: &str,
    size: bmc_system_overlay::WidgetSize,
    row: u8,
    col: u8,
) -> bmc_system_overlay::ListedWidget {
    bmc_system_overlay::ListedWidget {
        id: id.to_owned(),
        widget_type: name.to_lowercase(),
        name: name.to_owned(),
        size,
        row,
        col,
    }
}

/// The installed widgets the scene editor offers, each with the sizes it fits.
fn installed_widgets() -> Vec<bmc_system_overlay::InstalledWidget> {
    use bmc_system_overlay::WidgetSize::{Full, Large, Medium, Small};
    [
        ("Clock", vec![Small, Medium, Large, Full]),
        ("Weather", vec![Medium, Large, Full]),
        ("Bitcoin Price", vec![Small, Medium]),
        ("Formula 1", vec![Small, Medium, Large, Full]),
        ("Photo Frame", vec![Medium, Large, Full]),
        ("Mining Pool Stats", vec![Medium, Large]),
        ("SpaceX Launch", vec![Medium, Full]),
        ("Ticker List", vec![Medium, Large]),
        ("Fleet Management", vec![Full]),
    ]
    .into_iter()
    .map(|(name, sizes)| bmc_system_overlay::InstalledWidget {
        id: name.to_lowercase(),
        name: name.to_owned(),
        sizes,
    })
    .collect()
}

fn scene_editor_cards(scenes_page: &SettingsTrayView) -> Vec<TrayCard> {
    use bmc_overlay_settings_tray::ui::settings::scenes::SceneData;
    use bmc_overlay_settings_tray::ui::settings::scenes::editor::{
        Cell, EditorRefusal, SceneEditorView,
    };
    use bmc_system_overlay::WidgetSize::{Large, Medium, Small};
    let edited = |widgets: Vec<bmc_system_overlay::ListedWidget>| bmc_system_overlay::ListedScene {
        id: "e".to_owned(),
        revision: 0,
        widgets,
        enabled: true,
        current: true,
    };
    // An existing scene's draft starts as bmc lists it.
    let with_data = |scene: Option<bmc_system_overlay::ListedScene>,
                     editor: SceneEditorView,
                     installed: Vec<bmc_system_overlay::InstalledWidget>,
                     widget_room: usize| {
        let editor = match &scene {
            Some(scene) => SceneEditorView {
                widgets: scene.widgets.clone(),
                running: Some(scene.widgets.len()),
                ..editor
            },
            None => editor,
        };
        let mut view = scenes_page.clone();
        view.scenes = SceneData {
            scenes: Some(three_scenes().into_iter().chain(scene).collect()),
            installed: Some(installed),
            widget_room: Some(widget_room),
            editor: Some(editor),
            ..SceneData::default()
        };
        view
    };
    let with = |scene, editor| with_data(scene, editor, installed_widgets(), 20);
    let new_scene = SceneEditorView {
        scene: None,
        revision: 0,
        grid: bmc_system_overlay::SlotGrid {
            columns: 4,
            rows: 2,
        },
        widgets: Vec::new(),
        running: Some(0),
        picker: None,
        picker_page: 0,
        selected: None,
        confirm_delete: false,
        saving: false,
        refusal: None,
        blinking: Vec::new(),
    };
    let existing = SceneEditorView {
        scene: Some("e".to_owned()),
        ..new_scene.clone()
    };
    let selected = |id: &str| SceneEditorView {
        selected: Some(id.to_owned()),
        ..existing.clone()
    };
    let filled = || {
        edited(vec![
            placed_widget("w1", "Clock", Large, 0, 0),
            placed_widget("w2", "Weather", Medium, 0, 2),
            placed_widget("w3", "Bitcoin Price", Small, 1, 2),
            placed_widget("w4", "Formula 1", Small, 1, 3),
        ])
    };
    let roomy = || {
        edited(vec![
            placed_widget("w1", "Clock", Large, 0, 0),
            placed_widget("w3", "Bitcoin Price", Small, 1, 2),
        ])
    };
    let squeezed = || {
        edited(vec![
            placed_widget("w1", "Clock", Large, 0, 0),
            placed_widget("w3", "Bitcoin Price", Small, 1, 2),
            placed_widget("w4", "Formula 1", Small, 1, 3),
        ])
    };
    let many_installed: Vec<_> = installed_widgets()
        .into_iter()
        .chain((1..=12).map(|n| bmc_system_overlay::InstalledWidget {
            id: format!("extra-{n}"),
            name: format!("Widget {n}"),
            sizes: vec![Small, Medium],
        }))
        .collect();
    vec![
        (
            "Scene editor, a new scene: a + on every slot",
            with(None, new_scene.clone()),
            &TRAY_SCENE_EDITOR_NEW,
        ),
        (
            "Scene editor, a new scene, its widget resized to the full screen: the arrows inert",
            with(
                None,
                SceneEditorView {
                    widgets: vec![placed_widget(
                        "new:1",
                        "Clock",
                        bmc_system_overlay::WidgetSize::Full,
                        0,
                        0,
                    )],
                    selected: Some("new:1".to_owned()),
                    ..new_scene.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_FULLSCREEN_PICKED,
        ),
        (
            "Scene editor, a new scene with two widgets drafted, which Add makes",
            with(
                None,
                SceneEditorView {
                    widgets: roomy().widgets,
                    ..new_scene
                },
            ),
            &TRAY_SCENE_EDITOR_NEW_DRAFTED,
        ),
        (
            "Scene editor, the picker for the last free slot, the widgets with no small size greyed",
            with(
                Some(edited(vec![
                    placed_widget("w1", "Clock", Large, 0, 0),
                    placed_widget("w2", "Weather", Medium, 0, 2),
                    placed_widget("w3", "Bitcoin Price", Small, 1, 2),
                ])),
                SceneEditorView {
                    picker: Some(Cell { row: 1, col: 3 }),
                    ..existing.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_PICKER,
        ),
        (
            "Scene editor, every slot taken: Large, Medium and two Small placed",
            with(Some(filled()), existing.clone()),
            &TRAY_SCENE_EDITOR_FILLED,
        ),
        (
            "Scene editor, a placed widget tapped: its sizes, Delete widget, Save and the arrows",
            with(Some(roomy()), selected("w3")),
            &TRAY_SCENE_EDITOR_SELECTED,
        ),
        (
            "Scene editor, asking before the scene is deleted",
            with(
                Some(filled()),
                SceneEditorView {
                    confirm_delete: true,
                    ..existing.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_CONFIRM,
        ),
        (
            "Scene editor, Save tapped: the Deck saving the scene",
            with(
                Some(filled()),
                SceneEditorView {
                    saving: true,
                    ..existing.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_SAVING,
        ),
        (
            "Scene editor, a save refused: the Deck runs all the widgets it can",
            with(
                Some(roomy()),
                SceneEditorView {
                    refusal: Some(EditorRefusal::CapacityFull),
                    ..existing.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_REFUSED,
        ),
        (
            "Scene editor, a save refused: the scene was changed elsewhere",
            with(
                Some(roomy()),
                SceneEditorView {
                    refusal: Some(EditorRefusal::Conflict),
                    ..existing.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_CONFLICT,
        ),
        (
            "Scene editor, a save refused: the Deck is busy with a preview",
            with(
                Some(roomy()),
                SceneEditorView {
                    refusal: Some(EditorRefusal::Busy),
                    ..existing.clone()
                },
            ),
            &TRAY_SCENE_EDITOR_BUSY,
        ),
        (
            "Scene editor, a tapped widget with no room to grow Large",
            with(Some(squeezed()), selected("w4")),
            &TRAY_SCENE_EDITOR_RESIZE_NO_ROOM,
        ),
        (
            "Scene editor, the Deck runs all the widgets it can",
            with_data(Some(roomy()), existing.clone(), installed_widgets(), 0),
            &TRAY_SCENE_EDITOR_FULL_DECK,
        ),
        (
            "Scene editor, Large tapped with no room: the widget in the way blinks",
            with(
                Some(squeezed()),
                SceneEditorView {
                    blinking: vec!["w3".to_owned()],
                    ..selected("w4")
                },
            ),
            &TRAY_SCENE_EDITOR_BLINK,
        ),
        (
            "Scene editor, moved against the edge: the tapped widget blinks",
            with(
                Some(squeezed()),
                SceneEditorView {
                    blinking: vec!["w4".to_owned()],
                    ..selected("w4")
                },
            ),
            &TRAY_SCENE_EDITOR_EDGE_BLINK,
        ),
        (
            "Scene editor, the picker's first page of many",
            with_data(
                Some(roomy()),
                SceneEditorView {
                    picker: Some(Cell { row: 1, col: 3 }),
                    ..existing
                },
                many_installed,
                20,
            ),
            &TRAY_SCENE_EDITOR_PICKER_PAGES,
        ),
    ]
}

fn scene_editor_screens(ctx: &mut SceneCtx, ui: &mut Ui, stage: TrayStage) {
    use bmc_overlay_settings_tray::ui::settings::Category;
    let flat = ctx.toggle("Flat backdrop", false).get();
    let cards = scene_editor_cards(&settings_page(stage, stage.caps, Category::Scenes));
    tray_cards(ctx, ui, stage, flat, "Scene editor", &cards);
}

fn scene_screens(ctx: &mut SceneCtx, ui: &mut Ui, stage: TrayStage) {
    use bmc_overlay_settings_tray::ui::settings::Category;
    let flat = ctx.toggle("Flat backdrop", false).get();
    let cards = scene_cards(&settings_page(stage, stage.caps, Category::Scenes));
    tray_cards(ctx, ui, stage, flat, "Scenes", &cards);
}

fn tray_cards(
    ctx: &mut SceneCtx,
    ui: &mut Ui,
    stage: TrayStage,
    flat: bool,
    heading: &str,
    cards: &[TrayCard],
) {
    let size = stage.viewport.size();
    ui.heading(heading);
    let sizes = matrix_sizes(size, cards.len());
    ctx.matrix_with(ui, &sizes, |ctx, ui, at| {
        let (caption, view, state) = &cards[at];
        ui.vertical(|ui| {
            ui.label(*caption);
            ctx.custom_stage(
                ui,
                size,
                settings_tray_cell(view.clone(), stage.viewport.shape, state, flat),
            );
        });
    });
}

/// The tray at rest on one stage, each control group's variants,
/// and the worst case with every group on at once.
#[expect(
    clippy::too_many_lines,
    reason = "a flat catalogue: one card per tray state, which reads worse \
              split across helpers than listed in one place"
)]
fn settings_tray_screens(ctx: &mut SceneCtx, ui: &mut Ui, stage: TrayStage) {
    let flat = ctx.toggle("Flat backdrop", false).get();
    let caps = caps_knobs(ctx, stage);
    let resting = tray_view(stage, caps);
    let has_volume = resting.show_volume;
    let variant = |edit: fn(&mut SettingsTrayView)| {
        let mut view = tray_view(stage, caps);
        edit(&mut view);
        view
    };
    // Worded as the tray words the reason the compositor sends.
    let declined_reason =
        bmc_intl::format_lazy(&intl(), &DeclineReason::UpgradeInProgress.sentence());

    let mut cards = vec![
        ("Resting", resting, &TRAY_RESTING),
        (
            "Night mode active",
            variant(|view| {
                view.night_mode = Some(NightModeView {
                    active: true,
                    until: Some(night_boundary(6, 30)),
                });
            }),
            &TRAY_NIGHT_MODE_ACTIVE,
        ),
        (
            "Night mode inactive, no schedule",
            variant(|view| {
                view.night_mode = Some(NightModeView {
                    active: false,
                    until: None,
                });
            }),
            &TRAY_NIGHT_MODE_UNSCHEDULED,
        ),
    ];
    // Only with the sound capability: without it the row is absent
    // and both cards would repeat the resting tray.
    if has_volume {
        cards.extend([
            (
                "Volume low",
                variant(|view| view.volume = 0),
                &TRAY_VOLUME_LOW,
            ),
            (
                "Volume high",
                variant(|view| view.volume = 100),
                &TRAY_VOLUME_HIGH,
            ),
        ]);
    }
    // The Deck tells these in Settings, or not at all, and draws its plain main page for them.
    if TrayLayout::from_viewport(stage.viewport) == TrayLayout::Small {
        cards.extend([
            (
                "Pressed brightness-up (inverted disc)",
                variant(|view| view.pressed_key = Some(BRIGHTNESS_UP_KEY.to_owned())),
                &TRAY_PRESSED,
            ),
            (
                "Restart holding from 15%",
                variant(|view| {
                    view.status = Some(TrayStatus {
                        action: Action::Restart,
                        phase: Phase::Holding(Hold::new(
                            std::time::Duration::from_millis(750),
                            std::time::Duration::from_secs(5),
                        )),
                        reason: None,
                    });
                }),
                &TRAY_RESTART_HOLDING,
            ),
            (
                "Restart pending",
                variant(|view| {
                    view.status = Some(TrayStatus {
                        action: Action::Restart,
                        phase: Phase::Pending,
                        reason: None,
                    });
                }),
                &TRAY_RESTART_PENDING,
            ),
            (
                "Restart declined",
                {
                    let mut view = tray_view(stage, caps);
                    view.status = Some(TrayStatus {
                        action: Action::Restart,
                        phase: Phase::Failed,
                        reason: Some(declined_reason),
                    });
                    view
                },
                &TRAY_RESTART_DECLINED,
            ),
            (
                "Wi-Fi setup failed",
                variant(|view| {
                    view.wifi_button = true;
                    view.status = Some(TrayStatus {
                        action: Action::WifiReconfig,
                        phase: Phase::Failed,
                        reason: None,
                    });
                }),
                &TRAY_WIFI_FAILED,
            ),
            (
                "Weak signal",
                variant(|view| view.wifi_signal = Some(-80)),
                &TRAY_WEAK_SIGNAL,
            ),
            (
                "No signal reading",
                variant(|view| view.wifi_signal = None),
                &TRAY_NO_SIGNAL,
            ),
        ]);
    }
    cards.extend([
        (
            "All groups",
            all_groups_view(tray_view(stage, caps)),
            &TRAY_ALL_GROUPS,
        ),
        (
            "Setup mode",
            variant(|view| view.setup_ssid = Some("Braiins-Deck-Setup-A1B2C3".to_owned())),
            &TRAY_SETUP,
        ),
        (
            "Ethernet cable",
            variant(|view| view.cable.carries_uplink = true),
            &TRAY_CABLE,
        ),
        (
            "Ethernet cable during setup",
            variant(|view| {
                view.cable.carries_uplink = true;
                view.setup_ssid = Some("Braiins-Deck-Setup-A1B2C3".to_owned());
            }),
            &TRAY_CABLE_SETUP,
        ),
        (
            "Offline: no address",
            variant(|view| {
                view.ip = None;
                view.wifi_signal = None;
            }),
            &TRAY_OFFLINE,
        ),
    ]);
    tray_cards(ctx, ui, stage, flat, "Settings tray", &cards);
}

#[scene]
fn alarm(ctx: &mut SceneCtx, ui: &mut Ui) {
    let flat = ctx.toggle("Flat backdrop", false).get();
    let rings = if ctx.toggle("Animated rings", false).get() {
        RingMotion::Ripple
    } else {
        RingMotion::Still
    };

    ui.heading("Alarm");
    ui.label("with label, snooze allowed");
    ctx.custom_stage(
        ui,
        (DISPLAY_W, DISPLAY_H),
        alarm_cell(
            AlarmView {
                time: "07:30".to_owned(),
                period: String::new(),
                label: "Wake up".to_owned(),
                snooze_allowed: true,
                rings,
            },
            &ALARM_LABEL_RENDER_STATE,
            flat,
        ),
    );

    ui.heading("Alarm");
    ui.label("no label, snooze disabled");
    ctx.custom_stage(
        ui,
        (DISPLAY_W, DISPLAY_H),
        alarm_cell(
            AlarmView {
                time: "06:00".to_owned(),
                period: String::new(),
                label: String::new(),
                snooze_allowed: false,
                rings,
            },
            &ALARM_NO_LABEL_RENDER_STATE,
            flat,
        ),
    );

    let evening = chrono::NaiveTime::from_hms_opt(19, 30, 0).expect("BUG: 19:30 is a time of day");
    let clock = intl().clock(
        evening,
        bmc_shared_time::time::TimeSystem::Hour12,
        bmc_intl::TimePrecision::Minute,
    );
    let (time, period) = (
        clock.digits,
        clock
            .day_period
            .map(|period| period.text)
            .unwrap_or_default(),
    );
    ui.heading("Alarm");
    ui.label("12-hour time with its day period");
    ctx.custom_stage(
        ui,
        (DISPLAY_W, DISPLAY_H),
        alarm_cell(
            AlarmView {
                time,
                period,
                label: "Wake up".to_owned(),
                snooze_allowed: true,
                rings,
            },
            &ALARM_12H_RENDER_STATE,
            flat,
        ),
    );
}

/// Every upgrade screen at one product's two surfaces:
/// the firmware blocker over the whole display,
/// and the package surface wherever that product puts it.
///
/// Both come from the overlay crate, so a card size
/// changed there shows up here.
#[expect(
    clippy::too_many_lines,
    reason = "the two phase tables are the scene's content; naming each entry \
              once here beats hiding them behind a builder"
)]
fn upgrade_screens(ctx: &mut SceneCtx, ui: &mut Ui, product: Product) {
    let flat = ctx.toggle("Flat backdrop", false).get();
    let display = HardwareProfile::for_product(product).display;
    let fullscreen = (display.logical_width, display.logical_height);
    let firmware_surface = Section {
        title: "Firmware",
        size: fullscreen,
        tier: SurfaceTier::fullscreen_for_width(display.logical_width),
    };
    let package_tier = SurfaceTier::for_package_display(fullscreen);
    let package_surface = Section {
        title: "Packages",
        size: package_tier.card_size().unwrap_or(fullscreen),
        tier: package_tier,
    };

    // A download the server sized, and one it did not:
    // the second drives the indeterminate bar,
    // which has no percentage to show.
    let known = Some(DownloadProgress {
        downloaded_bytes: 82_000_000,
        total_bytes: Some(151_000_000),
    });
    let unknown = Some(DownloadProgress {
        downloaded_bytes: 82_000_000,
        total_bytes: None,
    });
    let firmware = |phase, progress| UpgradeView::Running {
        kind: UpgradeKind::Firmware,
        phase,
        progress,
    };
    let packages = |phase, progress| UpgradeView::Running {
        kind: UpgradeKind::Packages,
        phase,
        progress,
    };

    let firmware_phases = [
        ("Preparing", firmware(None, None), &FIRMWARE_PREPARING),
        (
            "Known-total download",
            firmware(Some(UpgradePhase::FirmwareDownloading), known),
            &FIRMWARE_KNOWN_DOWNLOAD,
        ),
        (
            "Unknown-total download",
            firmware(Some(UpgradePhase::FirmwareDownloading), unknown),
            &FIRMWARE_UNKNOWN_DOWNLOAD,
        ),
        (
            "Verifying",
            firmware(Some(UpgradePhase::FirmwareVerifying), None),
            &FIRMWARE_VERIFYING,
        ),
        (
            "Package realizing",
            firmware(Some(UpgradePhase::PackageRealizing), None),
            &FIRMWARE_PACKAGES_REALIZING,
        ),
        (
            "Package verifying",
            firmware(Some(UpgradePhase::PackageVerifying), None),
            &FIRMWARE_PACKAGES_VERIFYING,
        ),
        (
            "Package building",
            firmware(Some(UpgradePhase::PackageBuilding), None),
            &FIRMWARE_PACKAGES_BUILDING,
        ),
        (
            "Package activating",
            firmware(Some(UpgradePhase::PackageActivating), None),
            &FIRMWARE_PACKAGES_ACTIVATING,
        ),
        (
            "Applying",
            firmware(Some(UpgradePhase::FirmwareApplying), None),
            &FIRMWARE_APPLYING,
        ),
        (
            "Rebooting",
            firmware(Some(UpgradePhase::Rebooting), None),
            &FIRMWARE_REBOOTING,
        ),
        (
            "Failure",
            UpgradeView::Failed {
                kind: UpgradeKind::Firmware,
            },
            &FIRMWARE_FAILURE,
        ),
    ];
    let firmware_sizes = matrix_sizes(firmware_surface.size, firmware_phases.len());
    ctx.matrix_with(ui, &firmware_sizes, |ctx, ui, at| {
        let (phase, view, state) = firmware_phases[at];
        // A grid counts every widget as a column, so the caption
        // rides with its card as one block — the same reason
        // a stage wraps itself.
        ui.vertical(|ui| {
            upgrade_stage(ctx, ui, firmware_surface, phase, view, state, flat);
        });
    });

    let package_phases = [
        ("Preparing", packages(None, None), &PACKAGE_PREPARING),
        (
            "Known-total download",
            packages(Some(UpgradePhase::PackageRealizing), known),
            &PACKAGE_KNOWN_DOWNLOAD,
        ),
        (
            "Unknown-total download",
            packages(Some(UpgradePhase::PackageRealizing), unknown),
            &PACKAGE_UNKNOWN_DOWNLOAD,
        ),
        (
            "Verifying",
            packages(Some(UpgradePhase::PackageVerifying), None),
            &PACKAGE_VERIFYING,
        ),
        (
            "Building",
            packages(Some(UpgradePhase::PackageBuilding), None),
            &PACKAGE_BUILDING,
        ),
        (
            "Activating",
            packages(Some(UpgradePhase::PackageActivating), None),
            &PACKAGE_ACTIVATING,
        ),
        (
            "Success",
            UpgradeView::Succeeded {
                kind: UpgradeKind::Packages,
            },
            &PACKAGE_SUCCESS,
        ),
        (
            "Failure",
            UpgradeView::Failed {
                kind: UpgradeKind::Packages,
            },
            &PACKAGE_FAILURE,
        ),
    ];
    let package_sizes = matrix_sizes(package_surface.size, package_phases.len());
    ctx.matrix_with(ui, &package_sizes, |ctx, ui, at| {
        let (phase, view, state) = package_phases[at];
        ui.vertical(|ui| {
            upgrade_stage(ctx, ui, package_surface, phase, view, state, flat);
        });
    });
}

// A directory per product, each staging every screen at that display.
// One module each, because a scene's place in the sidebar tree comes
// from the `scene_meta` title of the module it lives in.
mod upgrade_bmc100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::upgrade_screens;

    scene_meta! { title: "Overlays / Upgrade / BMC100" }

    #[scene("Upgrade Progress", default)]
    fn bmc100(ctx: &mut SceneCtx, ui: &mut Ui) {
        upgrade_screens(ctx, ui, Product::Bmc100);
    }
}

mod upgrade_bmm100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::upgrade_screens;

    scene_meta! { title: "Overlays / Upgrade / BMM100" }

    #[scene("Upgrade Progress", default)]
    fn bmm100(ctx: &mut SceneCtx, ui: &mut Ui) {
        upgrade_screens(ctx, ui, Product::Bmm100);
    }
}

mod upgrade_bmm101 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};
    use bmc_platform::Product;

    use super::upgrade_screens;

    scene_meta! { title: "Overlays / Upgrade / BMM101" }

    #[scene("Upgrade Progress", default)]
    fn bmm101(ctx: &mut SceneCtx, ui: &mut Ui) {
        upgrade_screens(ctx, ui, Product::Bmm101);
    }
}

mod settings_tray_bmc100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};

    use super::{
        BMC100_TRAY, alarm_editor_screens, scene_editor_screens, scene_screens, settings_screens,
        settings_tray_screens,
    };

    scene_meta! { title: "Overlays / Settings Tray / BMC100" }

    #[scene("Settings Tray", default)]
    fn bmc100(ctx: &mut SceneCtx, ui: &mut Ui) {
        settings_tray_screens(ctx, ui, BMC100_TRAY);
    }

    #[scene("Settings")]
    fn settings(ctx: &mut SceneCtx, ui: &mut Ui) {
        settings_screens(ctx, ui, BMC100_TRAY);
    }

    #[scene("Alarm Editor")]
    fn alarm_editor(ctx: &mut SceneCtx, ui: &mut Ui) {
        alarm_editor_screens(ctx, ui, BMC100_TRAY);
    }

    #[scene("Scenes")]
    fn scenes(ctx: &mut SceneCtx, ui: &mut Ui) {
        scene_screens(ctx, ui, BMC100_TRAY);
    }

    #[scene("Scene Editor")]
    fn scene_editor(ctx: &mut SceneCtx, ui: &mut Ui) {
        scene_editor_screens(ctx, ui, BMC100_TRAY);
    }
}

mod settings_tray_bmm101 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};

    use super::{BMM101_TRAY, settings_tray_screens};

    scene_meta! { title: "Overlays / Settings Tray / BMM101" }

    #[scene("Settings Tray", default)]
    fn bmm101(ctx: &mut SceneCtx, ui: &mut Ui) {
        settings_tray_screens(ctx, ui, BMM101_TRAY);
    }
}

mod settings_tray_bfm100 {
    use bmc_gallery::prelude::{SceneCtx, Ui, scene, scene_meta};

    use super::{BFM100_TRAY, settings_tray_screens};

    scene_meta! { title: "Overlays / Settings Tray / BFM100" }

    #[scene("Settings Tray", default)]
    fn bfm100(ctx: &mut SceneCtx, ui: &mut Ui) {
        settings_tray_screens(ctx, ui, BFM100_TRAY);
    }
}
